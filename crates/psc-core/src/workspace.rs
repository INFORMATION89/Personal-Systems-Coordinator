//! Guarded workspace metadata initialization, registration, and updates.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use psc_adapter::{AdapterError, Change, MetadataSnapshot, StorageAdapter};
use psc_state::Snapshot;
use serde::{Serialize, de::DeserializeOwned};
use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

use crate::config::{Settings, valid_app_id, valid_folder_component};
use crate::error::PscError;
use crate::metadata::{AppRegistryEntry, DeviceStatus, ReaderRequirement, WorkspaceMetadata};
use crate::sync::SyncError;

const WORKSPACE_FILE: &str = "workspace.json";
const APPS_DIRECTORY: &str = "apps";
const DEVICES_DIRECTORY: &str = "devices";

/// App and platform details provided by the host for a sync cycle.
pub struct AppProfile<'a> {
    /// User-visible app name.
    pub display_name: &'a str,
    /// Registered content folder.
    pub folder: &'a str,
    /// App data format supported by this host.
    pub app_format: NonZeroU32,
    /// Host app version string.
    pub app_version: &'a str,
    /// Name of the host operating system.
    pub platform: &'a str,
}

/// Validated shared workspace records from one read-only observation.
pub struct WorkspaceCatalog {
    /// Workspace identity and format.
    pub workspace: WorkspaceMetadata,
    /// Registered apps, in app ID order.
    pub apps: Vec<AppRegistryEntry>,
    /// Recorded device status for the requested app.
    pub devices: Vec<DeviceStatus>,
}

/// Read an existing workspace catalog, rejecting a replaced workspace.
pub fn read_workspace_catalog(
    metadata: &MetadataSnapshot,
    settings: &Settings,
    workspace_id: &str,
    app_id: &str,
) -> Result<WorkspaceCatalog, SyncError> {
    let catalog = Catalog::load(metadata, settings)?;
    let workspace = catalog
        .workspace
        .filter(|workspace| workspace.workspace_id == workspace_id)
        .ok_or_else(|| corrupt(&workspace_path(settings)))?;
    let devices = catalog
        .devices
        .into_iter()
        .filter_map(|(path, device)| match classify_path(&path, settings) {
            Some(RecordKind::Device {
                app_id: recorded_app,
                ..
            }) if recorded_app == app_id => Some(device),
            _ => None,
        })
        .collect();
    Ok(WorkspaceCatalog {
        workspace,
        apps: catalog.apps.into_values().collect(),
        devices,
    })
}

/// Verify an initialized workspace and the app's intended folder without writing remotely.
pub fn connect_workspace(
    metadata: &MetadataSnapshot,
    settings: &Settings,
    app_id: &str,
    folder: &str,
    device_id: &str,
) -> Result<WorkspaceMetadata, SyncError> {
    validate_connection(settings, app_id, folder, device_id)?;
    let catalog = Catalog::load(metadata, settings)?;
    if let Some(owner) = catalog
        .apps
        .values()
        .find(|entry| entry.app_id != app_id && entry.folder.eq_ignore_ascii_case(folder))
    {
        return Err(SyncError::Rejected(PscError::FolderNameConflict {
            folder: folder.into(),
            owner_app_id: owner.app_id.clone(),
        }));
    }
    if catalog
        .apps
        .get(app_id)
        .is_some_and(|app| app.folder != folder)
    {
        return Err(invalid_config("app_folder_name"));
    }
    catalog
        .workspace
        .ok_or_else(|| corrupt(&workspace_path(settings)))
}

/// Validate host-supplied identifiers before opening or initializing the selected route.
pub fn validate_connection(
    settings: &Settings,
    app_id: &str,
    folder: &str,
    device_id: &str,
) -> Result<(), SyncError> {
    if !valid_folder_component(&settings.psc_metadata_dir_name) {
        return Err(invalid_config("psc_metadata_dir_name"));
    }
    for (field, valid) in [
        ("app_id", valid_app_id(app_id)),
        ("app_folder_name", valid_folder(folder, settings)),
        ("device_id", DeviceId::parse(device_id).is_some()),
    ] {
        if !valid {
            return Err(invalid_config(field));
        }
    }
    Ok(())
}

