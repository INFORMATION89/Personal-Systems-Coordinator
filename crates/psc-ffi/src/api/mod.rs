//! Typed UniFFI boundary for consuming applications.

mod config;
mod error;
mod github;
mod records;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

use psc_adapter::AdapterError;
use psc_core::{
    config::HostConfig,
    workspace::{WorkspaceCatalog, connect_workspace, read_workspace_catalog},
};
use psc_folder::{FolderAdapter, FolderConfig, Uncoordinated};
use psc_github::GitHubRepository;
use psc_state::{Scope, StateInspection, StateStore};

pub use config::{Config, ConfigOverrides};
pub use error::PscError;
pub use github::{CredentialLookup, GitHubCredential, PlatformServices};

use github::{GitHubSignIn, GitHubTarget};
pub use records::{AppInfo, ConflictInfo, DeviceInfo, Status, WorkspaceInfo};

const FOLDER_ROUTE: &str = "folder";

/// Workspace route to open on this device.
#[derive(uniffi::Enum)]
pub enum Route {
    /// Ask the host to select an existing folder workspace.
    Folder,
    /// A selected private GitHub repository and branch.
    GitHub {
        /// Repository owner.
        owner: String,
        /// Repository name.
        repository: String,
        /// Override the configured default branch.
        branch: Option<String>,
    },
}

/// Next action in the connection handshake.
#[derive(Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectStep {
    /// The host must ask the user for a workspace folder.
    RequestFolder,
    /// Show the user code and open the verification page in the system browser.
    DeviceCode {
        /// GitHub's verification URL.
        verification_url: String,
        /// Code for the user to enter in the browser.
        user_code: String,
    },
    /// Saved authorization is available. Complete the connection to verify it.
    Ready,
}

/// Host response to a connection request.
#[derive(uniffi::Enum)]
pub enum ConnectResponse {
    /// Path of the workspace selected through the platform's folder picker.
    Folder {
        /// The chosen directory.
        path: String,
    },
    /// Finish GitHub authorization or verify saved credentials.
    GitHub,
}

/// A connection lifecycle event. Hosts can query the updated status from a callback.
#[derive(Debug, PartialEq, Eq, uniffi::Enum)]
pub enum StatusEvent {
    /// The selected workspace is active.
    Connected,
    /// The route was disconnected.
    Disconnected,
}

/// Receives status events. PSC calls the listener without holding a session lock.
#[uniffi::export(callback_interface)]
pub trait StatusListener: Send + Sync {
    /// Receive an event for this host handle.
    fn status_changed(&self, event: StatusEvent);
}

/// Keeping this object alive keeps the host listener subscribed.
#[derive(uniffi::Object)]
pub struct Subscription {
    listener: Box<dyn StatusListener>,
}

enum Location {
    Folder(PathBuf),
    GitHub(Box<GitHubRepository>),
}

impl Location {
    fn route(&self) -> &str {
        match self {
            Self::Folder(_) => FOLDER_ROUTE,
            Self::GitHub(_) => github::ROUTE,
        }
    }
}

struct ActiveConnection {
    location: Location,
    workspace_id: String,
    state_path: PathBuf,
}

enum Pending {
    Folder,
    GitHub(GitHubTarget, GitHubSignIn),
}

#[derive(Default)]
struct ConnectionState {
    active: Option<Arc<ActiveConnection>>,
    pending: Option<Pending>,
    transitioning: bool,
}

struct Transition<'a>(&'a Psc);

impl Drop for Transition<'_> {
    fn drop(&mut self) {
        if let Ok(mut connection) = self.0.connection.lock() {
            connection.transitioning = false;
        }
    }
}

/// One app's workspace connection on the current device.
#[derive(uniffi::Object)]
pub struct Psc {
    config: HostConfig,
    services: Option<Box<dyn PlatformServices>>,
    connection: Mutex<ConnectionState>,
    listeners: Mutex<Vec<Weak<Subscription>>>,
}

