//! Typed UniFFI boundary for consuming applications.

mod config;
mod error;
mod records;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

use psc_adapter::AdapterError;
use psc_core::{
    config::HostConfig,
    workspace::{WorkspaceCatalog, connect_workspace, read_workspace_catalog},
};
use psc_folder::{FolderAdapter, FolderConfig, Uncoordinated};
use psc_state::{Scope, StateInspection, StateStore};

pub use config::{Config, ConfigOverrides};
pub use error::PscError;
pub use records::{AppInfo, ConflictInfo, DeviceInfo, Status, WorkspaceInfo};

const FOLDER_ROUTE: &str = "folder";

/// Workspace route to open on this device.
#[derive(uniffi::Enum)]
pub enum Route {
    /// Ask the host to select an existing folder workspace.
    Folder,
}

/// Next action in the connection handshake.
#[derive(Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectStep {
    /// The host must ask the user for a workspace folder.
    RequestFolder,
}

/// Host response to a connection request.
#[derive(uniffi::Enum)]
pub enum ConnectResponse {
    /// Path of the workspace selected through the platform's folder picker.
    Folder {
        /// The chosen directory.
        path: String,
    },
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

struct FolderConnection {
    root: PathBuf,
    workspace_id: String,
    state_path: PathBuf,
}

#[derive(Default)]
struct ConnectionState {
    active: Option<FolderConnection>,
    folder_requested: bool,
}

/// One app's workspace connection on the current device.
#[derive(uniffi::Object)]
pub struct Psc {
    config: HostConfig,
    connection: Mutex<ConnectionState>,
    listeners: Mutex<Vec<Weak<Subscription>>>,
}

#[uniffi::export]
impl Psc {
    /// Validate host configuration. No files or directories are created here.
    #[uniffi::constructor]
    pub fn new(config: Config) -> Result<Arc<Self>, PscError> {
        Ok(Arc::new(Self {
            config: config.validated()?,
            connection: Mutex::default(),
            listeners: Mutex::default(),
        }))
    }

    /// Begin a connection to the selected route.
    pub fn begin_connect(&self, route: Route) -> Result<ConnectStep, PscError> {
        let mut connection = self.lock()?;
        match route {
            Route::Folder => {
                connection.folder_requested = true;
                Ok(ConnectStep::RequestFolder)
            }
        }
    }

    /// Validate the selected workspace and commit the device-local route binding.
    pub async fn complete_connect(
        self: Arc<Self>,
        response: ConnectResponse,
    ) -> Result<WorkspaceInfo, PscError> {
        blocking(move || self.connect_folder(response)).await
    }

    /// Release the route, leaving the local files and conflict records in place.
    pub fn disconnect(&self, keep_local_files: bool) -> Result<(), PscError> {
        if !keep_local_files {
            return Err(PscError::invalid("keep_local_files"));
        }
        let mut connection = self.lock()?;
        let state = self.state_path()?;
        let had_connection = if state.try_exists().map_err(|_| PscError::StorageError)? {
            let mut store = StateStore::open_existing(&state)?;
            let mut session = store.try_sync()?;
            let route = session.snapshot()?.route;
            verify_folder_route(route.as_deref())?;
            let connected = route.is_some();
            session.disconnect_route()?;
            connected
        } else {
            false
        };
        *connection = ConnectionState::default();
        drop(connection);
        if had_connection {
            self.notify(|| StatusEvent::Disconnected);
        }
        Ok(())
    }

    /// Read the connected workspace's current validated identity.
    pub async fn workspace_info(self: Arc<Self>) -> Result<WorkspaceInfo, PscError> {
        blocking(move || Ok(self.catalog()?.workspace.into())).await
    }

    /// Read registered apps from the connected workspace.
    pub async fn list_apps(self: Arc<Self>) -> Result<Vec<AppInfo>, PscError> {
        blocking(move || Ok(self.catalog()?.apps.into_iter().map(Into::into).collect())).await
    }

    /// Read device status records for this application.
    pub async fn list_devices(self: Arc<Self>) -> Result<Vec<DeviceInfo>, PscError> {
        blocking(move || {
            Ok(self
                .catalog()?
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
            connected: connection.active.is_some() && stored.route.as_deref() == Some(FOLDER_ROUTE),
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
        verify_folder_route(route.as_deref())?;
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
    fn connect_folder(&self, response: ConnectResponse) -> Result<WorkspaceInfo, PscError> {
        let mut connection = self.lock()?;
        if !connection.folder_requested {
            return Err(PscError::invalid("connection_response"));
        }

        let ConnectResponse::Folder { path } = response;
        let root = canonical_dir(Path::new(&path), "workspace_folder")?;
        let state_path = self.state_path()?;
        if state_path.starts_with(&root) {
            return Err(PscError::invalid("data_dir"));
        }

        let device_id = uuid::Uuid::new_v4().to_string();
        let metadata = self
            .folder(&root)?
            .inspect_metadata()
            .map_err(folder_error)?;
        let workspace = connect_workspace(
            &metadata,
            &self.config.settings,
            &self.config.app_id,
            &self.config.app_folder_name,
            &device_id,
        )
        .map_err(|error| PscError::from(error.public_error()))?;

        let mut store = StateStore::open(
            &state_path,
            Scope {
                workspace_id: &workspace.workspace_id,
                app_id: &self.config.app_id,
            },
            &device_id,
        )?;
        store.try_sync()?.bind_route(FOLDER_ROUTE)?;
        connection.active = Some(FolderConnection {
            root,
            workspace_id: workspace.workspace_id.clone(),
            state_path,
        });
        connection.folder_requested = false;
        drop(connection);
        self.notify(|| StatusEvent::Connected);
        Ok(workspace.into())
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

    fn catalog(&self) -> Result<WorkspaceCatalog, PscError> {
        let connection = self.lock()?;
        let active = connection.active.as_ref().ok_or(PscError::NotConnected)?;
        let status = StateInspection::open(&active.state_path)?.status()?;
        if status.route.as_deref() != Some(FOLDER_ROUTE) {
            return Err(PscError::NotConnected);
        }
        let metadata = self
            .folder(&active.root)?
            .inspect_metadata()
            .map_err(folder_error)?;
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

fn verify_folder_route(route: Option<&str>) -> Result<(), PscError> {
    if let Some(route) = route
        && route != FOLDER_ROUTE
    {
        return Err(PscError::RouteMismatch {
            expected_route: route.into(),
            requested_route: FOLDER_ROUTE.into(),
        });
    }
    Ok(())
}

async fn blocking<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T, PscError> + Send + 'static,
) -> Result<T, PscError> {
    static WORKERS: OnceLock<Result<tokio::runtime::Runtime, std::io::Error>> = OnceLock::new();
    let workers = WORKERS.get_or_init(|| tokio::runtime::Builder::new_multi_thread().build());
    workers
        .as_ref()
        .map_err(|_| PscError::StorageError)?
        .spawn_blocking(operation)
        .await
        .map_err(|_| PscError::StorageError)?
}
