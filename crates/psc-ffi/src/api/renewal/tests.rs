use std::sync::{Arc, Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use psc_adapter::AdapterError;
use psc_transport::HttpError;

use super::*;

const MARGIN: Duration = Duration::from_secs(300);
const HOUR: u64 = 3_600;

/// An in-memory credential store shared with the fake token service.
#[derive(Clone, Default)]
struct Store(Arc<Mutex<Option<GitHubCredential>>>);

impl Store {
    fn holding(access: &str, refresh: Option<&str>, expires_at: u64) -> Self {
        let store = Self::default();
        store.put(credential(access, refresh, expires_at));
        store
    }

    fn put(&self, value: GitHubCredential) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
    }

    fn access_token(&self) -> Option<String> {
        let saved = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        saved.as_ref().map(|value| value.access_token.clone())
    }
}

impl PlatformServices for Store {
    fn load_github_credential(&self, _: String) -> CredentialLookup {
        let saved = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        saved
            .clone()
            .map_or(CredentialLookup::Missing, |credential| {
                CredentialLookup::Available { credential }
            })
    }

    fn save_github_credential(&self, _: String, credential: GitHubCredential) -> bool {
        self.put(credential);
        true
    }

    fn delete_github_credential(&self, _: String) -> bool {
        false
    }

    fn is_offline(&self) -> bool {
        false
    }
}

/// A connected client. GitHub answers 401 to every token except `accepted`.
struct Client<'a> {
    token: String,
    accepted: &'a str,
    attempts: u32,
    /// What the store held when the cycle last switched credentials.
    saved_when_adopted: Option<String>,
    store: &'a Store,
}

impl<'a> Client<'a> {
    fn new(token: &str, accepted: &'a str, store: &'a Store) -> Self {
        Self {
            token: token.into(),
            accepted,
            attempts: 0,
            saved_when_adopted: None,
            store,
        }
    }
}

impl GitHubCycle for Client<'_> {
    fn access_token(&self) -> String {
        self.token.clone()
    }

    fn adopt(&mut self, credential: &GitHubCredential) -> Result<(), PscError> {
        self.saved_when_adopted = self.store.access_token();
        self.token.clone_from(&credential.access_token);
        Ok(())
    }

    fn attempt(&mut self) -> impl Future<Output = Result<(), CycleError>> + Send {
        self.attempts += 1;
        let accepted = self.token == self.accepted;
        async move {
            accepted
                .then_some(())
                .ok_or_else(|| SyncError::Adapter(AdapterError::AuthExpired).into())
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn credential(access: &str, refresh: Option<&str>, expires_at: u64) -> GitHubCredential {
    GitHubCredential {
        access_token: access.into(),
        refresh_token: refresh.map(str::to_owned),
        expires_at: Some(expires_at),
    }
}

fn fresh_pair() -> Credentials {
    Credentials::from_stored(
        "new-access".into(),
        Some("new-refresh".into()),
        Some(now() + 8 * HOUR),
    )
}

fn renewal(store: &Store, outcome: fn() -> Result<Credentials, AuthError>) -> Renewal<'_> {
    Renewal::new(
        store,
        "app",
        "device",
        Box::new(move |_| Box::pin(async move { outcome() })),
    )
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "stands in for the token endpoint, which can fail"
)]
fn grants() -> Result<Credentials, AuthError> {
    Ok(fresh_pair())
}

fn refuses() -> Result<Credentials, AuthError> {
    Err(AuthError::Expired)
}

fn offline() -> Result<Credentials, AuthError> {
    Err(AuthError::Transport(HttpError::Offline))
}

fn unused() -> Result<Credentials, AuthError> {
    Err(AuthError::Provider)
}

fn failure(result: Result<(), CycleError>) -> Option<PscError> {
    match result {
        Ok(()) => None,
        Err(CycleError::Engine(error)) => Some(PscError::from(&error)),
        Err(CycleError::Public(error)) => Some(error),
    }
}

#[tokio::test]
async fn an_expired_or_expiring_token_is_renewed_and_saved_before_the_sync() {
    for expires_at in [now() - 1, now() + 60] {
        let store = Store::holding("old-access", Some("old-refresh"), expires_at);
        let mut client = Client::new("old-access", "new-access", &store);
        let result = renewal(&store, grants).run(MARGIN, &mut client).await;
        assert_eq!(failure(result), None);
        assert_eq!(client.attempts, 1);
        assert_eq!(client.saved_when_adopted.as_deref(), Some("new-access"));
    }
}

