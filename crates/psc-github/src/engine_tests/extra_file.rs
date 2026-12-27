//! One extra file syncs by its exact path, and nothing else does.

use std::error::Error;

use super::*;

const OTHER_DEVICE: &str = "0b4a52a6-7e0b-4c0e-9d3c-3a1f6f6d9c11";
const ROLES: &str = ".app/roles.json";
const NOTES: [&str; 5] = ["one.md", "two.md", "three.md", "four.md", "five.md"];

/// Markdown only, plus the one file when `extra` names it.
fn settings(extra: Option<&str>) -> Settings {
    Settings {
        allowed_extensions: vec![".md".into()],
        extra_file_path: extra.map(str::to_owned),
        ..Settings::default()
    }
}

struct Devices {
    repository: Repository,
    network: Recorded,
    first: CaseDevice,
    second: CaseDevice,
    _scratch: tempfile::TempDir,
}

impl Devices {
    fn new() -> Result<Self, Box<dyn Error>> {
        let scratch = tempfile::tempdir()?;
        let devices = Self {
            repository: selected_with(10, 500_000)?,
            network: Recorded(Mutex::new(Replies::new(false, false))),
            first: CaseDevice::new(scratch.path(), "first", DEVICE)?,
            second: CaseDevice::new(scratch.path(), "second", OTHER_DEVICE)?,
            _scratch: scratch,
        };
        for name in NOTES {
            write(&devices.first.content, name, name)?;
        }
        Ok(devices)
    }

    /// Two devices that both hold the notes and the extra file.
    async fn sharing() -> Result<Self, Box<dyn Error>> {
        let mut devices = Self::new()?;
        write(&devices.first.content, ROLES, "first")?;
        devices.first(Some(ROLES)).await?;
        devices.second(Some(ROLES)).await?;
        Ok(devices)
    }

    async fn first(&mut self, extra: Option<&str>) -> Result<(), Box<dyn Error>> {
        self.first
            .sync_with(&self.repository, &self.network, &settings(extra), &mut [])
            .await
    }

    async fn second(&mut self, extra: Option<&str>) -> Result<(), Box<dyn Error>> {
        self.second
            .sync_with(&self.repository, &self.network, &settings(extra), &mut [])
            .await
    }
}

fn write(root: &Path, path: &str, text: &str) -> io::Result<()> {
    let path = root.join(path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, text)
}

fn read(root: &Path, path: &str) -> Option<String> {
    fs::read_to_string(root.join(path)).ok()
}

/// The names in the hidden folder, sorted.
fn hidden(root: &Path) -> io::Result<Vec<String>> {
    let mut names = fs::read_dir(root.join(".app"))?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort_unstable();
    Ok(names)
}

#[tokio::test]
async fn only_the_exact_file_and_its_conflict_copies_are_sent() -> Result<(), Box<dyn Error>> {
    let mut devices = Devices::new()?;
    let others = [
        "looks.json",
        "roles.json",
        ".app/roles.json.bak",
        ".app/roles (conflict).json",
        ".app/roles (conflict Phone 2026-01-01 1200) notes.json",
        ".app/roles (conflict Phone 2026-01-01 1200 1).json",
        ".app/other (conflict Phone 2026-01-01 1200).json",
        "deeper/.app/roles.json",
    ];
    let copies = [
        ".app/roles (conflict Phone 2026-01-01 1200).json",
        ".app/roles (conflict My (old) Phone 2026-01-01 1200 2).json",
        ".app/roles (conflict A 2026-01-01 1200) (conflict B 2026-01-02 1300).json",
    ];
    for path in others.iter().chain(&copies).chain(&[ROLES]) {
        write(&devices.first.content, path, path)?;
    }

    devices.first(Some(ROLES)).await?;
    devices.second(Some(ROLES)).await?;

    for path in copies.iter().chain(&[ROLES]) {
        assert_eq!(read(&devices.second.content, path).as_deref(), Some(*path));
    }
    for path in others {
        assert_eq!(read(&devices.second.content, path), None, "{path}");
    }
    Ok(())
}

