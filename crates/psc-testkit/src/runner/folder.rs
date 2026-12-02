//! Run the shared fixture assertions against a fresh folder for each scenario.

use std::fs;
use std::path::Path;

use psc_adapter::{Capabilities, Listing, MetadataSnapshot, WriteGuard};
use psc_folder::{FolderAdapter, FolderConfig, FolderPlatform};
use tempfile::TempDir;

use super::{
    APP_ID, APP_NAME, Action, AdapterError, BTreeMap, DeletionRecord, FaultKind, MemoryAdapter,
    ReplayStorage, Scenario, Settings, StorageAdapter, StoredFile, adapter_io, complete,
    fixture_settings, invalid, io, json, replay, seed_metadata, seed_tombstones,
};
use crate::load_scenarios;

// This fixture owns a private directory and drives every writer serially.
struct FixtureWriters;

impl FolderPlatform for FixtureWriters {
    fn coordinates_all_writers(&self) -> bool {
        true
    }

    fn coordinated<T>(
        &self,
        operation: impl FnOnce() -> Result<T, AdapterError>,
    ) -> Result<T, AdapterError> {
        operation()
    }
}

struct FolderReplay<'a> {
    adapter: FolderAdapter<FixtureWriters>,
    root: TempDir,
    settings: &'a Settings,
    faults: MemoryAdapter,
    revisions: BTreeMap<(String, String), String>,
}

impl<'a> FolderReplay<'a> {
    fn open(
        root: &Path,
        settings: &Settings,
    ) -> Result<FolderAdapter<FixtureWriters>, AdapterError> {
        FolderAdapter::open(
            root,
            FolderConfig {
                app_id: APP_ID,
                app_folder: APP_NAME,
                metadata_folder: &settings.psc_metadata_dir_name,
                // In the oversized fixtures the engine limit is smaller than its own
                // workspace JSON. The folder adapter's bound is tested separately.
                max_file_size_bytes: Settings::default()
                    .max_file_size_bytes
                    .max(settings.max_file_size_bytes),
            },
            FixtureWriters,
        )
    }

    fn new(scenario: &Scenario, settings: &'a Settings, faults: MemoryAdapter) -> io::Result<Self> {
        let root = tempfile::tempdir()?;
        let mut adapter = Self::open(root.path(), settings).map_err(adapter_io)?;
        let mut revisions = BTreeMap::new();
        for (path, file) in faults.files() {
            let revision = complete(adapter.put(path, file.bytes.clone(), WriteGuard::Missing))?
                .map_err(adapter_io)?;
            revisions.insert((path.clone(), file.revision.clone()), revision);
        }
        for (path, bytes) in seed_metadata(scenario)? {
            let snapshot = complete(adapter.metadata())?.map_err(adapter_io)?;
            complete(adapter.write_metadata(&path, bytes, &snapshot.revision))?
                .map_err(adapter_io)?;
        }
        let records = seed_tombstones(scenario)?;
        if !records.is_empty() {
            let directory = root
                .path()
                .join(&settings.psc_metadata_dir_name)
                .join("tombstones")
                .join(APP_ID);
            fs::create_dir_all(&directory)?;
            let mut logs = BTreeMap::<String, String>::new();
            for record in records {
                if record.device_id.is_empty()
                    || !record
                        .device_id
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
                {
                    return Err(invalid("invalid tombstone device identifier"));
                }
                let log = logs.entry(record.device_id).or_default();
                log.push_str(&serde_json::to_string(&json!({
                    "path": record.path,
                    "content_hash": record.content_hash,
                    "deleted_at": record.deleted_at,
                }))?);
                log.push('\n');
            }
            for (device, log) in logs {
                fs::write(directory.join(format!("{device}.jsonl")), log)?;
            }
        }
        Ok(Self {
            adapter,
            root,
            settings,
            faults,
            revisions,
        })
    }

    async fn external_write(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), AdapterError> {
        let observed = self.adapter.get(path).await?;
        let guard = observed.as_ref().map_or(WriteGuard::Missing, |file| {
            WriteGuard::Match(&file.revision)
        });
        self.adapter.put(path, bytes, guard).await.map(|_| ())
    }

