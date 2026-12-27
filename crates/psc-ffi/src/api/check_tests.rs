//! A change check against a connection that needs no network to set up.

use std::collections::HashMap;

use psc_state::Progress;

use super::*;

const DEVICE: &str = "9d0c1a52-6f0d-4f4e-9b59-2a4a3f5f7c11";
const WORKSPACE: &str = "3f1f6c2e-8a43-4c0b-9d55-6f0b0f7a2b90";

#[derive(Default)]
struct Saved {
    credential: Option<GitHubCredential>,
    saves: usize,
    disconnect_on_load: Option<Weak<Psc>>,
}

#[derive(Clone, Default)]
struct Store(Arc<Mutex<Saved>>);

impl Store {
    fn saved(&self) -> MutexGuard<'_, Saved> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl PlatformServices for Store {
    fn load_github_credential(&self, _: String) -> CredentialLookup {
        let hook = self.saved().disconnect_on_load.take();
        let credential = self.saved().credential.clone();
        if let Some(psc) = hook.and_then(|psc| psc.upgrade()) {
            assert_eq!(psc.disconnect(true), Ok(()));
        }
        credential.map_or(CredentialLookup::Missing, |credential| {
            CredentialLookup::Available { credential }
        })
    }

    fn save_github_credential(&self, _: String, credential: GitHubCredential) -> bool {
        let mut saved = self.saved();
        saved.saves += 1;
        saved.credential = Some(credential);
        true
    }

    fn delete_github_credential(&self, _: String) -> bool {
        self.saved().credential = None;
        true
    }

    fn is_offline(&self) -> bool {
        false
    }
}

fn credential(access: &str) -> GitHubCredential {
    GitHubCredential {
        access_token: access.into(),
        refresh_token: Some("synthetic-refresh".into()),
        expires_at: None,
    }
}

/// A synced GitHub connection holding `in_use`, while the store holds `saved`.
fn connected(
    scratch: &Path,
    in_use: &str,
    saved: &str,
) -> Result<(Arc<Psc>, Store), Box<dyn std::error::Error>> {
    let (local, data) = (scratch.join("local"), scratch.join("data"));
    std::fs::create_dir(&local)?;
    std::fs::create_dir(&data)?;
    let store = Store::default();
    store.saved().credential = Some(credential(saved));
    let config = Config {
        app_id: "sample".into(),
        app_display_name: "Sample".into(),
        app_folder_name: "Sample".into(),
        app_format: 1,
        app_version: "1".into(),
        device_label: "Synthetic device".into(),
        local_folder: local.to_string_lossy().into_owned(),
        data_dir: data.to_string_lossy().into_owned(),
        provider_client_ids: HashMap::new(),
        settings: None,
    };
    let psc = Psc::new(config, Some(Box::new(store.clone())), None)?;
    let state_path = psc.state_path()?;
    let scope = Scope {
        workspace_id: WORKSPACE,
        app_id: "sample",
    };
    let mut state = StateStore::open(&state_path, scope, DEVICE)?;
    let mut session = state.try_sync()?;
    session.bind_route(github::ROUTE)?;
    session.commit_progress(&Progress {
        index: Vec::new(),
        bases: Vec::new(),
        checkpoint: Some("synced".into()),
        last_sync_at: None,
    })?;
    drop(session);
    let settings = &psc.config.settings;
    let target = GitHubTarget::new("test-owner".into(), "sandbox".into(), None, settings)?;
    let link = target.link(&credential(in_use), settings)?;
    psc.lock()?.active = Some(Arc::new(ActiveConnection {
        location: Location::GitHub(Box::new(link)),
        workspace_id: WORKSPACE.into(),
        state_path,
        changes: Mutex::default(),
    }));
    Ok((psc, store))
}

async fn rejected(_: Arc<ActiveConnection>, _: Option<String>) -> Result<TipCheck, PscError> {
    Err(PscError::AuthExpired)
}

#[tokio::test]
async fn a_rejected_token_asks_for_a_sync_and_renews_nothing()
-> Result<(), Box<dyn std::error::Error>> {
    let scratch = tempfile::tempdir()?;
    let (psc, store) = connected(scratch.path(), "stale", "newer")?;
    let before = psc.lock()?.active.clone().ok_or("not connected")?;

    assert_eq!(psc.run_check(rejected).await, Ok(ChangeCheck::Changed));

    let after = psc.lock()?.active.clone().ok_or("not connected")?;
    assert!(Arc::ptr_eq(&before, &after));
    let saved = store.saved();
    assert_eq!(saved.saves, 0);
    assert_eq!(
        saved
            .credential
            .as_ref()
            .map(|value| value.access_token.as_str()),
        Some("newer")
    );
    Ok(())
}

#[tokio::test]
async fn a_check_beside_a_disconnect_leaves_nothing_behind()
-> Result<(), Box<dyn std::error::Error>> {
    // One disconnect lands while the credential store is read, if the check reads it,
    // and the other while GitHub is being asked.
    for during_request in [false, true] {
        let scratch = tempfile::tempdir()?;
        let (psc, store) = connected(scratch.path(), "stale", "newer")?;
        if !during_request {
            store.saved().disconnect_on_load = Some(Arc::downgrade(&psc));
        }
        let other = during_request.then(|| psc.clone());
        let answer = psc
            .run_check(move |_, _| async move {
                other.map_or(Ok(()), |psc| psc.disconnect(true))?;
                Err(PscError::AuthExpired)
            })
            .await;
        if !during_request {
            assert!(store.saved().disconnect_on_load.is_some());
            psc.disconnect(true)?;
        }

        assert_eq!(answer, Ok(ChangeCheck::Changed));
        assert!(psc.lock()?.active.is_none());
        let saved = store.saved();
        assert!(saved.credential.is_none());
        assert_eq!(saved.saves, 0);
    }
    Ok(())
}