/// Read the workspace identity or create it once under the adapter's guard.
///
/// An intervening creator wins. Use the returned ID when opening device-local state.
pub async fn open_workspace(
    remote: &mut impl StorageAdapter,
    settings: &Settings,
    candidate_id: &str,
    creator: &str,
    now: OffsetDateTime,
) -> Result<WorkspaceMetadata, SyncError> {
    update(
        remote,
        settings,
        || Ok(()),
        |catalog| {
            if let Some(workspace) = &catalog.workspace {
                return Ok(Mutation::Keep(workspace.clone()));
            }
            let path = workspace_path(settings);
            if !catalog.apps.is_empty() || !catalog.devices.is_empty() {
                return Err(corrupt(&path));
            }
            write_value(path, new_workspace(candidate_id, creator, now)?)
        },
    )
    .await
}

/// Prepare the same validated initial workspace marker for a route that needs a first commit.
pub fn initial_workspace_marker(
    settings: &Settings,
    workspace_id: &str,
    creator: &str,
    now: OffsetDateTime,
) -> Result<(String, Vec<u8>), SyncError> {
    if !valid_folder_component(&settings.psc_metadata_dir_name) {
        return Err(invalid_config("psc_metadata_dir_name"));
    }
    let path = workspace_path(settings);
    let marker = new_workspace(workspace_id, creator, now)?;
    let bytes = serde_json::to_vec(&marker).map_err(|_| corrupt(&path))?;
    Ok((path, bytes))
}

fn new_workspace(
    workspace_id: &str,
    creator: &str,
    now: OffsetDateTime,
) -> Result<WorkspaceMetadata, SyncError> {
    if !valid_uuid(workspace_id) {
        return Err(invalid_config("workspace_id"));
    }
    if !valid_app_id(creator) {
        return Err(invalid_config("app_id"));
    }
    Ok(WorkspaceMetadata {
        format: NonZeroU32::MIN,
        min_reader_format: NonZeroU32::MIN,
        workspace_id: workspace_id.into(),
        created_at: now
            .to_offset(UtcOffset::UTC)
            .format(&Rfc3339)
            .map_err(|_| invalid_config("clock"))?,
        created_by_app: creator.into(),
        extra: BTreeMap::new(),
    })
}

pub(crate) async fn register_app(
    remote: &mut impl StorageAdapter,
    settings: &Settings,
    state: &Snapshot,
    app: &AppProfile<'_>,
    label: &str,
    check: impl Fn() -> Result<(), SyncError>,
) -> Result<Vec<String>, SyncError> {
    for (field, valid) in [
        ("app_id", valid_app_id(&state.app_id)),
        ("app_display_name", !app.display_name.is_empty()),
        ("app_folder_name", valid_folder(app.folder, settings)),
        ("app_version", !app.app_version.is_empty()),
        ("platform", !app.platform.is_empty()),
        ("device_label", !label.is_empty()),
        ("device_id", DeviceId::parse(&state.device_id).is_some()),
    ] {
        if !valid {
            return Err(invalid_config(field));
        }
    }
    update(remote, settings, check, |catalog| {
        catalog.require_workspace(settings, &state.workspace_id)?;
        if let Some(owner) = catalog.apps.values().find(|entry| {
            entry.app_id != state.app_id && entry.folder.eq_ignore_ascii_case(app.folder)
        }) {
            return Err(SyncError::Rejected(PscError::FolderNameConflict {
                folder: app.folder.into(),
                owner_app_id: owner.app_id.clone(),
            }));
        }

        let prior = catalog.apps.get(&state.app_id);
        if let Some(prior) = prior {
            if prior.folder != app.folder {
                return Err(invalid_config("app_folder_name"));
            }
            if prior.display_name == app.display_name && prior.app_format >= app.app_format {
                return Ok(Mutation::Keep(catalog.unexpected.clone()));
            }
        }

        let mut entry = prior.cloned().unwrap_or_else(|| AppRegistryEntry {
            format: NonZeroU32::MIN,
            min_reader_format: NonZeroU32::MIN,
            app_id: state.app_id.clone(),
            display_name: app.display_name.into(),
            folder: app.folder.into(),
            app_format: app.app_format,
            published: Vec::new(),
            extra: BTreeMap::new(),
        });
        entry.display_name = app.display_name.into();
        entry.app_format = entry.app_format.max(app.app_format);
        write_record(
            app_path(settings, &state.app_id),
            &entry,
            catalog.unexpected.clone(),
        )
    })
    .await
}