    async fn check_fault(&mut self, action: Action, path: &str) -> Result<(), AdapterError> {
        match self.faults.before_action(action, Some(path)) {
            Some(FaultKind::PreconditionFailed {
                concurrent_content: Some(bytes),
            }) if matches!(action, Action::Put | Action::StageDelete) => {
                self.external_write(path, bytes).await?;
                Ok(())
            }
            Some(fault) => Err(adapter_error(fault)),
            None => Ok(()),
        }
    }
}

fn adapter_error(fault: FaultKind) -> AdapterError {
    match fault {
        FaultKind::Offline => AdapterError::Offline,
        FaultKind::AuthExpired => AdapterError::AuthExpired,
        FaultKind::RateLimited {
            retry_after_seconds,
        } => AdapterError::RateLimited {
            retry_after_seconds,
        },
        FaultKind::QuotaExceeded => AdapterError::QuotaExceeded,
        FaultKind::PermissionDenied => AdapterError::PermissionDenied,
        FaultKind::Provider5xx { http_status } => AdapterError::ProviderError { http_status },
        FaultKind::PreconditionFailed { .. } => AdapterError::PreconditionFailed,
        FaultKind::LostCursor => AdapterError::LostCursor,
        FaultKind::CrashProcess => AdapterError::Interrupted,
        FaultKind::CancelToken => AdapterError::Cancelled,
        FaultKind::PartialListing { .. } | FaultKind::DuplicateListing => AdapterError::Storage,
    }
}

impl StorageAdapter for FolderReplay<'_> {
    fn route_id(&self) -> Option<&str> {
        self.adapter.route_id()
    }

    fn capabilities(&self) -> Capabilities {
        self.adapter.capabilities()
    }

    async fn list(&mut self) -> Result<Listing, AdapterError> {
        let fault = self.faults.before_action(Action::List, None);
        let mut listing = self.adapter.list().await?;
        match fault {
            Some(FaultKind::PartialListing { omitted_paths }) => {
                listing.complete = false;
                listing
                    .files
                    .retain(|file| !omitted_paths.contains(&file.path));
            }
            Some(FaultKind::DuplicateListing) => listing.files.extend_from_within(..),
            Some(fault) => return Err(adapter_error(fault)),
            None => {}
        }
        Ok(listing)
    }

    async fn get(&mut self, path: &str) -> Result<Option<StoredFile>, AdapterError> {
        self.check_fault(Action::Get, path).await?;
        self.adapter.get(path).await
    }

    async fn put(
        &mut self,
        path: &str,
        bytes: Vec<u8>,
        guard: WriteGuard<'_>,
    ) -> Result<String, AdapterError> {
        self.check_fault(Action::Put, path).await?;
        self.adapter.put(path, bytes, guard).await
    }

    async fn delete(&mut self, path: &str, expected: &str) -> Result<(), AdapterError> {
        self.check_fault(Action::Delete, path).await?;
        self.adapter.delete(path, expected).await
    }

    async fn metadata(&mut self) -> Result<MetadataSnapshot, AdapterError> {
        self.adapter.metadata().await
    }

    async fn write_metadata(
        &mut self,
        path: &str,
        bytes: Vec<u8>,
        expected: &str,
    ) -> Result<(), AdapterError> {
        self.adapter.write_metadata(path, bytes, expected).await
    }

    async fn tombstones(&mut self) -> Result<Vec<DeletionRecord>, AdapterError> {
        self.adapter.tombstones().await
    }

    async fn delete_with_tombstone(
        &mut self,
        expected: &str,
        record: DeletionRecord,
    ) -> Result<(), AdapterError> {
        self.adapter.delete_with_tombstone(expected, record).await
    }

    async fn move_with_tombstone(
        &mut self,
        to: &str,
        expected: &str,
        record: DeletionRecord,
    ) -> Result<String, AdapterError> {
        self.adapter.move_with_tombstone(to, expected, record).await
    }

    async fn stage_removal(
        &mut self,
        path: &str,
        expected: &str,
        key: &str,
    ) -> Result<(), AdapterError> {
        self.check_fault(Action::StageDelete, path).await?;
        self.adapter.stage_removal(path, expected, key).await
    }

    async fn staged_removal(&mut self, key: &str) -> Result<Option<StoredFile>, AdapterError> {
        self.adapter.staged_removal(key).await
    }

    async fn publish_staged_removal(
        &mut self,
        key: &str,
        record: DeletionRecord,
    ) -> Result<(), AdapterError> {
        self.check_fault(Action::PublishTombstone, &record.path)
            .await?;
        self.adapter.publish_staged_removal(key, record).await
    }

    async fn forget_tombstone(&mut self, record: &DeletionRecord) -> Result<(), AdapterError> {
        self.adapter.forget_tombstone(record).await
    }

    async fn move_file(
        &mut self,
        from: &str,
        to: &str,
        expected: &str,
    ) -> Result<(), AdapterError> {
        self.check_fault(Action::Move, from).await?;
        self.adapter.move_file(from, to, expected).await
    }
}

