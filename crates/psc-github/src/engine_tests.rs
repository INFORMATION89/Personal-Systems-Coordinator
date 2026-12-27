//! Exercise the real GitHub adapter through the sync engine with synthetic REST responses.

use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Mutex;
use std::{fs, io};

use psc_adapter::{AdapterError, Change, RemovalChange, StorageAdapter, WriteGuard};
use psc_core::config::Settings;
use psc_core::scanner::{ScanResult, scan_local};
use psc_core::sync::{
    CancellationToken, ConflictContext, LocalFiles, SyncError, SyncOptions, SyncStatus,
};
use psc_core::workspace::AppProfile;
use psc_state::{BaseEntry, IndexEntry, PathChange, Progress, Scope, StateStore};
use serde_json::{Value, json};
use time::OffsetDateTime;

use super::adapter::{Batch, blob_id};
use super::tests::selected_with;
use super::*;

const ROOT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const INITIAL: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const RESULT: &str = "cccccccccccccccccccccccccccccccccccccccc";
const WINNER: &str = "dddddddddddddddddddddddddddddddddddddddd";
const NEW_TREE: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
const METADATA: &str = "PSC/workspace.json";
const PROVIDER_NOTE: &str = "Sample/note.md";
const NOTE: &str = "note.md";
const WORKSPACE: &str = "fe87ff00-db14-4aa8-b732-7d1a930736fe";
const DEVICE: &str = "f271a7fd-27cb-412d-9bc9-f475e4da9cba";
const MARKER: &[u8] = br#"{"format":1,"min_reader_format":1,"workspace_id":"fe87ff00-db14-4aa8-b732-7d1a930736fe","created_at":"2026-01-01T12:00:00Z","created_by_app":"sample"}"#;

struct Replies {
    tip: String,
    root: String,
    reject: bool,
    files: BTreeMap<String, Vec<u8>>,
    blobs: BTreeMap<String, Vec<u8>>,
    tree: Vec<Value>,
    commits: u32,
    outside_commits: u32,
    uploaded_blobs: u32,
    inline_blobs: u32,
    built: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    ref_updates: u32,
    cancel_on_publish: Option<CancellationToken>,
    content_gets: u32,
    content_deletes: u32,
    fault: Option<fixture_replay::WireFault>,
    /// Another device's commit, landing right after the next tree listing.
    commit_after_listing: Option<(String, Vec<u8>)>,
    tip_requests: u32,
    unmodified_tips: u32,
}

impl Replies {
    fn new(reject: bool, has_note: bool) -> Self {
        let mut files = BTreeMap::from([(METADATA.into(), MARKER.to_vec())]);
        if has_note {
            files.insert(PROVIDER_NOTE.into(), b"original note".to_vec());
        }
        Self::with_files(reject, files)
    }

    fn with_files(reject: bool, files: BTreeMap<String, Vec<u8>>) -> Self {
        let blobs = files
            .values()
            .map(|bytes| (blob_id(bytes), bytes.clone()))
            .collect();
        Self {
            tip: INITIAL.into(),
            root: ROOT.into(),
            reject,
            files,
            blobs,
            tree: Vec::new(),
            commits: 0,
            outside_commits: 0,
            uploaded_blobs: 0,
            inline_blobs: 0,
            built: BTreeMap::new(),
            ref_updates: 0,
            cancel_on_publish: None,
            content_gets: 0,
            content_deletes: 0,
            fault: None,
            commit_after_listing: None,
            tip_requests: 0,
            unmodified_tips: 0,
        }
    }

    fn outside_write(&mut self, path: String, bytes: Vec<u8>) {
        self.blobs.insert(blob_id(&bytes), bytes.clone());
        self.files.insert(path, bytes);
        self.outside_commits += 1;
        self.tip = format!("{:040x}", u64::from(self.outside_commits) + 3000);
        self.root = format!("{:040x}", u64::from(self.outside_commits) + 4000);
    }