#[uniffi::export]
impl Psc {
    /// Validate host configuration. No files or directories are created here.
    #[uniffi::constructor]
    pub fn new(
        config: Config,
        platform_services: Option<Box<dyn PlatformServices>>,
    ) -> Result<Arc<Self>, PscError> {
        Ok(Arc::new(Self {
            config: config.validated()?,
            services: platform_services,
            connection: Mutex::default(),
            listeners: Mutex::default(),
        }))
    }

    /// Begin a connection. The host presents the folder picker or GitHub's device code.
    pub async fn begin_connect(self: Arc<Self>, route: Route) -> Result<ConnectStep, PscError> {
        on_worker(async move {
            let _transition = self.transition()?;
            self.lock()?.pending = None;
            let (pending, step) = match route {
                Route::Folder => (Pending::Folder, ConnectStep::RequestFolder),
                Route::GitHub {
                    owner,
                    repository,
                    branch,
                } => {
                    let target =
                        GitHubTarget::new(owner, repository, branch, &self.config.settings)?;
                    let services = self.online_services()?;
                    let lookup = self.saved_credential(services)?;
                    let (sign_in, step) = GitHubSignIn::begin(lookup, &self.config).await?;
                    (Pending::GitHub(target, sign_in), step)
                }
            };
            self.lock()?.pending = Some(pending);
            Ok(step)
        })
        .await
    }

    /// Validate the selected workspace and commit the device-local route binding.
    pub async fn complete_connect(
        self: Arc<Self>,
        response: ConnectResponse,
    ) -> Result<WorkspaceInfo, PscError> {
        match response {
            ConnectResponse::Folder { path } => blocking(move || self.connect_folder(&path)).await,
            ConnectResponse::GitHub => on_worker(async move { self.connect_github().await }).await,
        }
    }

    /// Release the route, leaving the local files and conflict records in place.
    pub fn disconnect(&self, keep_local_files: bool) -> Result<(), PscError> {
        if !keep_local_files {
            return Err(PscError::invalid("keep_local_files"));
        }
        let transition = self.transition()?;
        let state = self.state_path()?;
        let had_connection = if state.try_exists().map_err(|_| PscError::StorageError)? {
            let mut store = StateStore::open_existing(&state)?;
            let mut session = store.try_sync()?;
            let snapshot = session.snapshot()?;
            self.verify_app(&snapshot.app_id)?;
            if snapshot.route.as_deref() == Some(github::ROUTE) {
                session.check_disconnect_recovery()?;
                self.delete_credential(self.platform_services()?, &snapshot.device_id)?;
            } else if snapshot.route.is_none()
                && let Some(services) = self.services.as_deref()
            {
                // A failed bind may have saved credentials before the route was recorded.
                self.delete_credential(services, &snapshot.device_id)?;
            }
            session.disconnect_route()?;
            snapshot.route.is_some()
        } else {
            false
        };
        let mut connection = self.lock()?;
        connection.active = None;
        connection.pending = None;
        drop(connection);
        drop(transition);
        if had_connection {
            self.notify(|| StatusEvent::Disconnected);
        }
        Ok(())
    }

    /// Read the connected workspace's current validated identity.
    pub async fn workspace_info(self: Arc<Self>) -> Result<WorkspaceInfo, PscError> {
        on_worker(async move { Ok(self.catalog().await?.workspace.into()) }).await
    }

    /// Read registered apps from the connected workspace.
    pub async fn list_apps(self: Arc<Self>) -> Result<Vec<AppInfo>, PscError> {
        on_worker(async move {
            Ok(self
                .catalog()
                .await?
                .apps
                .into_iter()
                .map(Into::into)
                .collect())
        })
        .await
    }

    /// Read device status records for this application.
    pub async fn list_devices(self: Arc<Self>) -> Result<Vec<DeviceInfo>, PscError> {
        on_worker(async move {
            Ok(self
                .catalog()
                .await?
                .devices
                .into_iter()
                .map(Into::into)
                .collect())
        })
        .await
    }

