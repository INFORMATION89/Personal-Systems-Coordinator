//! Scanner behavior with synthetic files and property tests for rename matching.

use std::fs;
use std::time::{Duration, UNIX_EPOCH};

use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use tempfile::tempdir;

use super::*;

#[test]
fn scans_allowed_files_with_portable_paths_and_configured_ignore_globs()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempdir()?;
    fs::create_dir(root.path().join("notes"))?;
    fs::create_dir(root.path().join("scratch.tmp"))?;
    fs::write(root.path().join("notes/Note.MD"), b"base")?;
    fs::write(root.path().join("notes/~$write.md"), b"ignored")?;
    fs::write(root.path().join("scratch.tmp/inner.md"), b"ignored")?;
    fs::write(root.path().join("other.bin"), b"unsupported")?;

    let previous = BTreeMap::from([("scratch.tmp/old.md".into(), entry("other"))]);
    let result = scan_local(root.path(), &previous, &Settings::default())?;
    assert_eq!(result.added, ["notes/Note.MD"]);
    assert_eq!(result.unsupported, ["other.bin"]);
    assert_eq!(result.deferred, ["scratch.tmp/old.md"]);
    assert!(result.missing.is_empty());
    assert_eq!(
        result.index["notes/Note.MD"].content_hash,
        "sha256:cae662172fd450bb0cd710a769079c05bfc5d8e35efa6576edc7d0377afdd4a2",
    );
    Ok(())
}

#[test]
fn reuses_a_hash_only_when_size_and_mtime_match() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempdir()?;
    let path = root.path().join("note.md");
    fs::write(&path, b"base")?;
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(UNIX_EPOCH + Duration::from_secs(10_000))?;
    let settings = Settings::default();
    let original = scan_local(root.path(), &BTreeMap::new(), &settings)?;

    let unchanged = scan_local(root.path(), &original.index, &settings)?;
    assert_eq!(unchanged.index, original.index);
    assert!(unchanged.added.is_empty() && unchanged.modified.is_empty());

    fs::write(&path, b"edit")?;
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(UNIX_EPOCH + Duration::from_secs(10_001))?;
    let edit = scan_local(root.path(), &original.index, &settings)?;
    assert_eq!(edit.modified, ["note.md"]);
    assert_eq!(
        edit.index["note.md"].size_bytes,
        original.index["note.md"].size_bytes
    );
    assert_ne!(
        edit.index["note.md"].content_hash,
        original.index["note.md"].content_hash
    );

    fs::write(&path, b"longer edit")?;
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(UNIX_EPOCH + Duration::from_secs(10_001))?;
    let longer_edit = scan_local(root.path(), &edit.index, &settings)?;
    assert_eq!(longer_edit.modified, ["note.md"]);
    assert_ne!(
        longer_edit.index["note.md"].content_hash,
        edit.index["note.md"].content_hash
    );
    Ok(())
}

#[test]
fn reports_real_rename_as_a_hint_and_respects_configuration_changes()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempdir()?;
    let path = root.path().join("old.md");
    fs::write(&path, b"base")?;
    let settings = Settings::default();
    let original = scan_local(root.path(), &BTreeMap::new(), &settings)?;
    fs::rename(&path, root.path().join("new.md"))?;
    let renamed = scan_local(root.path(), &original.index, &settings)?;
    assert_eq!(renamed.missing, ["old.md"]);
    assert_eq!(renamed.added, ["new.md"]);
    assert_eq!(
        renamed.renames,
        [RenameCandidate {
            from: "old.md".into(),
            to: "new.md".into()
        }]
    );

    let restricted = Settings {
        allowed_extensions: vec![".json".into()],
        ..settings
    };
    let excluded = scan_local(root.path(), &renamed.index, &restricted)?;
    assert_eq!(excluded.deferred, ["new.md"]);
    assert!(excluded.missing.is_empty());
    Ok(())
}

#[cfg(unix)]
#[test]
fn skips_linked_directories_and_files_without_marking_their_prior_contents_missing()
-> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::symlink;

    let root = tempdir()?;
    let external = tempdir()?;
    fs::write(external.path().join("outside.md"), b"outside")?;
    symlink(external.path(), root.path().join("linked"))?;
    symlink(
        external.path().join("outside.md"),
        root.path().join("link.md"),
    )?;

    let previous = BTreeMap::from([
        ("linked/old.md".into(), entry("prior")),
        ("link.md".into(), entry("prior")),
    ]);
    let result = scan_local(root.path(), &previous, &Settings::default())?;
    assert!(result.index.is_empty() && result.missing.is_empty());
    assert_eq!(result.deferred, ["link.md", "linked/old.md"]);
    assert_eq!(result.skipped_entries, 2);
    Ok(())
}