    fn reply(&mut self, request: Request) -> Result<(StatusCode, Value), RepositoryError> {
        let path = request
            .url()
            .path()
            .strip_prefix("/repos/sample-owner/sample-notes")
            .ok_or(RepositoryError::Configuration)?;
        let body: Value = request
            .body()
            .and_then(psc_transport::Body::as_bytes)
            .map(serde_json::from_slice)
            .transpose()
            .map_err(|_| RepositoryError::Incomplete)?
            .unwrap_or(Value::Null);
        if let Some(fault) = &mut self.fault
            && let Some(failure) = fault.on_request(request.method(), path, &body)
        {
            return failure;
        }
        let ok = |value| Ok((StatusCode::OK, value));
        match (request.method(), path) {
            (&Method::GET, "") => ok(json!({"id":1700,"private":true,"permissions":{"push":true}})),
            (&Method::GET, "/git/ref/heads/devices/sample") => ok(ref_value(&self.tip)),
            (&Method::GET, path)
                if path.strip_prefix("/git/commits/") == Some(self.tip.as_str()) =>
            {
                ok(json!({"sha":self.tip,"tree":{"sha":self.root}}))
            }
            (&Method::GET, path)
                if path.strip_prefix("/git/trees/") == Some(self.root.as_str()) =>
            {
                assert_eq!(request.url().query(), Some("recursive=1"));
                let listing = tree_listing(&self.root, &self.files);
                if let Some((path, bytes)) = self.commit_after_listing.take() {
                    self.outside_write(path, bytes);
                }
                ok(listing)
            }
            (&Method::GET, path)
                if path
                    .strip_prefix("/git/trees/")
                    .is_some_and(|id| self.built.contains_key(id)) =>
            {
                let id = &path["/git/trees/".len()..];
                assert_eq!(request.url().query(), Some("recursive=1"));
                ok(tree_listing(id, &self.built[id]))
            }
            (&Method::GET, path) if path.starts_with("/git/blobs/") => {
                ok(self.read_blob(&path["/git/blobs/".len()..])?)
            }
            (&Method::POST, "/git/blobs") => Ok(created(self.create_blob(&body)?)),
            (&Method::POST, "/git/trees") => Ok(created(self.create_tree(&body)?)),
            (&Method::POST, "/git/commits") => Ok(created(self.create_commit(&body))),
            (&Method::PATCH, "/git/refs/heads/devices/sample") => self.update_ref(&body),
            _ => Err(RepositoryError::Incomplete),
        }
    }

    fn read_blob(&mut self, sha: &str) -> Result<Value, RepositoryError> {
        let bytes = self.blobs.get(sha).ok_or(RepositoryError::Incomplete)?;
        if self
            .files
            .iter()
            .any(|(path, file)| !path.starts_with("PSC/") && file == bytes)
        {
            self.content_gets += 1;
        }
        Ok(
            json!({"sha":sha,"encoding":"base64","size":bytes.len(),"content":STANDARD.encode(bytes)}),
        )
    }