    /// Read the bound route and last completed sync time.
    pub fn status(&self) -> Result<Status, PscError> {
        let connection = self.lock()?;
        let path = self.state_path()?;
        if !path.try_exists().map_err(|_| PscError::StorageError)? {
            return Ok(Status::default());
        }
        let stored = StateInspection::open(&path)?.status()?;
        Ok(Status {
            connected: connection
                .active
                .as_ref()
                .is_some_and(|active| stored.route.as_deref() == Some(active.location.route())),

            route: stored.route,
            last_sync_at: stored.last_sync_at,
        })
    }

    /// Read the conflict records without reading any staged file data.
    pub fn list_conflicts(&self) -> Result<Vec<ConflictInfo>, PscError> {
        let path = self.state_path()?;
        if !path.try_exists().map_err(|_| PscError::StorageError)? {
            return Ok(Vec::new());
        }
        Ok(StateInspection::open(&path)?
            .conflicts()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Approve exactly the deletion batch previously presented to the host.
    pub fn confirm_pending_deletions(&self) -> Result<(), PscError> {
        let connection = self.lock()?;
        let active = connection.active.as_ref().ok_or(PscError::NotConnected)?;
        let mut store = StateStore::open_existing(&active.state_path)?;
        let mut session = store.try_sync()?;
        let route = session.snapshot()?.route;
        verify_route(route.as_deref(), active.location.route())?;
        if route.is_none() {
            return Err(PscError::NotConnected);
        }
        session.confirm_pending_deletions()?;
        Ok(())
    }

    /// Subscribe to connection lifecycle events. Drop the returned handle to unsubscribe.
    pub fn subscribe(
        &self,
        listener: Box<dyn StatusListener>,
    ) -> Result<Arc<Subscription>, PscError> {
        let subscription = Arc::new(Subscription { listener });
        let mut listeners = self.listeners.lock().map_err(|_| PscError::StorageError)?;
        listeners.retain(|listener| listener.strong_count() > 0);
        listeners.push(Arc::downgrade(&subscription));
        Ok(subscription)
    }
}

impl Psc {
    fn connect_folder(&self, path: &str) -> Result<WorkspaceInfo, PscError> {
        let transition = self.transition()?;
        if !matches!(self.lock()?.pending, Some(Pending::Folder)) {
            return Err(PscError::invalid("connection_response"));
        }
        let root = canonical_dir(Path::new(path), "workspace_folder")?;
        let state_path = self.state_path()?;
        if state_path.starts_with(&root) {
            return Err(PscError::invalid("data_dir"));
        }
        let metadata = self
            .folder(&root)?
            .inspect_metadata()
            .map_err(folder_error)?;
        let workspace = self.bind(state_path, Location::Folder(root), &metadata, None)?;
        self.lock()?.pending = None;
        drop(transition);
        self.notify(|| StatusEvent::Connected);
        Ok(workspace)
    }

    async fn connect_github(&self) -> Result<WorkspaceInfo, PscError> {
        let transition = self.transition()?;
        let pending = {
            let mut connection = self.lock()?;
            if !matches!(connection.pending, Some(Pending::GitHub(..))) {
                return Err(PscError::invalid("connection_response"));
            }
            connection.pending.take()
        };
        let Some(Pending::GitHub(target, sign_in)) = pending else {
            return Err(PscError::invalid("connection_response"));
        };
        self.online_services()?;
        let (credential, save) = sign_in.complete().await?;
        let repo = target.repository(&credential, &self.config.settings)?;
        let path = self.state_path()?;
        let metadata = match github::metadata(&repo, &self.config).await {
            Err(PscError::AuthExpired) if !save => {
                self.forget_rejected_credential(&path, &credential)?;
                return Err(PscError::AuthExpired);
            }
            result => result?,
        };
        let workspace = self.bind(
            path,
            Location::GitHub(Box::new(repo)),
            &metadata,
            Some((credential, save)),
        )?;
        drop(transition);
        self.notify(|| StatusEvent::Connected);
        Ok(workspace)
    }

    fn bind(
        &self,
        state_path: PathBuf,
        location: Location,
        metadata: &psc_adapter::MetadataSnapshot,
        credential: Option<(GitHubCredential, bool)>,
    ) -> Result<WorkspaceInfo, PscError> {
        let candidate = uuid::Uuid::new_v4().to_string();
        let workspace = connect_workspace(
            metadata,
            &self.config.settings,
            &self.config.app_id,
            &self.config.app_folder_name,
            &candidate,
        )
        .map_err(|error| PscError::from(error.public_error()))?;
        let mut store = StateStore::open(
            &state_path,
            Scope {
                workspace_id: &workspace.workspace_id,
                app_id: &self.config.app_id,
            },
            &candidate,
        )?;
        let mut session = store.try_sync()?;
        let snapshot = session.snapshot()?;
        verify_route(snapshot.route.as_deref(), location.route())?;
        if let Some((credential, save)) = credential {
            let services = self.platform_services()?;
            let key = github::credential_key(&self.config.app_id, &snapshot.device_id);
            if save {
                if !services.save_github_credential(key, credential) {
                    return Err(PscError::CredentialStorage);
                }
            } else {
                match services.load_github_credential(key) {
                    CredentialLookup::Available { credential: stored }
                        if stored.access_token == credential.access_token => {}
                    CredentialLookup::Unavailable => return Err(PscError::CredentialStorage),
                    CredentialLookup::Available { .. } | CredentialLookup::Missing => {
                        return Err(PscError::AuthExpired);
                    }
                }
            }
        }
        session.bind_route(location.route())?;
        self.lock()?.active = Some(Arc::new(ActiveConnection {
            state_path,
            location,
            workspace_id: workspace.workspace_id.clone(),
        }));
        Ok(workspace.into())
    }

    fn saved_credential(
        &self,
        services: &dyn PlatformServices,
    ) -> Result<CredentialLookup, PscError> {
        let path = self.state_path()?;
        if !path.try_exists().map_err(|_| PscError::StorageError)? {
            return Ok(CredentialLookup::Missing);
        }
        let snapshot = StateStore::open_existing(&path)?.snapshot()?;
        self.verify_app(&snapshot.app_id)?;
        verify_route(snapshot.route.as_deref(), github::ROUTE)?;
        Ok(services.load_github_credential(github::credential_key(
            &self.config.app_id,
            &snapshot.device_id,
        )))
    }

    fn forget_rejected_credential(
        &self,
        path: &Path,
        rejected: &GitHubCredential,
    ) -> Result<(), PscError> {
        let mut store = StateStore::open_existing(path)?;
        let mut session = store.try_sync()?;
        let snapshot = session.snapshot()?;
        self.verify_app(&snapshot.app_id)?;
        verify_route(snapshot.route.as_deref(), github::ROUTE)?;
        let services = self.platform_services()?;
        let key = github::credential_key(&self.config.app_id, &snapshot.device_id);
        match services.load_github_credential(key.clone()) {
            CredentialLookup::Available { credential }
                if credential.access_token == rejected.access_token =>
            {
                if !services.delete_github_credential(key) {
                    return Err(PscError::CredentialStorage);
                }
            }
            CredentialLookup::Unavailable => return Err(PscError::CredentialStorage),
            CredentialLookup::Available { .. } | CredentialLookup::Missing => {}
        }
        Ok(())
    }

    fn delete_credential(
        &self,
        services: &dyn PlatformServices,
        device: &str,
    ) -> Result<(), PscError> {
        let key = github::credential_key(&self.config.app_id, device);
        if !services.delete_github_credential(key) {
            return Err(PscError::CredentialStorage);
        }
        Ok(())
    }

    fn verify_app(&self, app: &str) -> Result<(), PscError> {
        if app != self.config.app_id {
            return Err(PscError::WrongScope);
        }
        Ok(())
    }

    fn platform_services(&self) -> Result<&dyn PlatformServices, PscError> {
        self.services
            .as_deref()
            .ok_or_else(|| PscError::invalid("platform_services"))
    }

    fn online_services(&self) -> Result<&dyn PlatformServices, PscError> {
        let services = self.platform_services()?;
        if services.is_offline() {
            return Err(PscError::Offline);
        }
        Ok(services)
    }

    fn transition(&self) -> Result<Transition<'_>, PscError> {
        let mut connection = self.lock()?;
        if connection.transitioning {
            return Err(PscError::SyncInProgress);
        }
        connection.transitioning = true;
        Ok(Transition(self))
    }

    fn lock(&self) -> Result<MutexGuard<'_, ConnectionState>, PscError> {
        self.connection.lock().map_err(|_| PscError::StorageError)
    }