/// When this device last synced, and whether that sync shared anything.
#[derive(Clone, Copy)]
pub(crate) enum LastSync<'a> {
    /// The sync uploaded, downloaded, removed or renamed something.
    Shared(&'a str),
    /// The sync found nothing to share, so an existing status keeps its time.
    Idle(&'a str),
}

impl<'a> LastSync<'a> {
    fn time(self) -> &'a str {
        match self {
            Self::Shared(time) | Self::Idle(time) => time,
        }
    }
}

pub(crate) async fn publish_device(
    remote: &mut impl StorageAdapter,
    settings: &Settings,
    state: &Snapshot,
    app: &AppProfile<'_>,
    label: &str,
    last_sync: LastSync<'_>,
    check: impl Fn() -> Result<(), SyncError>,
) -> Result<(), SyncError> {
    update(remote, settings, check, |catalog| {
        catalog.require_workspace(settings, &state.workspace_id)?;
        let device =
            DeviceId::parse(&state.device_id).ok_or_else(|| invalid_config("device_id"))?;
        let path = device_path(settings, device, &state.app_id);
        let prior = catalog.devices.get(&path);
        let mut status = prior.cloned().unwrap_or_else(|| DeviceStatus {
            format: NonZeroU32::MIN,
            min_reader_format: NonZeroU32::MIN,
            device_id: state.device_id.clone(),
            label: label.into(),
            platform: app.platform.into(),
            app_version: app.app_version.into(),
            psc_version: env!("CARGO_PKG_VERSION").into(),
            last_sync_at: last_sync.time().into(),
            extra: BTreeMap::new(),
        });
        status.label = label.into();
        status.platform = app.platform.into();
        status.app_version = app.app_version.into();
        status.psc_version = env!("CARGO_PKG_VERSION").into();
        // A sync that changed nothing must not create a commit just to move the
        // timestamp; the next sync that shares something refreshes it.
        match (last_sync, prior) {
            (LastSync::Idle(_), Some(prior)) => {
                status.last_sync_at.clone_from(&prior.last_sync_at);
            }
            _ => status.last_sync_at = last_sync.time().into(),
        }
        if prior == Some(&status) {
            return Ok(Mutation::Keep(()));
        }
        write_record(path, &status, ())
    })
    .await
}

struct Catalog {
    workspace: Option<WorkspaceMetadata>,
    apps: BTreeMap<String, AppRegistryEntry>,
    devices: BTreeMap<String, DeviceStatus>,
    unexpected: Vec<String>,
}