    fn create_blob(&mut self, body: &Value) -> Result<Value, RepositoryError> {
        self.uploaded_blobs += 1;
        let encoded = body["content"]
            .as_str()
            .ok_or(RepositoryError::Incomplete)?;
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|_| RepositoryError::Incomplete)?;
        let sha = blob_id(&bytes);
        self.blobs.insert(sha.clone(), bytes);
        Ok(json!({"sha":sha}))
    }

    fn create_tree(&mut self, body: &Value) -> Result<Value, RepositoryError> {
        assert_eq!(body["base_tree"], self.root);
        self.tree = body["tree"]
            .as_array()
            .cloned()
            .ok_or(RepositoryError::Incomplete)?;
        let mut built = self.files.clone();
        let mut tree = std::mem::take(&mut self.tree);
        for edit in &mut tree {
            self.build_entry(edit, &mut built)?;
        }
        self.tree = tree;
        let id = candidate_id(self.commits + 1, NEW_TREE, 1000);
        self.built.insert(id.clone(), built);
        Ok(json!({"sha":id}))
    }

    fn build_entry(
        &mut self,
        edit: &mut Value,
        built: &mut BTreeMap<String, Vec<u8>>,
    ) -> Result<(), RepositoryError> {
        let path = edit["path"]
            .as_str()
            .ok_or(RepositoryError::Incomplete)?
            .to_owned();
        if let Some(content) = edit["content"].as_str() {
            // Like GitHub, a content entry creates the blob and takes its ID.
            assert!(edit.get("sha").is_none());
            let bytes = content.as_bytes().to_vec();
            self.inline_blobs += 1;
            edit["sha"] = json!(blob_id(&bytes));
            edit.as_object_mut().map(|entry| entry.remove("content"));
            self.blobs.insert(blob_id(&bytes), bytes.clone());
            built.insert(path, bytes);
        } else if let Some(sha) = edit["sha"].as_str() {
            let bytes = self.blobs.get(sha).ok_or(RepositoryError::Incomplete)?;
            built.insert(path, bytes.clone());
        } else {
            built.remove(&path);
        }
        Ok(())
    }

    fn create_commit(&mut self, body: &Value) -> Value {
        assert_eq!(body["tree"], candidate_id(self.commits + 1, NEW_TREE, 1000));
        assert_eq!(body["parents"], json!([self.tip]));
        self.commits += 1;
        json!({"sha":candidate_id(self.commits, RESULT, 2000)})
    }

    fn apply_edit(&mut self, edit: &Value) -> Result<(), RepositoryError> {
        let path = edit["path"].as_str().ok_or(RepositoryError::Incomplete)?;
        if let Some(sha) = edit["sha"].as_str() {
            let bytes = self.blobs.get(sha).ok_or(RepositoryError::Incomplete)?;
            self.files.insert(path.into(), bytes.clone());
            return Ok(());
        }
        self.files.remove(path);
        if !path.starts_with("PSC/") {
            self.content_deletes += 1;
        }
        Ok(())
    }

    fn update_ref(&mut self, body: &Value) -> Result<(StatusCode, Value), RepositoryError> {
        let candidate = candidate_id(self.commits, RESULT, 2000);
        assert_eq!(*body, json!({"sha":candidate,"force":false}));
        self.ref_updates += 1;
        if self.reject {
            self.tip = WINNER.into();
            return Ok((StatusCode::UNPROCESSABLE_ENTITY, Value::Null));
        }
        for edit in self.tree.clone() {
            self.apply_edit(&edit)?;
        }
        self.tip = candidate;
        self.root = candidate_id(self.commits, NEW_TREE, 1000);
        if let Some(cancel) = &self.cancel_on_publish {
            cancel.cancel();
        }
        Ok((StatusCode::OK, ref_value(&self.tip)))
    }
}

fn created(value: Value) -> (StatusCode, Value) {
    (StatusCode::CREATED, value)
}

fn tree_listing(id: &str, files: &BTreeMap<String, Vec<u8>>) -> Value {
    let entries: Vec<_> = files
        .iter()
        .map(|(path, bytes)| {
            json!({"path":path, "type":"blob", "mode":"100644", "sha":blob_id(bytes)})
        })
        .collect();
    json!({"sha":id,"truncated":false,"tree":entries})
}

fn candidate_id(sequence: u32, first: &str, seed: u64) -> String {
    if sequence == 1 {
        first.into()
    } else {
        format!("{:040x}", seed + u64::from(sequence))
    }
}

fn ref_value(sha: &str) -> Value {
    json!({"ref":"refs/heads/devices/sample","object":{"sha":sha}})
}

struct Recorded(Mutex<Replies>);

impl Transport for Recorded {
    async fn send(
        &self,
        request: Request,
        _: u64,
    ) -> Result<(StatusCode, Vec<u8>), RepositoryError> {
        let (status, response) = self
            .0
            .lock()
            .map_err(|_| RepositoryError::Incomplete)?
            .reply(request)?;
        Ok((status, response.to_string().into_bytes()))
    }

    async fn send_conditional(
        &self,
        request: Request,
        _: u64,
    ) -> Result<Conditional, RepositoryError> {
        std::future::ready(self.answer_conditional(request)).await
    }
}

