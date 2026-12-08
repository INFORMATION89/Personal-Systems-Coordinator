//! Keeping the saved GitHub credential usable while connecting and while syncing.
//!
//! GitHub user tokens expire after a few hours and each refresh token works once. A renewed
//! pair is therefore saved before it is used, and a refused refresh re-reads the store in case
//! another process or instance renewed first.

use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, SystemTime};

use psc_core::sync::SyncError;
use psc_transport::auth::{AuthError, Credentials};

use super::github::{auth_error, credential_key};
use super::{CredentialLookup, CycleError, GitHubCredential, PlatformServices, PscError};

/// A pending token exchange.
pub(super) type RefreshFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Credentials, AuthError>> + Send + 'a>>;

/// Exchanges a refresh token for a new pair.
pub(super) type Refresher<'a> = Box<dyn Fn(Credentials) -> RefreshFuture<'a> + Send + Sync + 'a>;

/// One sync on the GitHub route, as renewal sees it.
pub(super) trait GitHubCycle: Send {
    /// The access token the cycle's repository client holds.
    fn access_token(&self) -> String;
    /// Rebuild the repository client around a newer credential.
    fn adopt(&mut self, credential: &GitHubCredential) -> Result<(), PscError>;
    /// Run the cycle once.
    fn attempt(&mut self) -> impl Future<Output = Result<(), CycleError>> + Send;
}

/// The saved credential of this app's connection on this device.
pub(super) struct Renewal<'a> {
    services: &'a dyn PlatformServices,
    key: String,
    refresher: Refresher<'a>,
}

impl<'a> Renewal<'a> {
    pub(super) fn new(
        services: &'a dyn PlatformServices,
        app: &str,
        device: &str,
        refresher: Refresher<'a>,
    ) -> Self {
        Self {
            services,
            key: credential_key(app, device),
            refresher,
        }
    }

    /// The saved credential, renewed if it expired. `None` asks for a new sign-in.
    pub(super) async fn sign_in(&self) -> Result<Option<GitHubCredential>, PscError> {
        match self.lookup() {
            CredentialLookup::Available { credential } if credential.usable(SystemTime::now()) => {
                Ok(Some(credential))
            }
            CredentialLookup::Available { credential } => self.renew(&credential).await,
            CredentialLookup::Unavailable => Err(PscError::CredentialStorage),
            CredentialLookup::Missing => Ok(None),
        }
    }

    /// The credential to retry with after GitHub rejected `rejected`.
    pub(super) async fn after_rejection(
        &self,
        rejected: &str,
    ) -> Result<Option<GitHubCredential>, PscError> {
        match self.lookup() {
            CredentialLookup::Available { credential } if newer(&credential, rejected) => {
                Ok(Some(credential))
            }
            CredentialLookup::Available { credential } => self.renew(&credential).await,
            CredentialLookup::Unavailable => Err(PscError::CredentialStorage),
            CredentialLookup::Missing => Ok(None),
        }
    }

    /// Run a cycle, renewing before it when the token expires within `margin`, and retrying
    /// once if GitHub rejects the token anyway.
    pub(super) async fn run(
        &self,
        margin: Duration,
        cycle: &mut impl GitHubCycle,
    ) -> Result<(), CycleError> {
        if let Some(credential) = self.before_cycle(&cycle.access_token(), margin).await? {
            cycle.adopt(&credential)?;
        }
        let result = cycle.attempt().await;
        if result.as_ref().is_err_and(rejected_authorization)
            && let Some(credential) = self.after_rejection(&cycle.access_token()).await?
        {
            cycle.adopt(&credential)?;
            return cycle.attempt().await;
        }
        result
    }

    /// The credential to switch to before a cycle, if the one in use is stale or expiring.
    async fn before_cycle(
        &self,
        in_use: &str,
        margin: Duration,
    ) -> Result<Option<GitHubCredential>, PscError> {
        // An absent or locked store leaves the connected client to answer for itself.
        let CredentialLookup::Available { credential } = self.lookup() else {
            return Ok(None);
        };
        let now = SystemTime::now();
        let changed = credential.access_token != in_use;
        if now
            .checked_add(margin)
            .is_some_and(|soon| credential.usable(soon))
        {
            return Ok(changed.then_some(credential));
        }
        match self.renew(&credential).await {
            Ok(Some(renewed)) => Ok(Some(renewed)),
            // A store that cannot be read or written needs the host's attention.
            Err(PscError::CredentialStorage) => Err(PscError::CredentialStorage),
            // Renewing early is optional; GitHub rejecting the token is handled by the retry.
            Ok(None) | Err(_) if credential.usable(now) => Ok(changed.then_some(credential)),
            Ok(None) => Err(PscError::AuthExpired),
            Err(error) => Err(error),
        }
    }

    /// Exchange the refresh token and save the new pair. `None` means the user must sign in.
    async fn renew(&self, spent: &GitHubCredential) -> Result<Option<GitHubCredential>, PscError> {
        if let Some(renewed) = refresh_saved(spent, &self.refresher).await? {
            if !self
                .services
                .save_github_credential(self.key.clone(), renewed.clone())
            {
                return Err(PscError::CredentialStorage);
            }
            return Ok(Some(renewed));
        }
        match self.lookup() {
            CredentialLookup::Available { credential }
                if newer(&credential, &spent.access_token) =>
            {
                Ok(Some(credential))
            }
            CredentialLookup::Unavailable => Err(PscError::CredentialStorage),
            CredentialLookup::Available { .. } | CredentialLookup::Missing => Ok(None),
        }
    }

    fn lookup(&self) -> CredentialLookup {
        self.services.load_github_credential(self.key.clone())
    }
}

/// A usable credential other than the one that already failed.
fn newer(credential: &GitHubCredential, failed: &str) -> bool {
    credential.access_token != failed && credential.usable(SystemTime::now())
}

fn rejected_authorization(error: &CycleError) -> bool {
    match error {
        CycleError::Engine(error) => matches!(PscError::from(error), PscError::AuthExpired),
        CycleError::Public(error) => matches!(error, PscError::AuthExpired),
    }
}

/// Exchange a credential's refresh token. `None` means it cannot be renewed (no refresh token,
/// or GitHub no longer accepts it).
async fn refresh_saved(
    credential: &GitHubCredential,
    refresher: &Refresher<'_>,
) -> Result<Option<GitHubCredential>, PscError> {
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

impl From<SyncError> for CycleError {
    fn from(value: SyncError) -> Self {
        Self::Engine(value)
    }
}

#[cfg(test)]
mod tests;