#[tokio::test]
async fn without_the_setting_the_file_is_never_recorded_deleted() -> Result<(), Box<dyn Error>> {
    let mut devices = Devices::sharing().await?;

    // An app without the setting, or an older PSC, syncs the same folder and repository.
    write(&devices.first.content, "one.md", "edited")?;
    devices.first(None).await?;
    devices.second(None).await?;
    // Even with the file gone from disk.
    fs::remove_file(devices.first.content.join(ROLES))?;
    devices.first(None).await?;
    devices.second(None).await?;

    assert_eq!(
        read(&devices.second.content, ROLES).as_deref(),
        Some("first")
    );
    assert_eq!(
        read(&devices.second.content, "one.md").as_deref(),
        Some("edited")
    );
    write(&devices.first.content, ROLES, "first")?;
    devices.first(Some(ROLES)).await?;
    devices.second(Some(ROLES)).await?;
    assert_eq!(
        read(&devices.second.content, ROLES).as_deref(),
        Some("first")
    );
    Ok(())
}

#[tokio::test]
async fn a_device_that_never_had_the_setting_leaves_the_file_shared() -> Result<(), Box<dyn Error>>
{
    let mut devices = Devices::new()?;
    write(&devices.first.content, ROLES, "first")?;
    devices.first(Some(ROLES)).await?;

    devices.second(None).await?;
    write(&devices.second.content, "six.md", "six")?;
    devices.second(None).await?;
    assert_eq!(read(&devices.second.content, ROLES), None);
    devices.second(Some(ROLES)).await?;

    assert_eq!(
        read(&devices.second.content, ROLES).as_deref(),
        Some("first")
    );
    devices.first(Some(ROLES)).await?;
    assert_eq!(
        read(&devices.first.content, ROLES).as_deref(),
        Some("first")
    );
    Ok(())
}

#[tokio::test]
async fn a_clash_keeps_both_versions_on_both_devices() -> Result<(), Box<dyn Error>> {
    let mut devices = Devices::sharing().await?;
    write(&devices.first.content, ROLES, "from the first")?;
    write(&devices.second.content, ROLES, "from the second")?;

    devices.first(Some(ROLES)).await?;
    devices.second(Some(ROLES)).await?;
    devices.first(Some(ROLES)).await?;

    let names = hidden(&devices.second.content)?;
    assert_eq!(names.len(), 2);
    assert_eq!(names, hidden(&devices.first.content)?);
    for root in [&devices.first.content, &devices.second.content] {
        assert_eq!(read(root, ROLES).as_deref(), Some("from the first"));
        let copy = read(root, &format!(".app/{}", names[0]));
        assert_eq!(copy.as_deref(), Some("from the second"));
    }
    Ok(())
}

#[tokio::test]
async fn the_path_must_match_in_case_too() -> Result<(), Box<dyn Error>> {
    let mut devices = Devices::sharing().await?;
    fs::remove_file(devices.second.content.join(ROLES))?;

    // The other spelling is another file, so nothing arrives and nothing is deleted.
    devices.second(Some(".app/Roles.json")).await?;
    assert_eq!(read(&devices.second.content, ROLES), None);
    devices.first(Some(ROLES)).await?;

    assert_eq!(
        read(&devices.first.content, ROLES).as_deref(),
        Some("first")
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_is_neither_sent_nor_taken_for_a_deletion() -> Result<(), Box<dyn Error>> {
    let mut devices = Devices::sharing().await?;
    let outside = devices.first.content.with_file_name("outside.json");
    fs::write(&outside, "private")?;
    fs::remove_file(devices.first.content.join(ROLES))?;
    std::os::unix::fs::symlink(&outside, devices.first.content.join(ROLES))?;

    devices.first(Some(ROLES)).await?;
    devices.second(Some(ROLES)).await?;

    assert_eq!(
        read(&devices.second.content, ROLES).as_deref(),
        Some("first")
    );
    Ok(())
}

#[tokio::test]
async fn a_path_that_leaves_the_folder_is_refused() -> Result<(), Box<dyn Error>> {
    let mut devices = Devices::new()?;
    for path in [
        "/etc/a.json",
        "../a.json",
        "a/../b.json",
        "a//b.json",
        "a\\b.json",
        ".json",
        "roles",
        "",
    ] {
        assert!(devices.first(Some(path)).await.is_err(), "{path}");
    }
    Ok(())
}