impl Recorded {
    /// Answer as GitHub does for a matching `If-None-Match`.
    fn answer_conditional(&self, request: Request) -> Result<Conditional, RepositoryError> {
        let mut replies = self.0.lock().map_err(|_| RepositoryError::Incomplete)?;
        let sent = request
            .headers()
            .get(psc_transport::header::IF_NONE_MATCH)
            .cloned();
        let (status, response) = replies.reply(request)?;
        replies.tip_requests += 1;
        let etag = format!("\"{}\"", replies.tip);
        if status == StatusCode::OK && sent.is_some_and(|sent| sent == etag.as_str()) {
            replies.unmodified_tips += 1;
            return Ok(Conditional {
                status: StatusCode::NOT_MODIFIED,
                etag: None,
                body: Vec::new(),
            });
        }
        Ok(Conditional {
            status,
            etag: Some(etag),
            body: response.to_string().into_bytes(),
        })
    }
}

// Scratch fixture directories have one writer and are never opened by the CLI.
struct FixtureFolder<'a> {
    content: &'a Path,
    staging: &'a Path,
    cancel_before_put: Option<&'a CancellationToken>,
    install_faults: &'a mut [fixture_replay::InstallFault],
    disk: Disk,
}

/// How a test device's disk differs from an ordinary one.
#[derive(Clone, Copy, PartialEq)]
enum Disk {
    Ordinary,
    /// Ignores capitals and how accents are encoded.
    FoldsNames,
    /// Stops, as if the app closed, before a removed file moves.
    StopsBeforeStaging,
}

impl FixtureFolder<'_> {
    /// Where `path` leads on this disk.
    fn resolve(&self, path: &str) -> std::path::PathBuf {
        let mut found = self.content.to_path_buf();
        for part in path.split('/') {
            let same = (self.disk == Disk::FoldsNames).then(|| {
                fs::read_dir(&found)
                    .into_iter()
                    .flatten()
                    .filter_map(Result::ok)
                    .find(|entry| fold(&entry.file_name().to_string_lossy()) == fold(part))
            });
            match same.flatten() {
                Some(entry) => found.push(entry.file_name()),
                None => found.push(part),
            }
        }
        found
    }
}

/// Enough folding for the names these tests use.
fn fold(name: &str) -> String {
    name.to_lowercase().replace("e\u{301}", "\u{e9}")
}

impl LocalFiles for FixtureFolder<'_> {
    fn record_removal(
        &mut self,
        _key: &str,
        path: &str,
        _hash: &str,
        _record: &psc_adapter::DeletionRecord,
    ) -> Result<(), SyncError> {
        fs::create_dir_all(self.staging).map_err(|_| AdapterError::Storage)?;
        let listed = self.staging.join("listed");
        let mut paths = fs::read_to_string(&listed).unwrap_or_default();
        paths.push_str(path);
        paths.push('\n');
        fs::write(listed, paths).map_err(|_| AdapterError::Storage)?;
        Ok(())
    }
    fn scan(
        &mut self,
        previous: &BTreeMap<String, IndexEntry>,
        settings: &Settings,
    ) -> Result<ScanResult, SyncError> {
        Ok(scan_local(self.content, previous, settings)?)
    }
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, SyncError> {
        if !valid_path(path) {
            return Err(AdapterError::PermissionDenied.into());
        }
        if let Some(cancel) = self.cancel_before_put.take() {
            cancel.cancel();
        }
        // Like the real device folder, find a file only under the spelling on disk.
        let wanted = self.resolve(path);
        if cfg!(windows)
            && self.disk != Disk::FoldsNames
            && fs::canonicalize(&wanted).is_ok_and(|found| found.file_name() != wanted.file_name())
        {
            return Ok(None);
        }
        match fs::read(wanted) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(AdapterError::Storage.into()),
        }
    }
    fn install(
        &mut self,
        path: &str,
        expected: Option<&str>,
        bytes: &[u8],
        hash: &str,
    ) -> Result<IndexEntry, SyncError> {
        if !valid_path(path) {
            return Err(AdapterError::PermissionDenied.into());
        }
        if let Some(outcome) = self
            .install_faults
            .iter_mut()
            .find_map(|fault| fault.on_install(path))
        {
            return match outcome {
                fixture_replay::InstallOutcome::Interrupted => {
                    Err(AdapterError::Interrupted.into())
                }
                fixture_replay::InstallOutcome::Guard(content) => {
                    if let Some(content) = content {
                        let destination = self.content.join(path);
                        if let Some(parent) = destination.parent() {
                            fs::create_dir_all(parent).map_err(|_| AdapterError::Storage)?;
                        }
                        fs::write(destination, content).map_err(|_| AdapterError::Storage)?;
                    }
                    Err(SyncError::LocalChanged)
                }
            };
        }
        if psc_core::sync::content_hash(bytes) != hash {
            return Err(SyncError::ContentMismatch);
        }
        if self
            .read(path)?
            .as_deref()
            .map(psc_core::sync::content_hash)
            .as_deref()
            != expected
        {
            return Err(SyncError::LocalChanged);
        }
        let destination = self.resolve(path);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|_| AdapterError::Storage)?;
        }
        fs::write(destination, bytes).map_err(|_| AdapterError::Storage)?;
        self.scan(&BTreeMap::new(), &Settings::default())?
            .index
            .remove(path)
            .ok_or(SyncError::LocalChanged)
    }
    fn stage_removal(&mut self, path: &str, expected: &str, key: &str) -> Result<(), SyncError> {
        if self
            .read(path)?
            .as_deref()
            .map(psc_core::sync::content_hash)
            .as_deref()
            != Some(expected)
        {
            return Err(SyncError::LocalChanged);
        }
        if self.disk == Disk::StopsBeforeStaging {
            return Err(AdapterError::Interrupted.into());
        }
        fs::create_dir_all(self.staging).map_err(|_| AdapterError::Storage)?;
        if !component(key) {
            return Err(AdapterError::PermissionDenied.into());
        }
        let destination = self.staging.join(staged_name(key));
        if destination.exists() {
            return Err(SyncError::LocalChanged);
        }
        fs::rename(self.resolve(path), destination).map_err(|_| AdapterError::Storage)?;
        Ok(())
    }
    fn staged_removal(&mut self, key: &str) -> Result<Option<Vec<u8>>, SyncError> {
        if !component(key) {
            return Err(AdapterError::PermissionDenied.into());
        }
        match fs::read(self.staging.join(staged_name(key))) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(AdapterError::Storage.into()),
        }
    }
}

