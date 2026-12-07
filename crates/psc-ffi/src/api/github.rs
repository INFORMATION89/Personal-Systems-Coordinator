use std::future::Future;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use psc_adapter::{MetadataSnapshot, StorageAdapter};
use psc_core::config::{HostConfig, Settings};
use psc_github::{AdapterConfig, GitHubRepository, RepositoryError};
use psc_transport::{
    HttpClient, HttpError, Url,
    auth::{AuthClient, AuthError, Credentials, DeviceSignIn},
};

use super::{ConnectStep, PscError, http_settings, repository_config};

pub(super) const ROUTE: &str = "github";
const DEVICE_URL: &str = "https://github.com/login/device/code";
const TOKEN_URL: &str = "https://github.com/login/oauth/access_token";

/// GitHub credentials the host must keep in platform-protected storage.
#[derive(Clone, uniffi::Record)]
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

#[derive(Clone)]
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
            repository_config(
                self.owner,
                self.repository,
                self.branch,
                concat!("psc/", env!("CARGO_PKG_VERSION")).into(),
                settings,
            ),
            &credential.access_token,
            http(settings)?,
        )
        .map_err(repository_error)
    }
}

pub(super) enum GitHubSignIn {
    Saved(GitHubCredential),
    /// A saved credential that expired and was renewed; the host store still holds the old pair.
    Refreshed(GitHubCredential),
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
        match resolve_saved(lookup, SystemTime::now(), |current| {
            refresh(current, config)
        })
        .await?
        {
            Saved::Usable(credential) => return Ok((Self::Saved(credential), ConnectStep::Ready)),
            Saved::Refreshed(credential) => {
                return Ok((Self::Refreshed(credential), ConnectStep::Ready));
            }
            Saved::SignInNeeded => {}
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

    /// The renewed pair that must be written to the host store before it is used.
    pub(super) fn refreshed(&self) -> Option<&GitHubCredential> {
        match self {
            Self::Refreshed(credential) => Some(credential),
            Self::Saved(_) | Self::Device { .. } => None,
        }
    }

    pub(super) async fn complete(self) -> Result<(GitHubCredential, bool), PscError> {
        match self {
            // Both are in the host store by now; the refreshed pair is saved on arrival.
            Self::Saved(credential) | Self::Refreshed(credential) => Ok((credential, false)),
            Self::Device { flow, auth } => {
                Ok((flow.complete(&auth).await.map_err(auth_error)?.into(), true))
            }
        }
    }
}

/// What a saved credential allows without a new device sign-in.
pub(super) enum Saved {
    Usable(GitHubCredential),
    Refreshed(GitHubCredential),
    SignInNeeded,
}

/// Use a saved credential, renewing it with its refresh token when the access token expired.
pub(super) async fn resolve_saved<R, F>(
    lookup: CredentialLookup,
    now: SystemTime,
    refresher: R,
) -> Result<Saved, PscError>
where
    R: FnOnce(Credentials) -> F,
    F: Future<Output = Result<Credentials, AuthError>>,
{
    match lookup {
        CredentialLookup::Available { credential } if credential.usable(now) => {
            Ok(Saved::Usable(credential))
        }
        CredentialLookup::Available { credential } => Ok(refresh_saved(&credential, refresher)
            .await?
            .map_or(Saved::SignInNeeded, Saved::Refreshed)),
        CredentialLookup::Unavailable => Err(PscError::CredentialStorage),
        CredentialLookup::Missing => Ok(Saved::SignInNeeded),
    }
}

/// Exchange a credential's refresh token. `None` means it cannot be renewed (no refresh token,
/// or GitHub no longer accepts it) and the user must sign in again.
pub(super) async fn refresh_saved<R, F>(
    credential: &GitHubCredential,
    refresher: R,
) -> Result<Option<GitHubCredential>, PscError>
where
    R: FnOnce(Credentials) -> F,
    F: Future<Output = Result<Credentials, AuthError>>,
{
    let Some(refresh_token) = &credential.refresh_token else {
        return Ok(None);
    };
    let current = Credentials::from_stored(
        credential.access_token.clone(),
        Some(refresh_token.clone()),
        credential.expires_at,
    );
    match refresher(current).await {
        Ok(renewed) => Ok(Some(renewed.into())),
        Err(AuthError::Expired) => Ok(None),
        Err(error) => Err(auth_error(error)),
    }
}

/// Renew a credential against GitHub's token endpoint.
pub(super) async fn refresh(
    current: Credentials,
    config: &HostConfig,
) -> Result<Credentials, AuthError> {
    let client_id = config
        .provider_client_ids
        .get(ROUTE)
        .ok_or(AuthError::InvalidConfiguration)?;
    let endpoint = Url::parse(TOKEN_URL).map_err(|_| AuthError::InvalidConfiguration)?;
    let auth = AuthClient::new(
        HttpClient::new(http_settings(&config.settings)).map_err(AuthError::Transport)?,
        config.settings.max_file_size_bytes,
    );
    DeviceSignIn::refresh(client_id.clone(), endpoint, &current, &auth).await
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
    HttpClient::new(http_settings(settings)).map_err(http_error)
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

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_000;

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    fn saved(refresh: Option<&str>, expires_at: u64) -> CredentialLookup {
        CredentialLookup::Available {
            credential: GitHubCredential {
                access_token: "old-access".into(),
                refresh_token: refresh.map(str::to_owned),
                expires_at: Some(expires_at),
            },
        }
    }

    async fn renewed(current: Credentials) -> Result<Credentials, AuthError> {
        assert_eq!(current.refresh_token(), Some("old-refresh"));
        Ok(Credentials::from_stored(
            "new-access".into(),
            Some("new-refresh".into()),
            Some(NOW + 28_800),
        ))
    }

    async fn never(_: Credentials) -> Result<Credentials, AuthError> {
        Err(AuthError::Provider)
    }

    #[tokio::test]
    async fn an_unexpired_credential_is_used_without_contacting_github() -> Result<(), PscError> {
        let outcome = resolve_saved(saved(Some("old-refresh"), NOW + 60), at(NOW), never).await?;
        assert!(
            matches!(outcome, Saved::Usable(credential) if credential.access_token == "old-access")
        );
        Ok(())
    }

    #[tokio::test]
    async fn an_expired_access_token_is_renewed_with_its_refresh_token() -> Result<(), PscError> {
        let outcome = resolve_saved(saved(Some("old-refresh"), NOW - 1), at(NOW), renewed).await?;
        let Saved::Refreshed(credential) = outcome else {
            return Err(PscError::StorageError);
        };
        assert_eq!(credential.access_token, "new-access");
        assert_eq!(credential.refresh_token.as_deref(), Some("new-refresh"));
        assert_eq!(credential.expires_at, Some(NOW + 28_800));
        Ok(())
    }

    #[tokio::test]
    async fn a_credential_that_cannot_be_renewed_asks_for_a_new_sign_in() -> Result<(), PscError> {
        let refused = |_| async { Err(AuthError::Expired) };
        for lookup in [
            saved(None, NOW - 1),
            saved(Some("old-refresh"), NOW - 1),
            CredentialLookup::Missing,
        ] {
            let outcome = resolve_saved(lookup, at(NOW), refused).await?;
            assert!(matches!(outcome, Saved::SignInNeeded));
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_failed_renewal_keeps_the_saved_credential_and_reports_why() {
        let offline = |_| async { Err(AuthError::Transport(HttpError::Offline)) };
        let result = resolve_saved(saved(Some("old-refresh"), NOW - 1), at(NOW), offline).await;
        assert!(matches!(result, Err(PscError::Offline)));
        let unreadable = resolve_saved(CredentialLookup::Unavailable, at(NOW), never).await;
        assert!(matches!(unreadable, Err(PscError::CredentialStorage)));
    }

    #[tokio::test]
    async fn a_rejected_credential_is_renewed_once_if_it_has_a_refresh_token()
    -> Result<(), PscError> {
        let credential = GitHubCredential {
            access_token: "old-access".into(),
            refresh_token: Some("old-refresh".into()),
            expires_at: None,
        };
        let renewed = refresh_saved(&credential, renewed).await?;
        assert_eq!(
            renewed.map(|value| value.access_token),
            Some("new-access".into())
        );
        let without = GitHubCredential {
            refresh_token: None,
            ..credential
        };
        assert!(refresh_saved(&without, never).await?.is_none());
        Ok(())
    }
}