    fn state_path(&self) -> Result<PathBuf, PscError> {
        let dir = canonical_dir(&self.config.data_dir, "data_dir")?;
        let local = canonical_dir(&self.config.local_folder, "local_folder")?;
        if dir.starts_with(&local) {
            return Err(PscError::invalid("data_dir"));
        }
        let state = dir.join(format!("{}.sqlite", self.config.app_id));
        match state.symlink_metadata() {
            Ok(metadata) if metadata.is_file() => Ok(state),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(state),
            _ => Err(PscError::invalid("data_dir")),
        }
    }

    fn folder(&self, root: &Path) -> Result<FolderAdapter, PscError> {
        FolderAdapter::open(
            root,
            FolderConfig {
                app_id: &self.config.app_id,
                app_folder: &self.config.app_folder_name,
                metadata_folder: &self.config.settings.psc_metadata_dir_name,
                max_file_size_bytes: self.config.settings.max_file_size_bytes,
            },
            Uncoordinated,
        )
        .map_err(folder_error)
    }

    async fn catalog(&self) -> Result<WorkspaceCatalog, PscError> {
        let active = self.lock()?.active.clone().ok_or(PscError::NotConnected)?;
        let status = StateInspection::open(&active.state_path)?.status()?;
        if status.route.as_deref() != Some(active.location.route()) {
            return Err(PscError::NotConnected);
        }
        let metadata = match &active.location {
            Location::Folder(root) => self
                .folder(root)?
                .inspect_metadata()
                .map_err(folder_error)?,
            Location::GitHub(repo) => {
                self.online_services()?;
                github::metadata(repo, &self.config).await?
            }
        };
        read_workspace_catalog(
            &metadata,
            &self.config.settings,
            &active.workspace_id,
            &self.config.app_id,
        )
        .map_err(|error| PscError::from(error.public_error()))
    }