impl ReplayStorage for FolderReplay<'_> {
    fn inspect_files(&mut self) -> io::Result<BTreeMap<String, StoredFile>> {
        complete(async {
            let mut files = BTreeMap::new();
            for item in self.adapter.list().await?.files {
                let file = self
                    .adapter
                    .get(&item.path)
                    .await?
                    .ok_or(AdapterError::Storage)?;
                files.insert(item.path, file);
            }
            Ok(files)
        })?
        .map_err(adapter_io)
    }

    fn write_external(&mut self, path: &str, bytes: Vec<u8>) -> io::Result<()> {
        complete(self.external_write(path, bytes))?.map_err(adapter_io)
    }

    fn attempts(&self, action: Action) -> u64 {
        self.faults.attempts(action)
            + if action == Action::Delete {
                self.faults.attempts(Action::StageDelete)
            } else {
                0
            }
    }

    fn checkpoint_fault(&mut self) -> Option<FaultKind> {
        self.faults.before_action(Action::Checkpoint, None)
    }

    fn fixture_revision(&self, path: &str, revision: &str) -> String {
        self.revisions
            .get(&(path.into(), revision.into()))
            .cloned()
            .unwrap_or_else(|| revision.into())
    }

    fn has_cursor(&self) -> bool {
        false
    }

    fn reopen(&mut self) -> io::Result<()> {
        self.adapter = Self::open(self.root.path(), self.settings).map_err(adapter_io)?;
        Ok(())
    }
}

fn folder_rename_expectations(scenario: &mut Scenario) -> io::Result<()> {
    // A folder publishes the new name and journals the old one through the
    // regular deletion guard. The atomic move fixtures also verify that path.
    match scenario.id.as_str() {
        "rename_uses_move" => {
            let sync = scenario
                .operations
                .last_mut()
                .ok_or_else(|| invalid("missing rename sync"))?;
            sync["expect_error"] = json!("confirmation_required");
            scenario.operations.extend([
                json!({"op": "confirm_pending_deletions", "device": "mac"}),
                json!({"op": "sync", "device": "mac", "expect_error": null}),
            ]);
            scenario.expected["devices"]["mac"]["last_report"] = json!({
                "renamed": 0, "uploaded": 1, "deleted": 1
            });
        }
        "rename_checkpoint_interrupted" => {}
        _ => return Ok(()),
    }
    scenario.expected["adapter_action_counts"] = json!({"move": 0, "put": 1, "delete": 1});
    Ok(())
}

#[test]
fn replays_the_fixture_corpus_on_real_folders() -> io::Result<()> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut failures = Vec::new();
    for mut scenario in load_scenarios(&directory)? {
        folder_rename_expectations(&mut scenario)?;
        let result = (|| {
            let environment = scenario.prepare().map_err(io::Error::other)?;
            let settings = fixture_settings(&scenario)?;
            let remote = FolderReplay::new(&scenario, &settings, environment.remote)?;
            replay(&scenario, remote, environment.clock, &settings)
        })();
        if let Err(error) = result {
            failures.push(format!("{}: {error}", scenario.id));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}
