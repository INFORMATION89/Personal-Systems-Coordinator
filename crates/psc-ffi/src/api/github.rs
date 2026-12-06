use std::time::{Duration, SystemTime, UNIX_EPOCH};

use psc_adapter::{MetadataSnapshot, StorageAdapter};
use psc_core::config::{HostConfig, Settings};
use psc_github::{AdapterConfig, GitHubRepository, RepositoryConfig, RepositoryError};
use psc_transport::{
    HttpClient, HttpError, HttpSettings, Url,
    auth::{AuthClient, AuthError, Credentials, DeviceSignIn},
};

use super::{ConnectStep, PscError};

pub(super) const ROUTE: &str = "github";
const DEVICE_URL: &str = "https://github.com/login/device/code";
const TOKEN_URL: &str = "https://github.com/login/oauth/access_token";

/// GitHub credentials the host must keep in platform-protected storage.
#[derive(uniffi::Record)]
pub struct GitHubCredential {
    /// The token used for GitHub API requests.
    pub access_token: String,
    /// Optional OAuth refresh token.
    pub refresh_token: Option<String>,
    /// Access-token expiration in Unix seconds, when supplied by GitHub.
    pub expires_at: Option<u64>,
}

impl GitHubCredential {
    pub(super) fn usable(&self, now: SystemTime) -> bool {
        !self.access_token.is_empty()
            && self.expires_at.is_none_or(|expires_at| {
                now.duration_since(UNIX_EPOCH)
                    .is_ok_and(|now| now.as_secs() < expires_at)
            })
    }
}

impl From<Credentials> for GitHubCredential {
    fn from(value: Credentials) -> Self {
        Self {
            access_token: value.access_token().into(),
            refresh_token: value.refresh_token().map(str::to_owned),
            expires_at: value.expires_at(),
        }
    }
}

/// The host's result when reading the app's secure credential store.
#[derive(uniffi::Enum)]
pub enum CredentialLookup {
    /// No credentials are saved for this connection.
    Missing,
    /// The host recovered saved credentials.
    Available {
        /// Stored credentials.
        credential: GitHubCredential,
    },
    /// The platform store could not be read.
    Unavailable,
}

/// Platform operations that the GitHub connection needs from its host.
///
/// The stable connection key is local to this app and device. The host supplies an
/// implementation backed by its secure credential store. Callbacks can arrive on a worker thread.
#[uniffi::export(callback_interface)]
pub trait PlatformServices: Send + Sync {
    /// Load the credentials associated with this connection key.
    fn load_github_credential(&self, connection: String) -> CredentialLookup;
    /// Atomically save credentials and return whether the platform accepted them.
    fn save_github_credential(&self, connection: String, credential: GitHubCredential) -> bool;
    /// Delete the credentials. Return true if the key is now absent.
    fn delete_github_credential(&self, connection: String) -> bool;
    /// Return whether the host knows that the network is unavailable.
    fn is_offline(&self) -> bool;
}

pub(super) fn credential_key(app: &str, device: &str) -> String {
    format!("psc/{app}/{device}/{ROUTE}")
}

pub(super) struct GitHubTarget {
    owner: String,
    repository: String,
    branch: String,
}

impl GitHubTarget {
    pub(super) fn new(
        owner: String,
        repository: String,
        branch: Option<String>,
        settings: &Settings,
    ) -> Result<Self, PscError> {
        let branch = branch.unwrap_or_else(|| settings.github_default_branch.clone());
        let component = |value: &str| {
            !value.is_empty()
                && !matches!(value, "." | "..")
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        };
        if !component(&owner) || !component(&repository) {
            return Err(PscError::invalid("github_repository"));
        }
        if branch.split('/').any(|part| {
            part.is_empty()
                || matches!(part, "." | "..")
                || part.contains(['\\', '\0'])
                || part.chars().any(char::is_control)
        }) {
            return Err(PscError::invalid("github_branch"));
        }
        Ok(Self {
            owner,
            repository,
            branch,
        })
    }

    pub(super) fn repository(
        self,
        credential: &GitHubCredential,
        settings: &Settings,
    ) -> Result<GitHubRepository, PscError> {
        GitHubRepository::new(
            RepositoryConfig {
                owner: self.owner,
                name: self.repository,
                branch: self.branch,
                user_agent: concat!("psc/", env!("CARGO_PKG_VERSION")).into(),
                max_response_bytes: settings.max_file_size_bytes,
                max_file_bytes: settings.github_file_size_limit_bytes(),
                max_tree_requests: settings.github_max_tree_requests,
                max_inline_bytes: settings.github_inline_content_max_bytes,
            },
            &credential.access_token,
            http(settings)?,
        )
        .map_err(repository_error)
    }
}

pub(super) enum GitHubSignIn {
    Saved(GitHubCredential),
    Device {
        flow: Box<DeviceSignIn>,
        auth: AuthClient,
    },
}