    fn notify(&self, event: impl Fn() -> StatusEvent) {
        let listeners = self.listeners.lock().map(|mut listeners| {
            listeners.retain(|listener| listener.strong_count() != 0);
            listeners
                .iter()
                .filter_map(Weak::upgrade)
                .collect::<Vec<_>>()
        });
        if let Ok(listeners) = listeners {
            for listener in listeners {
                listener.listener.status_changed(event());
            }
        }
    }
}

fn canonical_dir(path: &Path, field: &str) -> Result<PathBuf, PscError> {
    path.canonicalize()
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| PscError::invalid(field))
}

fn folder_error(error: AdapterError) -> PscError {
    PscError::from(psc_core::sync::SyncError::from(error).public_error())
}

fn verify_route(route: Option<&str>, requested: &str) -> Result<(), PscError> {
    if let Some(route) = route
        && route != requested
    {
        return Err(PscError::RouteMismatch {
            expected_route: route.into(),
            requested_route: requested.into(),
        });
    }
    Ok(())
}

fn workers() -> Result<&'static tokio::runtime::Runtime, PscError> {
    static WORKERS: OnceLock<Result<tokio::runtime::Runtime, std::io::Error>> = OnceLock::new();
    let workers = WORKERS.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
    });
    workers.as_ref().map_err(|_| PscError::StorageError)
}

async fn on_worker<T: Send + 'static>(
    operation: impl Future<Output = Result<T, PscError>> + Send + 'static,
) -> Result<T, PscError> {
    let worker = workers()?.spawn(operation);
    let _abort = AbortOnDrop(worker.abort_handle());
    worker.await.map_err(|_| PscError::StorageError)?
}

struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn blocking<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T, PscError> + Send + 'static,
) -> Result<T, PscError> {
    workers()?
        .spawn_blocking(operation)
        .await
        .map_err(|_| PscError::StorageError)?
}
