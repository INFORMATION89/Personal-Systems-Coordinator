//! Typed UniFFI boundary for consuming applications.

pub(crate) mod config;
mod error;
mod files;
mod github;
mod records;
mod removed;
mod renewal;
mod synchronization;

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Duration;

use psc_adapter::StorageAdapter;
use psc_core::{
    config::HostConfig,
    sync::{self, ConflictContext, SyncError, SyncOptions, SyncRun, SyncStatus, next_suggested},
    workspace::{
        AppProfile, WorkspaceCatalog, connect_workspace, open_workspace, read_workspace_catalog,
    },
};
use psc_folder::{DeviceFolder, FolderAdapter, FolderConfig, FolderPlatform, Uncoordinated};
use psc_github::{BranchWatch, GitHubRepository};
use psc_state::{PendingFileOperation, Scope, StateInspection, StateStore};

pub use config::{Config, ConfigOverrides};
pub(crate) use config::{http_settings, repository_config};
pub use files::FileCoordinator;
use files::{Lease, Local};
pub use github::{CredentialLookup, GitHubCredential, PlatformServices};
pub use psc_core::{
    error::PscError,
    sync::{SyncConflict, SyncReport},
};
pub use synchronization::SyncCancellation;

use github::{GitHubLink, GitHubSignIn, GitHubTarget};
pub use records::{AppInfo, ConflictInfo, DeviceInfo, Status, WorkspaceInfo};
pub use removed::RemovedNote;
use renewal::{GitHubCycle, Renewal};

const FOLDER_ROUTE: &str = "folder";

/// The answer of a change check.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ChangeCheck {
    /// Nothing moved since the last completed sync.
    Unchanged,
    /// The workspace may have changed, so sync.
    Changed,
    /// The provider asked to wait.
    RateLimited {
        /// When the wait ends, in RFC 3339 UTC.
        next_suggested_sync_at: Option<String>,
    },
}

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
    /// Create an initialized workspace in the selected folder if it is missing.
    InitializeFolder {
        /// Selected workspace directory.
        path: String,
    },
    /// Initialize an empty private GitHub repository if it has no commits.
    InitializeGitHub,
}

/// A connection lifecycle event. Hosts can query the updated status from a callback.
#[derive(Debug, PartialEq, Eq, uniffi::Enum)]
pub enum StatusEvent {
    /// The selected workspace is active.
    Connected,
    /// The route was disconnected.
    Disconnected,
    /// A sync cycle has started.
    SyncStarted,
    /// A sync cycle has finished. The latest report is available from status.
    SyncFinished,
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
    GitHub(Box<GitHubLink>),
}

impl Location {
    fn route(&self) -> &str {
        match self {
            Self::Folder(_) => FOLDER_ROUTE,
            Self::GitHub(_) => github::ROUTE,
        }
    }

    /// Where the route points, so a retained base is never applied to another place.
    fn site(&self) -> String {
        match self {
            Self::Folder(root) => root.display().to_string(),
            Self::GitHub(link) => link.target.site(),
        }
    }
}

struct ActiveConnection {
    location: Location,
    workspace_id: String,
    state_path: PathBuf,
    changes: Mutex<BranchWatch>,
}

/// Whether connecting may create the workspace in an empty repository.
#[derive(Clone, Copy)]
enum Setup {
    ExistingOnly,
    InitializeIfEmpty,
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
    syncing: bool,
    last_report: Option<SyncReport>,
}

struct Transition<'a>(&'a Psc);

impl Drop for Transition<'_> {
    fn drop(&mut self) {
        if let Ok(mut connection) = self.0.connection.lock() {
            connection.transitioning = false;
            connection.syncing = false;
        }
    }
}