impl GitHubSignIn {
    pub(super) async fn begin(
        lookup: CredentialLookup,
        config: &HostConfig,
    ) -> Result<(Self, ConnectStep), PscError> {
        match lookup {
            CredentialLookup::Available { credential } if credential.usable(SystemTime::now()) => {
                return Ok((Self::Saved(credential), ConnectStep::Ready));
            }
            CredentialLookup::Unavailable => return Err(PscError::CredentialStorage),
            CredentialLookup::Missing | CredentialLookup::Available { .. } => {}
        }
        let client_id = config
            .provider_client_ids
            .get(ROUTE)
            .ok_or_else(|| PscError::invalid("provider_client_ids"))?;
        let parse = |url| Url::parse(url).map_err(|_| PscError::invalid("github_auth_endpoint"));
        let auth = AuthClient::new(http(&config.settings)?, config.settings.max_file_size_bytes);
        let flow = DeviceSignIn::begin(
            client_id.clone(),
            parse(DEVICE_URL)?,
            parse(TOKEN_URL)?,
            Duration::MAX,
            &auth,
        )
        .await
        .map_err(auth_error)?;
        let step = ConnectStep::DeviceCode {
            verification_url: flow.verification_url().as_str().into(),
            user_code: flow.user_code().into(),
        };
        Ok((
            Self::Device {
                flow: Box::new(flow),
                auth,
            },
            step,
        ))
    }

    pub(super) async fn complete(self) -> Result<(GitHubCredential, bool), PscError> {
        match self {
            Self::Saved(credential) => Ok((credential, false)),
            Self::Device { flow, auth } => {
                Ok((flow.complete(&auth).await.map_err(auth_error)?.into(), true))
            }
        }
    }
}

pub(super) fn adapter<'a>(
    repo: &'a GitHubRepository,
    config: &HostConfig,
) -> Result<impl StorageAdapter + use<'a>, PscError> {
    repo.adapter(AdapterConfig {
        app_id: &config.app_id,
        app_folder: &config.app_folder_name,
        metadata_folder: &config.settings.psc_metadata_dir_name,
        commit_message: "Sync PSC workspace",
    })
    .map_err(repository_error)
}

pub(super) async fn metadata(
    repo: &GitHubRepository,
    config: &HostConfig,
) -> Result<MetadataSnapshot, PscError> {
    adapter(repo, config)?
        .metadata()
        .await
        .map_err(PscError::from)
}

pub(super) async fn bootstrap_if_empty(
    repo: &GitHubRepository,
    config: &HostConfig,
    candidate: &str,
) -> Result<(), PscError> {
    match repo.snapshot().await {
        Ok(_) => return Ok(()),
        Err(RepositoryError::BranchMissing | RepositoryError::GitDatabaseConflict) => {}
        Err(error) => return Err(repository_error(error)),
    }
    let (path, marker) = psc_core::workspace::initial_workspace_marker(
        &config.settings,
        candidate,
        &config.app_id,
        time::OffsetDateTime::now_utc(),
    )
    .map_err(|error| PscError::from(&error))?;
    match repo
        .bootstrap(&path, &marker, "Initialize PSC workspace")
        .await
    {
        // Re-read the winner's valid marker if another device initialized this repository.
        Ok(_) | Err(RepositoryError::StaleObservation | RepositoryError::Http(409 | 422)) => Ok(()),
        Err(error) => Err(repository_error(error)),
    }
}

fn http(settings: &Settings) -> Result<HttpClient, PscError> {
    HttpClient::new(HttpSettings {
        timeout: Duration::from_millis(settings.request_timeout_ms),
        max_retries: settings.max_retries,
        initial_backoff: Duration::from_millis(settings.initial_backoff_ms),
        max_backoff: Duration::from_millis(settings.max_backoff_ms),
    })
    .map_err(http_error)
}

fn http_error(error: HttpError) -> PscError {
    match error {
        HttpError::Offline | HttpError::Connection => PscError::Offline,
        _ => PscError::ProviderError { http_status: None },
    }
}

fn auth_error(error: AuthError) -> PscError {
    match error {
        AuthError::Denied => PscError::PermissionDenied,
        AuthError::Expired => PscError::AuthExpired,
        AuthError::InvalidConfiguration => PscError::invalid("provider_client_ids"),
        AuthError::Transport(error) => http_error(error),
        _ => PscError::ProviderError { http_status: None },
    }
}

fn repository_error(error: RepositoryError) -> PscError {
    match error {
        RepositoryError::Configuration => PscError::invalid("github_repository"),
        RepositoryError::RepositoryNotWritablePrivate => PscError::PermissionDenied,
        RepositoryError::Http(401) => PscError::AuthExpired,
        RepositoryError::Http(status) => PscError::ProviderError {
            http_status: Some(status),
        },
        RepositoryError::Transport(error) => http_error(error),
        RepositoryError::RateLimited {
            retry_after_seconds,
        } => PscError::RateLimited {
            retry_after_seconds,
        },
        _ => PscError::ProviderError { http_status: None },
    }
}
