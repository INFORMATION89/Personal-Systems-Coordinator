//! Route selection for the standalone developer CLI.

use std::path::Path;
use std::time::Duration;

use psc_adapter::{MetadataSnapshot, StorageAdapter};
use psc_core::{
    config::Settings,
    sync::SyncError,
    workspace::{connect_workspace, initial_workspace_marker, validate_connection},
};
use psc_folder::{FolderAdapter, FolderConfig, Uncoordinated};
use psc_github::{AdapterConfig, GitHubRepository, RepositoryConfig, RepositoryError};
use psc_state::{Scope, StateError, StateStore};
use psc_transport::{
    HttpClient, HttpSettings, Url,
    auth::{AuthClient, DeviceSignIn},
};

/// Device-local state and the app identity supplied by the CLI.
pub struct Connection<'a> {
    /// Device-local state database path.
    pub state: &'a Path,
    /// App identifier in workspace metadata.
    pub app_id: &'a str,
    /// App's folder in the workspace.
    pub app_folder: &'a str,
    /// UUID used for a newly created device database.
    pub device_id: &'a str,
}

/// Verify an initialized folder workspace and bind the device state.
pub fn connect_folder(connection: &Connection<'_>, root: &Path) -> Result<(), String> {
    let settings = Settings::default();
    let root = root.canonicalize().map_err(|_| "invalid_folder")?;
    let path = local_path(connection.state)?;
    if path.starts_with(&root) {
        return Err("state_inside_workspace".into());
    }
    let adapter = FolderAdapter::open(
        &root,
        FolderConfig {
            app_id: connection.app_id,
            app_folder: connection.app_folder,
            metadata_folder: &settings.psc_metadata_dir_name,
            max_file_size_bytes: settings.max_file_size_bytes,
        },
        Uncoordinated,
    )
    .map_err(|error| sync_error(error.into()))?;
    let route = adapter.route_id().ok_or("invalid_route")?;
    verify_bound_route(&path, route)?;
    let metadata = adapter
        .inspect_metadata()
        .map_err(|error| sync_error(error.into()))?;
    bind(connection, &path, &settings, route, &metadata)
}

/// Authentication for one GitHub connection check. Credentials are held in memory only.
pub enum GitHubAuthorization<'a> {
    /// Access token passed directly by the developer's credential tool.
    AccessToken(&'a str),
    /// Obtain a token using the test GitHub App's device flow.
    Device {
        /// GitHub App client ID from host configuration.
        client_id: &'a str,
        /// Show the browser URL and user code to the person authorizing the CLI.
        show_code: &'a dyn Fn(&str, &str),
    },
}