impl Catalog {
    fn load(snapshot: &MetadataSnapshot, settings: &Settings) -> Result<Self, SyncError> {
        let mut catalog = Self {
            workspace: None,
            apps: BTreeMap::new(),
            devices: BTreeMap::new(),
            unexpected: Vec::new(),
        };
        let recognized: Vec<_> = snapshot
            .files
            .iter()
            .filter_map(|(path, bytes)| {
                classify_path(path, settings).map(|kind| (path, bytes, kind))
            })
            .collect();

        let metadata_prefix = format!("{}/", settings.psc_metadata_dir_name);
        catalog.unexpected = snapshot
            .files
            .keys()
            .filter(|path| {
                path.strip_prefix(&metadata_prefix).is_some_and(|name| {
                    name != "README.txt"
                        && !name.starts_with("tombstones/")
                        && classify_path(path, settings).is_none()
                })
            })
            .cloned()
            .collect();

        // Inspect every reader requirement before interpreting the fields of any record.
        for (path, bytes, _) in &recognized {
            let requirement: ReaderRequirement = decode(path, bytes)?;
            requirement
                .check(settings.supported_format_version)
                .map_err(SyncError::Rejected)?;
        }
        for (path, bytes, kind) in recognized {
            match kind {
                RecordKind::Workspace => {
                    catalog.workspace = Some(workspace_record(path, bytes)?);
                }
                RecordKind::App(app_id) => {
                    let app = app_record(path, bytes, app_id, settings)?;
                    catalog.apps.insert(app_id.into(), app);
                }
                RecordKind::Device { id: device_id, .. } => {
                    let device = device_record(path, bytes, device_id)?;
                    catalog.devices.insert(path.clone(), device);
                }
            }
        }
        Ok(catalog)
    }

    fn require_workspace(&self, settings: &Settings, expected: &str) -> Result<(), SyncError> {
        if self
            .workspace
            .as_ref()
            .is_some_and(|workspace| workspace.workspace_id == expected)
        {
            return Ok(());
        }
        Err(corrupt(&workspace_path(settings)))
    }
}

fn workspace_record(path: &str, bytes: &[u8]) -> Result<WorkspaceMetadata, SyncError> {
    let workspace: WorkspaceMetadata = decode(path, bytes)?;
    if !valid_uuid(&workspace.workspace_id)
        || !valid_app_id(&workspace.created_by_app)
        || !valid_timestamp(&workspace.created_at)
    {
        return Err(corrupt(path));
    }
    Ok(workspace)
}

fn app_record(
    path: &str,
    bytes: &[u8],
    app_id: &str,
    settings: &Settings,
) -> Result<AppRegistryEntry, SyncError> {
    let app: AppRegistryEntry = decode(path, bytes)?;
    if app.app_id != app_id
        || app.display_name.is_empty()
        || !valid_folder(&app.folder, settings)
        || app.published.iter().any(|file| {
            file.path.is_empty()
                || file.readers.iter().any(|reader| !valid_app_id(reader))
                || file.readers.iter().collect::<BTreeSet<_>>().len() != file.readers.len()
        })
    {
        return Err(corrupt(path));
    }
    Ok(app)
}

fn device_record(
    path: &str,
    bytes: &[u8],
    device_id: DeviceId<'_>,
) -> Result<DeviceStatus, SyncError> {
    let device: DeviceStatus = decode(path, bytes)?;
    if device.device_id != device_id.0
        || device.label.is_empty()
        || device.platform.is_empty()
        || device.app_version.is_empty()
        || device.psc_version.is_empty()
        || !valid_timestamp(&device.last_sync_at)
    {
        return Err(corrupt(path));
    }
    Ok(device)
}

enum RecordKind<'a> {
    Workspace,
    App(&'a str),
    Device { id: DeviceId<'a>, app_id: &'a str },
}

fn classify_path<'a>(path: &'a str, settings: &Settings) -> Option<RecordKind<'a>> {
    let mut segments = path.split('/');
    if segments.next()? != settings.psc_metadata_dir_name {
        return None;
    }
    match (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) {
        (Some(WORKSPACE_FILE), None, None, None) => Some(RecordKind::Workspace),
        (Some(APPS_DIRECTORY), Some(name), None, None) => {
            let app = name.strip_suffix(".json").filter(|app| valid_app_id(app))?;
            Some(RecordKind::App(app))
        }
        (Some(DEVICES_DIRECTORY), Some(device), Some(name), None) => {
            let id = DeviceId::parse(device)?;
            let app_id = name.strip_suffix(".json").filter(|app| valid_app_id(app))?;
            Some(RecordKind::Device { id, app_id })
        }
        _ => None,
    }
}