/// One app's workspace connection on the current device.
#[derive(uniffi::Object)]
pub struct Psc {
    config: HostConfig,
    services: Option<Box<dyn PlatformServices>>,
    coordinator: Option<Box<dyn FileCoordinator>>,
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
        file_coordinator: Option<Box<dyn FileCoordinator>>,
    ) -> Result<Arc<Self>, PscError> {
        Ok(Arc::new(Self {
            config: config.validated()?,
            services: platform_services,
            coordinator: file_coordinator,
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
                    let saved = self.signed_in(services).await?;
                    let (sign_in, step) = GitHubSignIn::begin(saved, &self.config).await?;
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
            ConnectResponse::InitializeFolder { path } => {
                on_worker(async move { self.initialize_folder(&path).await }).await
            }
            ConnectResponse::GitHub => {
                on_worker(async move { self.connect_github(Setup::ExistingOnly).await }).await
            }
            ConnectResponse::InitializeGitHub => {
                on_worker(async move { self.connect_github(Setup::InitializeIfEmpty).await }).await
            }
        }
    }

    /// Release the route. An explicit request to remove local files is handled by the host.
    ///
    /// Credential and recovery checks run first. A cleanup failure leaves the route disconnected.
    pub fn disconnect(&self, keep_local_files: bool) -> Result<(), PscError> {
        let transition = self.transition()?;
        let state = self.state_path()?;
        let cleanup = if keep_local_files {
            None
        } else {
            if !state.try_exists().map_err(|_| PscError::StorageError)? {
                return Err(PscError::NotConnected);
            }
            let local = canonical_dir(&self.config.local_folder, "local_folder")?;
            let lease = Lease::acquire(self.coordinator()?, &[&local])?;
            Some((local, lease))
        };
        let had_connection = if state.try_exists().map_err(|_| PscError::StorageError)? {
            let mut store = self.open_state(&state)?;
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
            if cleanup.is_some() {
                // The host is about to remove the files, so what was shared no longer matches them.
                session.discard_base()?;
            }
            snapshot.route.is_some()
        } else {
            false
        };
        let mut connection = self.lock()?;
        connection.active = None;
        connection.pending = None;
        connection.last_report = None;
        drop(connection);
        let result = match cleanup {
            Some((local, lease)) => lease.remove_app_files(&local),
            None => Ok(()),
        };
        drop(transition);
        if had_connection {
            self.notify(|| StatusEvent::Disconnected);
        }
        result
    }

    /// Read the connected workspace's current validated identity.
    pub async fn workspace_info(self: Arc<Self>) -> Result<WorkspaceInfo, PscError> {
        on_worker(async move { Ok(self.catalog().await?.workspace.into()) }).await
    }

    /// Open the connected workspace, or confirm an explicit initialization response.
    ///
    /// Without a response this reads the active workspace. A folder or GitHub initialization
    /// response permits only the guarded first marker; existing workspace identity is preserved.
    pub async fn open_or_create_workspace(
        self: Arc<Self>,
        response: Option<ConnectResponse>,
    ) -> Result<WorkspaceInfo, PscError> {
        match response {
            Some(response) => self.complete_connect(response).await,
            None => self.workspace_info().await,
        }
    }

    /// Run a sync cycle with an optional monotonic budget and cooperative cancellation.
    pub async fn sync_now(
        self: Arc<Self>,
        budget_ms: Option<u64>,
        cancellation: Option<Arc<SyncCancellation>>,
    ) -> Result<SyncReport, PscError> {
        let cancellation = cancellation.unwrap_or_default();
        let mut cancel_on_drop = synchronization::CancelOnDrop(Some(cancellation.clone()));
        let worker = workers()?.spawn(async move {
            self.run_sync(budget_ms.map(Duration::from_millis), &cancellation)
                .await
        });
        let report = worker.await.map_err(|_| PscError::StorageError)?;
        cancel_on_drop.0 = None;
        report
    }

    /// Ask whether the workspace changed since the last completed sync.
    ///
    /// On the GitHub route this is one request for the branch tip. It takes no file lease
    /// and writes nothing, except that an expiring GitHub token is renewed and saved. A
    /// synced folder has no cheap test, so it always answers `Changed`. Local edits are
    /// not looked at: sync after making them.
    pub async fn check_for_changes(self: Arc<Self>) -> Result<ChangeCheck, PscError> {
        on_worker(async move { self.run_check().await }).await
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
        let stored = self.inspect_state(&path)?.status()?;
        Ok(Status {
            connected: connection
                .active
                .as_ref()
                .is_some_and(|active| stored.route.as_deref() == Some(active.location.route())),

            route: stored.route,
            last_sync_at: stored.last_sync_at,
            syncing: connection.syncing,
            last_report: connection.last_report.clone(),
        })
    }

    /// Read the conflict records without reading any staged file data.
    pub fn list_conflicts(&self) -> Result<Vec<ConflictInfo>, PscError> {
        let path = self.state_path()?;
        if !path.try_exists().map_err(|_| PscError::StorageError)? {
            return Ok(Vec::new());
        }
        Ok(self
            .inspect_state(&path)?
            .conflicts()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Notes another device's change removed here, newest first.
    ///
    /// PSC keeps the removed bytes until `forget_removed_note`; it never clears them
    /// itself. A moved note is not listed, nor is one whose bytes are back at the same
    /// path. Works while disconnected. An unreadable store is an error, never an empty list.
    pub fn list_removed_notes(&self) -> Result<Vec<RemovedNote>, PscError> {
        removed::list(&self.removed_store(Uncoordinated)?)
    }

    /// The bytes of a listed note, or nothing when `id` is unknown or no longer listed.
    ///
    /// Writing them back is the app's job. The next sync treats the file as new.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI exported methods take owned strings"
    )]
    pub fn read_removed_note(&self, id: String) -> Result<Option<Vec<u8>>, PscError> {
        removed::read(&self.removed_store(Uncoordinated)?, &id)
    }

    /// Delete a removed note's kept bytes for good. An unknown `id` changes nothing.
    ///
    /// Fails with `SyncInProgress` while a sync is running or has that removal to finish.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI exported methods take owned strings"
    )]
    pub fn forget_removed_note(&self, id: String) -> Result<(), PscError> {
        let state = self.state_path()?;
        let local = canonical_dir(&self.config.local_folder, "local_folder")?;
        let data = state.parent().ok_or(PscError::StorageError)?;
        let mut store = state
            .try_exists()
            .map_err(|_| PscError::StorageError)?
            .then(|| self.open_state(&state))
            .transpose()?;
        let session = store.as_mut().map(StateStore::try_sync).transpose()?;
        if let Some(session) = &session
            && session.pending_operations()?.iter().any(|(_, operation)| {
                matches!(operation, PendingFileOperation::Deletion { staging_path, .. }
                    if DeviceFolder::<Uncoordinated>::removal_id(staging_path) == id)
            })
        {
            return Err(PscError::SyncInProgress);
        }
        let lease = Lease::acquire(self.coordinator()?, &[&local, data])?;
        Ok(self.removed_store(lease.platform())?.forget_removal(&id)?)
    }

    /// Approve exactly the deletion batch presented to the host.
    ///
    /// `batch_id` is the identifier carried by the `ConfirmationRequired` error. A batch that
    /// a later sync replaced is refused with `StaleDeletionBatch`.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI exported methods take owned strings"
    )]
    pub fn confirm_pending_deletions(&self, batch_id: String) -> Result<(), PscError> {
        let connection = self.lock()?;
        let active = connection.active.as_ref().ok_or(PscError::NotConnected)?;
        let mut store = self.open_state(&active.state_path)?;
        let mut session = store.try_sync()?;
        let route = session.snapshot()?.route;
        verify_route(route.as_deref(), active.location.route())?;
        if route.is_none() {
            return Err(PscError::NotConnected);
        }
        session.confirm_pending_deletions(&batch_id)?;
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
        let (root, state) = self.selected_folder(path)?;
        let metadata = self
            .folder(&root)?
            .inspect_metadata()
            .map_err(PscError::from)?;
        let workspace = self.bind(state, Location::Folder(root), &metadata, None)?;
        drop(transition);
        self.notify(|| StatusEvent::Connected);
        Ok(workspace)
    }

    async fn initialize_folder(&self, path: &str) -> Result<WorkspaceInfo, PscError> {
        let transition = self.transition()?;
        let (root, state) = self.selected_folder(path)?;
        self.ensure_unbound_or_existing(&state, FOLDER_ROUTE)?;
        let lease = Lease::acquire(self.coordinator()?, &[&root])?;
        let mut remote = self.folder_with(&root, lease.platform())?;
        let candidate = new_id();
        let metadata = self
            .initialize_remote(&state, &mut remote, &candidate)
            .await?;
        let workspace = self.bind(state, Location::Folder(root.clone()), &metadata, None)?;
        drop(remote);
        drop(lease);
        drop(transition);
        self.notify(|| StatusEvent::Connected);
        Ok(workspace)
    }

    fn selected_folder(&self, path: &str) -> Result<(PathBuf, PathBuf), PscError> {
        if !matches!(self.lock()?.pending, Some(Pending::Folder)) {
            return Err(PscError::invalid("connection_response"));
        }
        let root = canonical_dir(Path::new(path), "workspace_folder")?;
        let state = self.state_path()?;
        let local = canonical_dir(&self.config.local_folder, "local_folder")?;
        if state.starts_with(&root) {
            return Err(PscError::invalid("data_dir"));
        }
        if local.starts_with(&root) || root.starts_with(&local) {
            return Err(PscError::invalid("workspace_folder"));
        }
        Ok((root, state))
    }

    async fn connect_github(&self, setup: Setup) -> Result<WorkspaceInfo, PscError> {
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
        let (mut credential, save) = sign_in.complete().await?;
        let mut link = target.link(&credential, &self.config.settings)?;
        let path = self.state_path()?;
        let mut result = self.probe_github(setup, &path, &link.repository).await;
        if matches!(result, Err(PscError::AuthExpired))
            && !save
            && let Some(renewed) = self.after_rejection(&credential).await?
        {
            // One retry with the renewed pair.
            credential = renewed;
            link = target.link(&credential, &self.config.settings)?;
            result = self.probe_github(setup, &path, &link.repository).await;
        }
        let metadata = match result {
            Err(PscError::AuthExpired) if !save => {
                self.forget_rejected_credential(&path, &credential)?;
                return Err(PscError::AuthExpired);
            }
            result => result?,
        };
        let workspace = self.bind(
            path,
            Location::GitHub(Box::new(link)),
            &metadata,
            Some((credential, save)),
        )?;
        drop(transition);
        self.notify(|| StatusEvent::Connected);
        Ok(workspace)
    }

    async fn probe_github(
        &self,
        setup: Setup,
        path: &Path,
        repo: &GitHubRepository,
    ) -> Result<psc_adapter::MetadataSnapshot, PscError> {
        match setup {
            Setup::InitializeIfEmpty => self.initialize_github(path, repo).await,
            Setup::ExistingOnly => github::metadata(repo, &self.config).await,
        }
    }

    /// The saved credential of the GitHub connection already recorded on this device.
    fn renewal<'a>(
        &'a self,
        services: &'a dyn PlatformServices,
    ) -> Result<Option<Renewal<'a>>, PscError> {
        let Some(device) = self.saved_device()? else {
            return Ok(None);
        };
        Ok(Some(Renewal::new(
            services,
            &self.config.app_id,
            &device,
            Box::new(|current| Box::pin(github::refresh(current, &self.config))),
        )))
    }

    async fn signed_in(
        &self,
        services: &dyn PlatformServices,
    ) -> Result<Option<GitHubCredential>, PscError> {
        match self.renewal(services)? {
            Some(renewal) => renewal.sign_in().await,
            None => Ok(None),
        }
    }

    async fn after_rejection(
        &self,
        rejected: &GitHubCredential,
    ) -> Result<Option<GitHubCredential>, PscError> {
        match self.renewal(self.platform_services()?)? {
            Some(renewal) => renewal.after_rejection(&rejected.access_token).await,
            None => Ok(None),
        }
    }

    fn bind(
        &self,
        state_path: PathBuf,
        location: Location,
        metadata: &psc_adapter::MetadataSnapshot,
        credential: Option<(GitHubCredential, bool)>,
    ) -> Result<WorkspaceInfo, PscError> {
        let candidate = new_id();
        let workspace = connect_workspace(
            metadata,
            &self.config.settings,
            &self.config.app_id,
            &self.config.app_folder_name,
            &candidate,
        )
        .map_err(|error| PscError::from(&error))?;
        let mut store = StateStore::open(
            &state_path,
            Scope {
                workspace_id: &workspace.workspace_id,
                app_id: &self.config.app_id,
            },
            &candidate,
        )?
        .with_busy_timeout(self.state_busy_timeout())?;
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
        session.bind_route_at(location.route(), Some(&location.site()))?;
        let mut connection = self.lock()?;
        connection.active = Some(Arc::new(ActiveConnection {
            state_path,
            location,
            workspace_id: workspace.workspace_id.clone(),
            changes: Mutex::default(),
        }));
        connection.pending = None;
        connection.last_report = None;
        Ok(workspace.into())
    }

    fn coordinator(&self) -> Result<&dyn FileCoordinator, PscError> {
        self.coordinator
            .as_deref()
            .ok_or(PscError::GuardUnavailable)
    }

    fn ensure_unbound_or_existing(&self, state: &Path, route: &str) -> Result<bool, PscError> {
        if !state.try_exists().map_err(|_| PscError::StorageError)? {
            return Ok(false);
        }
        let snapshot = self.open_state(state)?.snapshot()?;
        self.verify_app(&snapshot.app_id)?;
        verify_route(snapshot.route.as_deref(), route)?;
        Ok(true)
    }

    async fn initialize_remote(
        &self,
        state: &Path,
        remote: &mut impl StorageAdapter,
        candidate: &str,
    ) -> Result<psc_adapter::MetadataSnapshot, PscError> {
        // Existing device state may only reconnect to its original workspace. In particular
        // it cannot initialize a newly selected, empty destination.
        if state.try_exists().map_err(|_| PscError::StorageError)? {
            return remote.metadata().await.map_err(PscError::from);
        }
        open_workspace(
            remote,
            &self.config.settings,
            candidate,
            &self.config.app_id,
            time::OffsetDateTime::now_utc(),
        )
        .await
        .map_err(|error| PscError::from(&error))?;
        remote.metadata().await.map_err(PscError::from)
    }

    async fn initialize_github(
        &self,
        state: &Path,
        repo: &GitHubRepository,
    ) -> Result<psc_adapter::MetadataSnapshot, PscError> {
        if !self.ensure_unbound_or_existing(state, github::ROUTE)? {
            github::bootstrap_if_empty(repo, &self.config, &new_id()).await?;
        }
        github::metadata(repo, &self.config).await
    }

    async fn run_sync(
        &self,
        budget: Option<Duration>,
        cancellation: &SyncCancellation,
    ) -> Result<SyncReport, PscError> {
        let transition = self.transition()?;
        let active = {
            let mut connection = self.lock()?;
            let active = connection.active.clone().ok_or(PscError::NotConnected)?;
            connection.syncing = true;
            active
        };
        self.notify(|| StatusEvent::SyncStarted);
        let mut status = SyncStatus::default();
        let profile = AppProfile {
            display_name: &self.config.app_display_name,
            folder: &self.config.app_folder_name,
            app_format: NonZeroU32::new(self.config.app_format)
                .ok_or_else(|| PscError::invalid("app_format"))?,
            app_version: &self.config.app_version,
            platform: std::env::consts::OS,
        };
        let mut run = status.start(
            &self.config.settings,
            SyncOptions {
                app: &profile,
                device: ConflictContext {
                    device_label: &self.config.device_label,
                    now: time::OffsetDateTime::now_utc(),
                },
                cancel: &cancellation.0,
                budget,
            },
            |_| {},
        );
        let result = self.cycle_on_route(active, &mut run).await;
        let observed = run.observed_checkpoint().map(str::to_owned);
        let (core_outcome, public_error) = match result {
            Ok(()) => (Ok(()), None),
            Err(CycleError::Engine(error)) => (Err(error), None),
            Err(CycleError::Public(error)) => (Ok(()), Some(error)),
        };
        let mut report = status.finish(run, &core_outcome, |_| {}).clone();
        if let Some(error) = public_error {
            report.error = Some(error);
        }
        // A retried cycle lists its deferred paths again.
        report.unavailable_files.sort_unstable();
        report.unavailable_files.dedup();
        // A file over the size limit fails every sync until someone changes it, so change
        // checks stop asking for one until the workspace moves again.
        if let Some(active) = self.lock()?.active.clone() {
            active
                .changes
                .lock()
                .map_err(|_| PscError::StorageError)?
                .set_stuck(
                    observed
                        .filter(|_| matches!(report.error, Some(PscError::FileTooLarge { .. }))),
                );
        }
        self.lock()?.last_report = Some(report.clone());
        drop(transition);
        self.notify(|| StatusEvent::SyncFinished);
        Ok(report)
    }

    async fn cycle_on_route(
        &self,
        active: Arc<ActiveConnection>,
        run: &mut SyncRun<'_>,
    ) -> Result<(), CycleError> {
        if matches!(active.location, Location::GitHub(_)) {
            run.check()?;
            if let Some(renewal) = self.renewal(self.online_services()?)? {
                let margin =
                    Duration::from_secs(self.config.settings.github_token_refresh_margin_seconds);
                let mut cycle = GitHubSync {
                    psc: self,
                    active,
                    run,
                };
                return renewal.run(margin, &mut cycle).await;
            }
        }
        self.sync_cycle(&active, run).await
    }

    async fn sync_cycle(
        &self,
        active: &ActiveConnection,
        run: &mut SyncRun<'_>,
    ) -> Result<(), CycleError> {
        run.check()?;
        if self.state_path()? != active.state_path {
            return Err(PscError::NotConnected.into());
        }
        let local = canonical_dir(&self.config.local_folder, "local_folder")?;
        let data = active.state_path.parent().ok_or(PscError::StorageError)?;
        let paths = self.cycle_paths(&active.location, &local, data)?;
        let lease = Lease::acquire(self.coordinator()?, &paths)?;
        run.check()?;
        let mut local = Local {
            disk: DeviceFolder::open(
                &local,
                data,
                &self.config.app_id,
                self.config.settings.max_file_size_bytes,
                lease.platform(),
            )
            .map_err(PscError::from)?,
            root: local,
            settings: self.config.settings.clone(),
        };
        let mut store = self.open_state(&active.state_path)?;
        let mut session = store.try_sync().map_err(PscError::from)?;
        let snapshot = session.snapshot().map_err(PscError::from)?;
        self.verify_app(&snapshot.app_id)?;
        if snapshot.workspace_id != active.workspace_id
            || snapshot.route.as_deref() != Some(active.location.route())
        {
            return Err(PscError::NotConnected.into());
        }
        match &active.location {
            Location::Folder(root) => {
                let mut remote = self.folder_with(root, lease.platform())?;
                sync::sync(
                    &mut session,
                    &mut local,
                    &mut remote,
                    &self.config.settings,
                    run,
                )
                .await?;
            }
            Location::GitHub(link) => {
                let mut remote = github::adapter(&link.repository, &self.config)?;
                sync::sync(
                    &mut session,
                    &mut local,
                    &mut remote,
                    &self.config.settings,
                    run,
                )
                .await?;
            }
        }
        Ok(())
    }

    /// The folders one cycle must hold. A folder route must not overlap local data.
    fn cycle_paths<'a>(
        &self,
        location: &'a Location,
        local: &'a Path,
        data: &'a Path,
    ) -> Result<Vec<&'a Path>, PscError> {
        let mut paths = vec![local, data];
        if let Location::Folder(root) = location {
            if local.starts_with(root) || root.starts_with(local) || data.starts_with(root) {
                return Err(PscError::invalid("workspace_folder"));
            }
            paths.push(root);
        } else {
            self.online_services()?;
        }
        Ok(paths)
    }

    /// This device's identifier, once a GitHub connection may have been recorded here.
    fn saved_device(&self) -> Result<Option<String>, PscError> {
        let path = self.state_path()?;
        if !path.try_exists().map_err(|_| PscError::StorageError)? {
            return Ok(None);
        }
        let snapshot = self.open_state(&path)?.snapshot()?;
        self.verify_app(&snapshot.app_id)?;
        verify_route(snapshot.route.as_deref(), github::ROUTE)?;
        Ok(Some(snapshot.device_id))
    }

    fn forget_rejected_credential(
        &self,
        path: &Path,
        rejected: &GitHubCredential,
    ) -> Result<(), PscError> {
        let mut store = self.open_state(path)?;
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

    fn state_busy_timeout(&self) -> Duration {
        Duration::from_millis(self.config.settings.state_busy_timeout_ms)
    }

    fn open_state(&self, path: &Path) -> Result<StateStore, PscError> {
        Ok(StateStore::open_existing(path)?.with_busy_timeout(self.state_busy_timeout())?)
    }

    fn inspect_state(&self, path: &Path) -> Result<StateInspection, PscError> {
        Ok(StateInspection::open(path)?.with_busy_timeout(self.state_busy_timeout())?)
    }

    fn removed_store<P: FolderPlatform>(&self, platform: P) -> Result<DeviceFolder<P>, PscError> {
        let state = self.state_path()?;
        let local = canonical_dir(&self.config.local_folder, "local_folder")?;
        let data = state.parent().ok_or(PscError::StorageError)?;
        Ok(DeviceFolder::open(
            &local,
            data,
            &self.config.app_id,
            self.config.settings.max_file_size_bytes,
            platform,
        )?)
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
        self.folder_with(root, Uncoordinated)
    }

    fn folder_with<P: FolderPlatform>(
        &self,
        root: &Path,
        platform: P,
    ) -> Result<FolderAdapter<P>, PscError> {
        FolderAdapter::open(
            root,
            FolderConfig {
                app_id: &self.config.app_id,
                app_folder: &self.config.app_folder_name,
                metadata_folder: &self.config.settings.psc_metadata_dir_name,
                max_file_size_bytes: self.config.settings.max_file_size_bytes,
            },
            platform,
        )
        .map_err(PscError::from)
    }

    async fn catalog(&self) -> Result<WorkspaceCatalog, PscError> {
        let active = self.lock()?.active.clone().ok_or(PscError::NotConnected)?;
        let status = self.inspect_state(&active.state_path)?.status()?;
        if status.route.as_deref() != Some(active.location.route()) {
            return Err(PscError::NotConnected);
        }
        let metadata = match &active.location {
            Location::Folder(root) => self
                .folder(root)?
                .inspect_metadata()
                .map_err(PscError::from)?,
            Location::GitHub(link) => {
                self.online_services()?;
                github::metadata(&link.repository, &self.config).await?
            }
        };
        read_workspace_catalog(
            &metadata,
            &self.config.settings,
            &active.workspace_id,
            &self.config.app_id,
        )
        .map_err(|error| PscError::from(&error))
    }

    /// Rebuild the GitHub client around a newer credential and make it the active one.
    fn relink(
        &self,
        active: &ActiveConnection,
        credential: &GitHubCredential,
    ) -> Result<Arc<ActiveConnection>, PscError> {
        let Location::GitHub(link) = &active.location else {
            return Err(PscError::NotConnected);
        };
        let link = link.target.link(credential, &self.config.settings)?;
        let memory =
            std::mem::take(&mut *active.changes.lock().map_err(|_| PscError::StorageError)?);
        let active = Arc::new(ActiveConnection {
            location: Location::GitHub(Box::new(link)),
            workspace_id: active.workspace_id.clone(),
            state_path: active.state_path.clone(),
            changes: Mutex::new(memory),
        });
        self.lock()?.active = Some(active.clone());
        Ok(active)
    }

    async fn run_check(&self) -> Result<ChangeCheck, PscError> {
        let active = {
            let connection = self.lock()?;
            if connection.transitioning {
                return Err(PscError::SyncInProgress);
            }
            connection.active.clone().ok_or(PscError::NotConnected)?
        };
        let status = self.inspect_state(&active.state_path)?.status()?;
        if status.route.as_deref() != Some(active.location.route()) {
            return Err(PscError::NotConnected);
        }
        if matches!(active.location, Location::Folder(_)) {
            return Ok(ChangeCheck::Changed);
        }
        let mut check = GitHubCheck {
            psc: self,
            active,
            answer: None,
        };
        let result = match self.renewal(self.online_services()?)? {
            Some(renewal) => {
                let margin =
                    Duration::from_secs(self.config.settings.github_token_refresh_margin_seconds);
                renewal.run(margin, &mut check).await
            }
            None => check.attempt().await,
        };
        match result {
            Ok(()) => check.answer.ok_or(PscError::StorageError),
            Err(CycleError::Public(PscError::RateLimited {
                retry_after_seconds,
            })) => Ok(ChangeCheck::RateLimited {
                next_suggested_sync_at: retry_after_seconds
                    .and_then(|delay| next_suggested(time::OffsetDateTime::now_utc(), delay)),
            }),
            Err(CycleError::Public(error)) => Err(error),
            Err(CycleError::Engine(error)) => Err(PscError::from(&error)),
        }
    }

    async fn check_tip(&self, active: &ActiveConnection) -> Result<ChangeCheck, PscError> {
        let Location::GitHub(link) = &active.location else {
            return Ok(ChangeCheck::Changed);
        };
        let synced = self.inspect_state(&active.state_path)?.checkpoint()?;
        // A copy, so no lock is held during the request.
        let mut watch = active
            .changes
            .lock()
            .map_err(|_| PscError::StorageError)?
            .clone();
        if synced.is_none() && !watch.is_stuck() {
            return Ok(ChangeCheck::Changed);
        }
        let answer = github::tip_if_changed(&link.repository, watch.etag()).await?;
        let moved = watch
            .moved(answer, synced.as_deref())
            .map_err(github::repository_error)?;
        *active.changes.lock().map_err(|_| PscError::StorageError)? = watch;
        Ok(if moved {
            ChangeCheck::Changed
        } else {
            ChangeCheck::Unchanged
        })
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

enum CycleError {
    Engine(SyncError),
    Public(PscError),
}

impl From<PscError> for CycleError {
    fn from(value: PscError) -> Self {
        Self::Public(value)
    }
}

/// A change check whose client can be rebuilt around a renewed token.
struct GitHubCheck<'a> {
    psc: &'a Psc,
    active: Arc<ActiveConnection>,
    answer: Option<ChangeCheck>,
}

impl GitHubCycle for GitHubCheck<'_> {
    fn access_token(&self) -> String {
        access_token(&self.active)
    }

    fn adopt(&mut self, credential: &GitHubCredential) -> Result<(), PscError> {
        self.active = self.psc.relink(&self.active, credential)?;
        Ok(())
    }

    async fn attempt(&mut self) -> Result<(), CycleError> {
        self.answer = Some(self.psc.check_tip(&self.active).await?);
        Ok(())
    }
}

fn access_token(active: &ActiveConnection) -> String {
    match &active.location {
        Location::GitHub(link) => link.access_token.clone(),
        Location::Folder(_) => String::new(),
    }
}

/// A GitHub sync whose client can be rebuilt around a renewed token.
struct GitHubSync<'a, 'run> {
    psc: &'a Psc,
    active: Arc<ActiveConnection>,
    run: &'a mut SyncRun<'run>,
}

impl GitHubCycle for GitHubSync<'_, '_> {
    fn access_token(&self) -> String {
        access_token(&self.active)
    }

    fn adopt(&mut self, credential: &GitHubCredential) -> Result<(), PscError> {
        self.active = self.psc.relink(&self.active, credential)?;
        Ok(())
    }

    async fn attempt(&mut self) -> Result<(), CycleError> {
        self.psc.sync_cycle(&self.active, self.run).await
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn canonical_dir(path: &Path, field: &str) -> Result<PathBuf, PscError> {
    path.canonicalize()
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| PscError::invalid(field))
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