/// The engine's staging keys are opaque and can hold characters a filename cannot.
fn staged_name(key: &str) -> String {
    key.replace(':', "-")
}

fn config() -> AdapterConfig<'static> {
    AdapterConfig {
        app_id: "sample",
        app_folder: "Sample",
        metadata_folder: "PSC",
        commit_message: "Synthetic PSC cycle",
    }
}

#[tokio::test]
async fn engine_publishes_content_and_metadata_with_one_commit_and_then_advances_checkpoint()
-> Result<(), Box<dyn std::error::Error>> {
    for race in [Race::None, Race::RejectedRef, Race::CancelOnPublish] {
        publish_cycle(race).await?;
    }
    Ok(())
}

#[cfg(target_os = "windows")]
#[tokio::test]
async fn a_case_only_rename_travels_through_github_to_another_windows_device()
-> Result<(), Box<dyn std::error::Error>> {
    let scratch = tempfile::tempdir()?;
    let repository = selected_with(10, 500_000)?;
    let network = Recorded(Mutex::new(Replies::new(false, false)));
    let mut sender = CaseDevice::new(scratch.path(), "sender", DEVICE)?;
    let mut receiver = CaseDevice::new(
        scratch.path(),
        "receiver",
        "0b4a52a6-7e0b-4c0e-9d3c-3a1f6f6d9c11",
    )?;
    // Enough other notes that one removal is not held for confirmation.
    for index in 0..30 {
        fs::write(
            sender.content.join(format!("{index}.md")),
            index.to_string(),
        )?;
    }
    fs::write(sender.content.join(NOTE), b"first note")?;
    sender.sync(&repository, &network).await?;
    receiver.sync(&repository, &network).await?;

    fs::rename(sender.content.join(NOTE), sender.content.join("Note.md"))?;
    sender.sync(&repository, &network).await?;
    receiver.sync(&repository, &network).await?;
    sender.sync(&repository, &network).await?;

    {
        let replies = network
            .0
            .lock()
            .map_err(|_| io::Error::other("recorded state lock"))?;
        assert!(replies.files.contains_key("Sample/Note.md"));
        assert!(!replies.files.contains_key(PROVIDER_NOTE));
    }
    for device in [&sender, &receiver] {
        let names: Vec<_> = fs::read_dir(&device.content)?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<io::Result<_>>()?;
        assert!(names.iter().any(|name| name == "Note.md"), "{names:?}");
        assert!(!names.iter().any(|name| name == NOTE), "{names:?}");
        assert_eq!(names.len(), 31);
        assert_eq!(fs::read(device.content.join("Note.md"))?, b"first note");
    }
    Ok(())
}