#[tokio::test]
async fn a_valid_token_is_left_alone() {
    let store = Store::holding("old-access", Some("old-refresh"), now() + HOUR);
    let mut client = Client::new("old-access", "old-access", &store);
    let result = renewal(&store, unused).run(MARGIN, &mut client).await;
    assert_eq!(failure(result), None);
    assert_eq!(client.saved_when_adopted, None);
}

#[tokio::test]
async fn a_rejected_token_is_renewed_and_the_sync_retried_once() {
    let store = Store::holding("old-access", Some("old-refresh"), now() + HOUR);
    let mut client = Client::new("old-access", "new-access", &store);
    let result = renewal(&store, grants).run(MARGIN, &mut client).await;
    assert_eq!(failure(result), None);
    assert_eq!(client.attempts, 2);

    let store = Store::holding("old-access", Some("old-refresh"), now() + HOUR);
    let mut client = Client::new("old-access", "never-accepted", &store);
    let result = renewal(&store, grants).run(MARGIN, &mut client).await;
    assert_eq!(failure(result), Some(PscError::AuthExpired));
    assert_eq!(client.attempts, 2);
}

#[tokio::test]
async fn without_a_refresh_token_the_sync_reports_expired_authorization() {
    let expired = Store::holding("old-access", None, now() - 1);
    let mut client = Client::new("old-access", "new-access", &expired);
    let result = renewal(&expired, unused).run(MARGIN, &mut client).await;
    assert_eq!(failure(result), Some(PscError::AuthExpired));
    assert_eq!(client.attempts, 0);

    let rejected = Store::holding("old-access", None, now() + HOUR);
    let mut client = Client::new("old-access", "new-access", &rejected);
    let result = renewal(&rejected, unused).run(MARGIN, &mut client).await;
    assert_eq!(failure(result), Some(PscError::AuthExpired));
    assert_eq!(client.attempts, 1);
}

#[tokio::test]
async fn an_offline_renewal_reports_offline_and_keeps_the_saved_credential() {
    let store = Store::holding("old-access", Some("old-refresh"), now() - 1);
    let mut client = Client::new("old-access", "new-access", &store);
    let result = renewal(&store, offline).run(MARGIN, &mut client).await;
    assert_eq!(failure(result), Some(PscError::Offline));
    assert_eq!(client.attempts, 0);
    assert_eq!(store.access_token().as_deref(), Some("old-access"));
}

#[tokio::test]
async fn a_failed_early_renewal_syncs_with_the_still_valid_token() {
    let store = Store::holding("old-access", Some("old-refresh"), now() + 60);
    let mut client = Client::new("old-access", "old-access", &store);
    let result = renewal(&store, offline).run(MARGIN, &mut client).await;
    assert_eq!(failure(result), None);
    assert_eq!(client.attempts, 1);
    assert_eq!(client.token, "old-access");
    assert_eq!(store.access_token().as_deref(), Some("old-access"));
}

#[tokio::test]
async fn losing_a_renewal_race_uses_the_pair_the_other_instance_saved() -> Result<(), PscError> {
    let store = Store::holding("old-access", Some("old-refresh"), now() - 1);
    let other_instance = store.clone();
    // The other instance spends the single-use refresh token first and saves its pair.
    let renewal = Renewal::new(
        &store,
        "app",
        "device",
        Box::new(move |_| {
            other_instance.put(credential("winner-access", Some("next"), now() + HOUR));
            Box::pin(async { refuses() })
        }),
    );
    let signed_in = renewal.sign_in().await?;
    assert_eq!(
        signed_in.map(|value| value.access_token),
        Some("winner-access".into())
    );
    Ok(())
}

#[tokio::test]
async fn a_refused_or_missing_credential_asks_for_a_new_sign_in() -> Result<(), PscError> {
    for store in [
        Store::holding("old-access", Some("old-refresh"), now() - 1),
        Store::holding("old-access", None, now() - 1),
        Store::default(),
    ] {
        assert!(renewal(&store, refuses).sign_in().await?.is_none());
    }
    Ok(())
}
