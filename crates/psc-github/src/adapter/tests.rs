//! Checks that need to see the pending batch.

use serde_json::json;

use super::*;
use crate::tests::{ROOT, Recorded, response, selected, start_snapshot};

type Pending = Vec<(String, Option<(StoredFile, bool)>)>;

fn pending<T>(adapter: &Batch<'_, T>) -> Pending {
    adapter
        .changes
        .iter()
        .map(|(path, staged)| {
            let staged = staged
                .as_ref()
                .map(|staged| (staged.file.clone(), staged.reuse));
            (path.clone(), staged)
        })
        .collect()
}

fn removal_of(path: &str) -> DeletionRecord {
    DeletionRecord {
        path: path.into(),
        device_id: "sample-device".into(),
        ..DeletionRecord::default()
    }
}

#[tokio::test]
async fn unsupported_changes_are_refused_without_side_effects()
-> Result<(), Box<dyn std::error::Error>> {
    let tree = json!({"sha":ROOT, "truncated":false, "tree":[]}).to_string();
    let transport = Recorded::new(
        start_snapshot()
            .into_iter()
            .chain([response(&format!("/git/trees/{ROOT}?recursive=1"), &tree)]),
    );
    let repository = selected()?;
    let config = AdapterConfig {
        app_id: "sample",
        app_folder: "Sample",
        metadata_folder: "PSC",
        commit_message: "Sync sample files",
    };
    let mut adapter = Batch::new(&repository, &transport, config)?;
    let failed = |error: AdapterError| std::io::Error::other(format!("{error:?}"));

    // Leave a file and a deletion record waiting in the batch.
    adapter.list().await.map_err(failed)?;
    let put = StorageChange::put("kept.md", b"kept".to_vec(), WriteGuard::Missing);
    let kept = adapter.apply(put).await.and_then(Applied::revision);
    let kept = kept.map_err(failed)?;
    let put = StorageChange::put("gone.md", b"gone".to_vec(), WriteGuard::Missing);
    let gone = adapter.apply(put).await.and_then(Applied::revision);
    let gone = gone.map_err(failed)?;
    let removal = StorageChange::remove_atomic(&gone, removal_of("gone.md"));
    adapter.apply(removal).await.map_err(failed)?;

    let listing = adapter.list().await.map_err(failed)?;
    let tombstones = adapter.tombstones().await.map_err(failed)?;
    let batch = pending(&adapter);
    for change in [
        StorageChange::stage_removal("kept.md", &kept, "key"),
        StorageChange::publish_removal("key", removal_of("kept.md")),
    ] {
        assert_eq!(
            adapter.apply(change).await,
            Err(AdapterError::GuardUnavailable)
        );
    }
    assert_eq!(adapter.list().await.map_err(failed)?, listing);
    assert_eq!(adapter.tombstones().await.map_err(failed)?, tombstones);
    assert_eq!(tombstones.len(), 1);
    assert_eq!(pending(&adapter), batch);
    transport.complete()?;
    Ok(())
}

#[test]
fn a_failed_request_is_a_network_error_not_a_storage_error() {
    for error in [HttpError::Timeout, HttpError::Failed] {
        assert_eq!(
            adapter_error(RepositoryError::Transport(error)),
            AdapterError::ProviderError { http_status: None }
        );
    }
    for error in [HttpError::Offline, HttpError::Connection] {
        assert_eq!(
            adapter_error(RepositoryError::Transport(error)),
            AdapterError::Offline
        );
    }
}