#[test]
fn invalid_globs_and_unavailable_roots_produce_no_scan() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempdir()?;
    let previous = BTreeMap::from([("note.md".into(), entry("prior"))]);
    assert_eq!(
        scan_local(
            &root.path().join("missing"),
            &previous,
            &Settings::default()
        ),
        Err(ScanError::Storage),
    );
    let bad_config = Settings {
        ignored_names: vec!["[".into()],
        ..Settings::default()
    };
    assert_eq!(
        scan_local(root.path(), &previous, &bad_config),
        Err(ScanError::InvalidConfig("ignored_names")),
    );
    Ok(())
}

fn entry(hash: &str) -> IndexEntry {
    IndexEntry {
        size_bytes: 4,
        modified_at_ns: 0,
        content_hash: hash.into(),
    }
}

fn generated_index(prefix: &str, hashes: &[u8]) -> BTreeMap<String, IndexEntry> {
    hashes
        .iter()
        .enumerate()
        .map(|(position, hash)| (format!("{prefix}-{position}.md"), entry(&hash.to_string())))
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig {
        rng_seed: RngSeed::Fixed(0x425343414e),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn renames_only_pair_unique_equal_hashes(
        removed in prop::collection::vec(0_u8..5, 0..12),
        added in prop::collection::vec(0_u8..5, 0..12),
    ) {
        let previous = generated_index("old", &removed);
        let current = generated_index("new", &added);
        let removed_paths = previous.keys().cloned().collect::<Vec<_>>();
        let added_paths = current.keys().cloned().collect::<Vec<_>>();
        let pairs = rename_candidates(&added_paths, &removed_paths, &current, &previous);

        let uniquely_paired_hashes = (0..5).filter(|hash| {
            removed.iter().filter(|value| *value == hash).count() == 1
                && added.iter().filter(|value| *value == hash).count() == 1
        }).count();
        prop_assert_eq!(pairs.len(), uniquely_paired_hashes);
        let mut observed_hashes = BTreeSet::new();
        for pair in &pairs {
            let old_hash = &previous[&pair.from].content_hash;
            let new_hash = &current[&pair.to].content_hash;
            prop_assert_eq!(old_hash, new_hash);
            prop_assert!(observed_hashes.insert(old_hash));
            prop_assert_eq!(previous.values().filter(|value| &value.content_hash == old_hash).count(), 1);
            prop_assert_eq!(current.values().filter(|value| &value.content_hash == old_hash).count(), 1);
        }
    }
}

/// Create a directory junction (no elevation needed); skip the check if `mklink` is unavailable.
#[cfg(windows)]
fn junction(link: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    let status = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .stdout(std::process::Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other("mklink /J failed"))
    }
}

#[cfg(windows)]
#[test]
fn windows_skips_junctions_and_symlinks_without_marking_their_prior_contents_missing()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempdir()?;
    let external = tempdir()?;
    fs::write(external.path().join("outside.md"), b"outside")?;
    junction(&root.path().join("junction"), external.path())?;
    let mut previous = BTreeMap::from([("junction/old.md".into(), entry("prior"))]);
    let mut skipped = 1;
    // File symlinks need Developer Mode or elevation; check them when allowed.
    if std::os::windows::fs::symlink_file(
        external.path().join("outside.md"),
        root.path().join("link.md"),
    )
    .is_ok()
    {
        previous.insert("link.md".into(), entry("prior"));
        skipped += 1;
    }
    let result = scan_local(root.path(), &previous, &Settings::default())?;
    assert!(result.index.is_empty(), "{:?}", result.index);
    assert!(result.missing.is_empty());
    assert_eq!(result.skipped_entries, skipped);
    assert!(result.deferred.contains(&"junction/old.md".to_owned()));
    // The reparse point is also refused when addressed directly.
    assert!(index_local_path(root.path(), "junction/outside.md", &Settings::default()).is_err());
    Ok(())
}