/// Bind a private GitHub workspace. An explicit workspace UUID permits a first commit
/// when the selected repository is empty and the state path is unused.
pub fn connect_github(
    connection: &Connection<'_>,
    owner: &str,
    repository: &str,
    branch: Option<&str>,
    bootstrap: Option<&str>,
    authorization: GitHubAuthorization<'_>,
) -> Result<(), String> {
    let settings = Settings::default();
    let client = HttpClient::new(HttpSettings {
        timeout: Duration::from_millis(settings.request_timeout_ms),
        max_retries: settings.max_retries,
        initial_backoff: Duration::from_millis(settings.initial_backoff_ms),
        max_backoff: Duration::from_millis(settings.max_backoff_ms),
    })
    .map_err(|error| error.to_string())?;
    let path = local_path(connection.state)?;
    validate_connection(
        &settings,
        connection.app_id,
        connection.app_folder,
        connection.device_id,
    )
    .map_err(sync_error)?;
    runtime()?.block_on(async {
        verify_bound_route(&path, "github")?;
        let credentials;
        let token = match authorization {
            GitHubAuthorization::AccessToken(token) => token,
            GitHubAuthorization::Device {
                client_id,
                show_code,
            } => {
                let parse = |url| Url::parse(url).map_err(|_| "invalid_auth_configuration");
                let auth = AuthClient::new(client.clone(), settings.max_file_size_bytes);
                let sign_in = DeviceSignIn::begin(
                    client_id.into(),
                    parse("https://github.com/login/device/code")?,
                    parse("https://github.com/login/oauth/access_token")?,
                    Duration::MAX,
                    &auth,
                )
                .await
                .map_err(|error| error.to_string())?;
                show_code(sign_in.verification_url().as_str(), sign_in.user_code());
                credentials = sign_in
                    .complete(&auth)
                    .await
                    .map_err(|error| error.to_string())?;
                credentials.access_token()
            }
        };
        let repository = GitHubRepository::new(
            RepositoryConfig {
                owner: owner.into(),
                name: repository.into(),
                branch: branch.unwrap_or(&settings.github_default_branch).into(),
                user_agent: concat!("psc-cli/", env!("CARGO_PKG_VERSION")).into(),
                max_response_bytes: settings.max_file_size_bytes,
                max_file_bytes: settings.github_file_size_limit_bytes(),
                max_tree_requests: settings.github_max_tree_requests,
                max_inline_bytes: settings.github_inline_content_max_bytes,
            },
            token,
            client,
        )
        .map_err(|error| error.to_string())?;
        let mut adapter = repository
            .adapter(AdapterConfig {
                app_id: connection.app_id,
                app_folder: connection.app_folder,
                metadata_folder: &settings.psc_metadata_dir_name,
                commit_message: "Sync PSC workspace",
            })
            .map_err(|error| error.to_string())?;
        let route = adapter.route_id().ok_or("invalid_route")?.to_owned();
        if let Some(workspace_id) = bootstrap
            && !path.exists()
        {
            match repository.snapshot().await {
                Ok(_) => {}
                Err(RepositoryError::BranchMissing | RepositoryError::GitDatabaseConflict) => {
                    let (marker_path, bytes) = initial_workspace_marker(
                        &settings,
                        workspace_id,
                        connection.app_id,
                        time::OffsetDateTime::now_utc(),
                    )
                    .map_err(sync_error)?;
                    match repository
                        .bootstrap(&marker_path, &bytes, "Initialize PSC workspace")
                        .await
                    {
                        Ok(_)
                        | Err(
                            RepositoryError::StaleObservation | RepositoryError::Http(409 | 422),
                        ) => {
                            // Another device may have initialized it. Re-read and
                            // validate the winner rather than attempting a second write.
                        }
                        Err(error) => return Err(error.to_string()),
                    }
                }
                Err(error) => return Err(error.to_string()),
            }
        }
        let metadata = adapter
            .metadata()
            .await
            .map_err(|error| sync_error(error.into()))?;
        bind(connection, &path, &settings, &route, &metadata)
    })
}

/// Disconnect an existing state database while keeping local and remote files.
pub fn disconnect(path: &Path) -> Result<(), String> {
    StateStore::open_existing(path)
        .and_then(|mut state| state.try_sync()?.disconnect_route())
        .map_err(state_error)
}

fn bind(
    connection: &Connection<'_>,
    path: &Path,
    settings: &Settings,
    route: &str,
    metadata: &MetadataSnapshot,
) -> Result<(), String> {
    let workspace = connect_workspace(
        metadata,
        settings,
        connection.app_id,
        connection.app_folder,
        connection.device_id,
    )
    .map_err(sync_error)?;
    StateStore::open(
        path,
        Scope {
            workspace_id: &workspace.workspace_id,
            app_id: connection.app_id,
        },
        connection.device_id,
    )
    .and_then(|mut state| state.try_sync()?.bind_route(route))
    .map_err(state_error)
}

fn verify_bound_route(path: &Path, route: &str) -> Result<(), String> {
    if path.exists()
        && let Some(expected_route) = psc_state::StateInspection::open(path)
            .and_then(|mut state| state.status())
            .map_err(state_error)?
            .route
        && route != expected_route
    {
        return Err(state_error(StateError::RouteMismatch {
            expected_route,
            requested_route: route.into(),
        }));
    }
    Ok(())
}

fn local_path(path: &Path) -> Result<std::path::PathBuf, String> {
    match path.canonicalize() {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let name = path.file_name().ok_or("invalid_state_path")?;
            let parent = path
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            if std::fs::symlink_metadata(path).is_ok() {
                return Err("invalid_state_path".into());
            }
            parent
                .canonicalize()
                .map(|path| path.join(name))
                .map_err(|_| "invalid_state_path".into())
        }
        Err(_) => Err("invalid_state_path".into()),
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "transport_unavailable".into())
}

fn state_error(error: StateError) -> String {
    match error {
        StateError::RouteMismatch {
            expected_route,
            requested_route,
        } => {
            format!("route_mismatch (bound: {expected_route}, requested: {requested_route})")
        }
        error => error.to_string(),
    }
}

fn sync_error(error: SyncError) -> String {
    match error {
        SyncError::State(error) => state_error(error),
        error => serde_json::to_value(psc_core::error::PscError::from(&error))
            .ok()
            .and_then(|error| {
                error
                    .get("code")
                    .and_then(|code| code.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "storage_error".into()),
    }
}