struct CaseDevice {
    database: std::path::PathBuf,
    content: std::path::PathBuf,
    staging: std::path::PathBuf,
    state: StateStore,
    disk: Disk,
}

impl CaseDevice {
    fn new(root: &Path, name: &str, id: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let content = root.join(name);
        fs::create_dir(&content)?;
        let scope = Scope {
            workspace_id: WORKSPACE,
            app_id: "sample",
        };
        let database = root.join(format!("{name}.sqlite"));
        let mut state = StateStore::open(&database, scope, id)?;
        state.try_sync()?.bind_route("github")?;
        Ok(Self {
            database,
            content,
            staging: root.join(format!("{name}-staging")),
            state,
            disk: Disk::Ordinary,
        })
    }

    async fn sync(
        &mut self,
        repository: &Repository,
        network: &Recorded,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.sync_with(repository, network, &Settings::default(), &mut [])
            .await
    }

    async fn sync_with(
        &mut self,
        repository: &Repository,
        network: &Recorded,
        settings: &Settings,
        install_faults: &mut [fixture_replay::InstallFault],
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut local = FixtureFolder {
            content: &self.content,
            staging: &self.staging,
            cancel_before_put: None,
            install_faults,
            disk: self.disk,
        };
        let mut adapter = Batch::new(repository, network, config())?;
        let cancel = CancellationToken::default();
        let options = SyncOptions {
            device: ConflictContext {
                device_label: "Synthetic Windows",
                now: OffsetDateTime::UNIX_EPOCH,
            },
            app: &SAMPLE_APP,
            cancel: &cancel,
            budget: None,
        };
        SyncStatus::default()
            .sync_now(
                &mut self.state,
                &mut local,
                &mut adapter,
                settings,
                options,
                |_| {},
            )
            .await
            .map_err(|error| io::Error::other(format!("{error:?}")))?;
        Ok(())
    }
}

/// What happens around the single ref update.
#[derive(Clone, Copy, PartialEq)]
enum Race {
    None,
    RejectedRef,
    CancelOnPublish,
}

const SAMPLE_APP: AppProfile<'static> = AppProfile {
    display_name: "Sample",
    folder: "Sample",
    app_format: NonZeroU32::MIN,
    app_version: "0.1.0",
    platform: "macos",
};

async fn publish_cycle(race: Race) -> Result<(), Box<dyn std::error::Error>> {
    let scratch = tempfile::tempdir()?;
    let local = scratch.path().join("local");
    std::fs::create_dir(&local)?;
    std::fs::write(local.join(NOTE), b"first note")?;
    let mut local = FixtureFolder {
        content: &local,
        staging: scratch.path(),
        cancel_before_put: None,
        install_faults: &mut [],
        disk: Disk::Ordinary,
    };
    let mut device = bound_device(&scratch.path().join("device.sqlite"), race)?;
    let repository = selected_with(10, 500_000)?;
    let cancel = CancellationToken::default();
    let mut replies = Replies::new(race == Race::RejectedRef, race == Race::CancelOnPublish);
    replies.cancel_on_publish = (race == Race::CancelOnPublish).then(|| cancel.clone());
    let network = Recorded(Mutex::new(replies));
    let mut adapter = Batch::new(&repository, &network, config())?;
    seed_abandoned_attempt(&mut adapter).await?;
    let options = SyncOptions {
        device: ConflictContext {
            device_label: "Synthetic Mac",
            now: OffsetDateTime::UNIX_EPOCH,
        },
        app: &SAMPLE_APP,
        cancel: &cancel,
        budget: None,
    };
    let mut status = SyncStatus::default();
    let result = status
        .sync_now(
            &mut device,
            &mut local,
            &mut adapter,
            &Settings::default(),
            options,
            |_| {},
        )
        .await;
    let replies = network
        .0
        .lock()
        .map_err(|_| io::Error::other("recorded state lock"))?;
    assert_abandoned_attempt_dropped(&replies);
    if race != Race::RejectedRef {
        assert!(result.is_ok());
        return assert_published(&mut device, &replies, race);
    }
    assert!(matches!(
        result,
        Err(SyncError::Adapter(AdapterError::PreconditionFailed))
    ));
    assert_nothing_committed(&mut device, &replies)
}