enum Mutation<T> {
    Keep(T),
    Write {
        path: String,
        bytes: Vec<u8>,
        result: T,
    },
}

async fn update<T>(
    remote: &mut impl StorageAdapter,
    settings: &Settings,
    check: impl Fn() -> Result<(), SyncError>,
    plan: impl Fn(&Catalog) -> Result<Mutation<T>, SyncError>,
) -> Result<T, SyncError> {
    if !valid_folder_component(&settings.psc_metadata_dir_name) {
        return Err(invalid_config("psc_metadata_dir_name"));
    }
    let mut attempts = 0_u64;
    loop {
        check()?;
        let snapshot = remote.metadata().await?;
        check()?;
        let catalog = Catalog::load(&snapshot, settings)?;
        match plan(&catalog)? {
            Mutation::Keep(result) => return Ok(result),
            Mutation::Write {
                path,
                bytes,
                result,
            } if attempts <= u64::from(settings.max_retries) => {
                match remote
                    .apply(Change::write_metadata(&path, bytes, &snapshot.revision))
                    .await
                {
                    Ok(_) => return Ok(result),
                    Err(AdapterError::PreconditionFailed) => attempts += 1,
                    Err(error) => return Err(error.into()),
                }
            }
            Mutation::Write { .. } => return Err(AdapterError::PreconditionFailed.into()),
        }
    }
}

fn write_value<T: Serialize>(path: String, result: T) -> Result<Mutation<T>, SyncError> {
    let bytes = serde_json::to_vec(&result).map_err(|_| corrupt(&path))?;
    Ok(Mutation::Write {
        path,
        bytes,
        result,
    })
}

fn write_record<T: Serialize, R>(
    path: String,
    record: &T,
    result: R,
) -> Result<Mutation<R>, SyncError> {
    let bytes = serde_json::to_vec(record).map_err(|_| corrupt(&path))?;
    Ok(Mutation::Write {
        path,
        bytes,
        result,
    })
}

fn decode<T: DeserializeOwned>(path: &str, bytes: &[u8]) -> Result<T, SyncError> {
    serde_json::from_slice(bytes).map_err(|_| corrupt(path))
}

fn workspace_path(settings: &Settings) -> String {
    format!("{}/{}", settings.psc_metadata_dir_name, WORKSPACE_FILE)
}

fn app_path(settings: &Settings, app: &str) -> String {
    format!(
        "{}/{APPS_DIRECTORY}/{app}.json",
        settings.psc_metadata_dir_name
    )
}

fn device_path(settings: &Settings, device: DeviceId<'_>, app: &str) -> String {
    format!(
        "{}/{DEVICES_DIRECTORY}/{}/{app}.json",
        settings.psc_metadata_dir_name, device.0
    )
}

#[derive(Clone, Copy)]
struct DeviceId<'a>(&'a str);

impl<'a> DeviceId<'a> {
    fn parse(id: &'a str) -> Option<Self> {
        valid_uuid(id).then_some(Self(id))
    }
}