fn assert_nothing_committed(
    device: &mut StateStore,
    replies: &Replies,
) -> Result<(), Box<dyn std::error::Error>> {
    let after = device.snapshot()?;
    assert_eq!(after.checkpoint.as_deref(), Some("prior-checkpoint"));
    assert!(after.bases.is_empty());
    assert_eq!(replies.files.len(), 1);
    Ok(())
}

/// A caller can drop its sync future before the normal cleanup runs.
/// Seed an abandoned candidate so the next cycle can prove it never publishes it.
async fn seed_abandoned_attempt(adapter: &mut impl StorageAdapter) -> io::Result<()> {
    adapter
        .apply(Change::put(
            "abandoned.md",
            b"unfinished attempt".to_vec(),
            WriteGuard::Missing,
        ))
        .await
        .map(|_| ())
        .map_err(io_adapter)
}

/// A device bound to GitHub with a prior checkpoint, and a shared base when
/// the case needs a conflicting note.
fn bound_device(database: &Path, race: Race) -> Result<StateStore, Box<dyn std::error::Error>> {
    let scope = Scope {
        workspace_id: WORKSPACE,
        app_id: "sample",
    };
    let mut device = StateStore::open(database, scope, DEVICE)?;
    device.try_sync()?.bind_route("github")?;
    device.try_sync()?.commit_progress(&Progress {
        index: vec![],
        bases: (race == Race::CancelOnPublish)
            .then(|| PathChange::Set {
                path: NOTE.into(),
                entry: BaseEntry {
                    content_hash: psc_core::sync::content_hash(b"common version"),
                    revision: blob_id(b"common version"),
                },
            })
            .into_iter()
            .collect(),
        checkpoint: Some("prior-checkpoint".into()),
        last_sync_at: None,
    })?;
    Ok(device)
}

fn assert_abandoned_attempt_dropped(replies: &Replies) {
    assert_eq!(replies.commits, 1);
    assert_eq!(replies.ref_updates, 1);
    assert!(!replies.files.contains_key("Sample/abandoned.md"));
    assert!(
        replies
            .tree
            .iter()
            .all(|entry| entry["path"] != "Sample/abandoned.md")
    );
}

fn assert_published(
    device: &mut StateStore,
    replies: &Replies,
    race: Race,
) -> Result<(), Box<dyn std::error::Error>> {
    let after = device.snapshot()?;
    assert_eq!(after.checkpoint.as_deref(), Some(RESULT));
    let expected: &[u8] = if race == Race::CancelOnPublish {
        let copies = device.try_sync()?.list_conflicts()?;
        assert_eq!(copies.len(), 1);
        let copy = &copies[0];
        assert!(!copy.staged);
        assert_eq!(
            replies.files[&format!("Sample/{}", copy.copy_path)],
            b"first note"
        );
        assert_eq!(
            after.bases.get(&copy.copy_path).map(|base| &base.revision),
            Some(&blob_id(b"first note"))
        );
        b"original note"
    } else {
        b"first note"
    };
    assert_eq!(
        after.bases.get(NOTE).map(|base| &base.revision),
        Some(&blob_id(expected))
    );
    assert_eq!(replies.files[PROVIDER_NOTE], expected);
    assert!(replies.files.contains_key("PSC/apps/sample.json"));
    assert!(
        replies
            .files
            .keys()
            .any(|path| path.starts_with("PSC/devices/"))
    );
    Ok(())
}