fn valid_uuid(value: &str) -> bool {
    let mut groups = value.split('-');
    [8, 4, 4, 4, 12].into_iter().all(|width| {
        groups.next().is_some_and(|group| {
            group.len() == width && group.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    }) && groups.next().is_none()
}

fn valid_timestamp(value: &str) -> bool {
    OffsetDateTime::parse(value, &Rfc3339).is_ok_and(|time| time.offset() == UtcOffset::UTC)
}

fn valid_folder(name: &str, settings: &Settings) -> bool {
    valid_folder_component(name) && !name.eq_ignore_ascii_case(&settings.psc_metadata_dir_name)
}

fn corrupt(path: &str) -> SyncError {
    SyncError::Rejected(PscError::CorruptMetadata { path: path.into() })
}

fn invalid_config(field: &str) -> SyncError {
    SyncError::Rejected(PscError::InvalidConfig {
        field: field.into(),
    })
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::io;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use psc_adapter::memory::MemoryAdapter;
    use serde_json::json;

    use super::*;

    const CANDIDATE: &str = "04e1d088-aa61-4f06-aa69-ff36909f2925";
    const WINNER: &str = "e7c54068-4c40-4869-af19-9d922be958e1";

    fn complete<T>(future: impl Future<Output = T>) -> io::Result<T> {
        match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(value) => Ok(value),
            Poll::Pending => Err(io::Error::other("memory operation unexpectedly yielded")),
        }
    }

    #[test]
    fn a_loser_reads_the_workspace_creation_winner() -> io::Result<()> {
        let mut remote = MemoryAdapter::new(BTreeMap::new(), Vec::new());
        let settings = Settings {
            max_retries: 0,
            ..Settings::default()
        };
        let path = workspace_path(&settings);
        let winner = serde_json::to_vec(&json!({
            "format": 1, "min_reader_format": 1, "workspace_id": WINNER,
            "created_at": "2026-01-01T12:00:00Z", "created_by_app": "solstice",
            "future_field": {"kept": true}
        }))?;
        remote.race_metadata_write(path.clone(), winner.clone());

        let workspace = complete(open_workspace(
            &mut remote,
            &settings,
            CANDIDATE,
            "commonplace",
            OffsetDateTime::UNIX_EPOCH,
        ))?
        .map_err(|error| io::Error::other(format!("{error:?}")))?;

        assert_eq!(workspace.workspace_id, WINNER);
        assert_eq!(remote.metadata_files().get(&path), Some(&winner));
        Ok(())
    }

    #[test]
    fn metadata_directory_must_be_one_path_component() -> io::Result<()> {
        let mut remote = MemoryAdapter::new(BTreeMap::new(), Vec::new());
        let settings = Settings {
            psc_metadata_dir_name: "../PSC".into(),
            ..Settings::default()
        };
        assert_eq!(
            complete(open_workspace(
                &mut remote,
                &settings,
                CANDIDATE,
                "commonplace",
                OffsetDateTime::UNIX_EPOCH,
            ))?,
            Err(invalid_config("psc_metadata_dir_name"))
        );
        assert!(remote.metadata_files().is_empty());
        Ok(())
    }

    #[test]
    fn an_intervening_registry_claim_keeps_its_folder() -> io::Result<()> {
        let mut remote = MemoryAdapter::new(BTreeMap::new(), Vec::new());
        let settings = Settings::default();
        complete(open_workspace(
            &mut remote,
            &settings,
            CANDIDATE,
            "commonplace",
            OffsetDateTime::UNIX_EPOCH,
        ))?
        .map_err(|error| io::Error::other(format!("{error:?}")))?;
        let winner_path = app_path(&settings, "solstice");
        let winner = serde_json::to_vec(&json!({
            "format":1,"min_reader_format":1,"app_id":"solstice",
            "display_name":"Solstice","folder":"Shared","app_format":1,"published":[]
        }))?;
        remote.race_metadata_write(winner_path.clone(), winner.clone());
        let state = Snapshot {
            workspace_id: CANDIDATE.into(),
            app_id: "commonplace".into(),
            device_id: WINNER.into(),
            route: None,
            checkpoint: None,
            last_sync_at: None,
            index: BTreeMap::new(),
            bases: BTreeMap::new(),
        };
        let app = AppProfile {
            display_name: "Commonplace",
            folder: "Shared",
            app_format: NonZeroU32::MIN,
            app_version: "1.0.0",
            platform: "macos",
        };
        assert_eq!(
            complete(register_app(
                &mut remote,
                &settings,
                &state,
                &app,
                "Mac",
                || Ok(())
            ))?,
            Err(SyncError::Rejected(PscError::FolderNameConflict {
                folder: "Shared".into(),
                owner_app_id: "solstice".into(),
            }))
        );
        assert_eq!(remote.metadata_files().get(&winner_path), Some(&winner));
        assert!(
            !remote
                .metadata_files()
                .contains_key(&app_path(&settings, &state.app_id))
        );
        Ok(())
    }
}