#[tokio::test]
async fn github_connection_reads_the_workspace_without_publishing()
-> Result<(), Box<dyn std::error::Error>> {
    let repository = selected_with(10, 500_000)?;
    let network = Recorded(Mutex::new(Replies::new(false, true)));
    let mut adapter = Batch::new(&repository, &network, config())?;
    let metadata = adapter.metadata().await.map_err(io_adapter)?;
    let workspace = psc_core::workspace::connect_workspace(
        &metadata,
        &Settings::default(),
        "sample",
        "Sample",
        DEVICE,
    )
    .map_err(|error| io::Error::other(format!("{error:?}")))?;
    assert_eq!(workspace.workspace_id, WORKSPACE);
    let replies = network
        .0
        .lock()
        .map_err(|_| io::Error::other("recorded state lock"))?;
    assert_eq!(replies.commits, 0);
    assert_eq!(replies.ref_updates, 0);
    Ok(())
}

#[tokio::test]
async fn the_adapter_publishes_a_deleted_file_and_its_tombstone_together()
-> Result<(), Box<dyn std::error::Error>> {
    let repository = selected_with(10, 500_000)?;
    let network = Recorded(Mutex::new(Replies::new(false, true)));
    let mut adapter = Batch::new(&repository, &network, config())?;
    let record = psc_adapter::DeletionRecord {
        path: NOTE.into(),
        device_id: DEVICE.into(),
        content_hash: psc_core::sync::content_hash(b"original note"),
        deleted_at: "2026-01-01T12:00:00Z".into(),
        ..Default::default()
    };
    let revision = blob_id(b"original note");
    adapter
        .apply(Change::Remove(RemovalChange::Atomic {
            expected: &revision,
            record: record.clone(),
        }))
        .await
        .map_err(io_adapter)?;
    assert_eq!(adapter.tombstones().await.map_err(io_adapter)?, [record]);
    assert!(
        network
            .0
            .lock()
            .map_err(|_| io::Error::other("recorded state lock"))?
            .files
            .contains_key(PROVIDER_NOTE)
    );
    assert_eq!(adapter.commit_batch().await.map_err(io_adapter)?, RESULT);
    let remote = network
        .0
        .lock()
        .map_err(|_| io::Error::other("recorded state lock"))?;
    assert!(!remote.files.contains_key(PROVIDER_NOTE));
    assert!(
        remote
            .files
            .contains_key(&format!("PSC/tombstones/sample/{DEVICE}.jsonl"))
    );
    assert_eq!(remote.commits, 1);
    Ok(())
}

#[tokio::test]
async fn a_move_reuses_the_existing_blob_and_publishes_the_deletion_record_in_the_same_commit()
-> Result<(), Box<dyn std::error::Error>> {
    let repository = selected_with(10, 500_000)?;
    let network = Recorded(Mutex::new(Replies::new(false, true)));
    let mut adapter = Batch::new(&repository, &network, config())?;
    let record = psc_adapter::DeletionRecord {
        path: NOTE.into(),
        device_id: DEVICE.into(),
        content_hash: psc_core::sync::content_hash(b"original note"),
        deleted_at: "2026-01-01T12:00:00Z".into(),
        ..Default::default()
    };
    let revision = blob_id(b"original note");
    assert_eq!(
        adapter
            .apply(Change::Move {
                to: "renamed.md",
                expected: &revision,
                record
            })
            .await
            .map_err(io_adapter)?
            .revision()
            .map_err(io_adapter)?,
        revision,
    );
    assert_eq!(adapter.commit_batch().await.map_err(io_adapter)?, RESULT);
    let remote = network
        .0
        .lock()
        .map_err(|_| io::Error::other("recorded state lock"))?;
    assert!(!remote.files.contains_key(PROVIDER_NOTE));
    assert_eq!(remote.files["Sample/renamed.md"], b"original note");
    // The tombstone is small text, so it travels inside the tree request.
    assert_eq!((remote.uploaded_blobs, remote.inline_blobs), (0, 1));
    assert_eq!(remote.commits, 1);
    Ok(())
}

fn io_adapter(error: AdapterError) -> io::Error {
    io::Error::other(format!("{error:?}"))
}

#[test]
fn produces_a_git_compatible_blob_id() {
    assert_eq!(blob_id(b"note"), "0aee50c99525c19d8a10748c69cfb5a780f3558f");
}

mod fixture_replay;

mod change_check;
mod disconnect;
mod extra_file;
mod moves;
