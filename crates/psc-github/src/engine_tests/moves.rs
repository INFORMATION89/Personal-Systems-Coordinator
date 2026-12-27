//! A note that moved is not a deleted note, and only that.

use std::error::Error;

use super::fixture_replay::InstallFault;
use super::*;

const OTHER_DEVICE: &str = "0b4a52a6-7e0b-4c0e-9d3c-3a1f6f6d9c11";

struct Pair {
    repository: Repository,
    network: Recorded,
    sender: CaseDevice,
    receiver: CaseDevice,
    _scratch: tempfile::TempDir,
}

/// Ask before removing more than one note, whatever share of the folder that is.
fn strict() -> Settings {
    Settings {
        mass_delete_count_threshold: 1,
        mass_delete_percent_threshold: 100,
        ..Settings::default()
    }
}

impl Pair {
    /// Two devices that both hold `notes`.
    async fn sharing(notes: &[(&str, &str)]) -> Result<Self, Box<dyn Error>> {
        let scratch = tempfile::tempdir()?;
        let mut pair = Self {
            repository: selected_with(10, 500_000)?,
            network: Recorded(Mutex::new(Replies::new(false, false))),
            sender: CaseDevice::new(scratch.path(), "sender", DEVICE)?,
            receiver: CaseDevice::new(scratch.path(), "receiver", OTHER_DEVICE)?,
            _scratch: scratch,
        };
        for (path, text) in notes {
            write(&pair.sender.content, path, text)?;
        }
        pair.send().await?;
        pair.receive(&strict()).await?;
        Ok(pair)
    }

    async fn send(&mut self) -> Result<(), Box<dyn Error>> {
        let lenient = Settings {
            mass_delete_count_threshold: 1_000,
            mass_delete_percent_threshold: 100,
            ..Settings::default()
        };
        self.sender
            .sync_with(&self.repository, &self.network, &lenient, &mut [])
            .await
    }

    async fn receive(&mut self, settings: &Settings) -> Result<(), Box<dyn Error>> {
        self.receiver
            .sync_with(&self.repository, &self.network, settings, &mut [])
            .await
    }

    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        let to = self.sender.content.join(to);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(self.sender.content.join(from), to)
    }

    fn delete(&self, path: &str) -> io::Result<()> {
        fs::remove_file(self.sender.content.join(path))
    }

    fn received(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.receiver.content.join(path)).ok()
    }

    fn approve(&mut self) -> Result<(), Box<dyn Error>> {
        let mut session = self.receiver.state.try_sync()?;
        let batch = session
            .pending_deletion_batch()?
            .ok_or_else(|| io::Error::other("batch"))?;
        session.confirm_pending_deletions(&batch)?;
        Ok(())
    }

    /// The paths the receiver put on its list of removed notes.
    fn listed(&self) -> String {
        fs::read_to_string(self.receiver.staging.join("listed")).unwrap_or_default()
    }

    /// The counts the receiver is asked to approve.
    async fn asked(&mut self) -> Result<String, Box<dyn Error>> {
        let error = self
            .receive(&strict())
            .await
            .err()
            .ok_or_else(|| io::Error::other("nothing was asked"))?
            .to_string();
        let counts = error
            .split_once("pending_deletions: ")
            .and_then(|(_, rest)| rest.split_once(", batch_id"))
            .ok_or_else(|| io::Error::other(error.clone()))?;
        Ok(counts.0.replace("total_files: ", "of "))
    }
}

fn write(root: &Path, path: &str, text: &str) -> io::Result<()> {
    let path = root.join(path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, text)
}

const NOTEBOOK: [(&str, &str); 6] = [
    ("book/one.md", "one"),
    ("book/two.md", "two"),
    ("book/three.md", "three"),
    ("keep/four.md", "four"),
    ("keep/five.md", "five"),
    ("keep/six.md", "six"),
];

#[tokio::test]
async fn a_renamed_notebook_arrives_without_asking() -> Result<(), Box<dyn Error>> {
    let mut pair = Pair::sharing(&NOTEBOOK).await?;
    for name in ["one", "two", "three"] {
        pair.rename(&format!("book/{name}.md"), &format!("renamed/{name}.md"))?;
    }
    pair.send().await?;

    pair.receive(&strict()).await?;

    for name in ["one", "two", "three"] {
        assert_eq!(pair.received(&format!("book/{name}.md")), None);
        assert_eq!(
            pair.received(&format!("renamed/{name}.md")).as_deref(),
            Some(name)
        );
    }
    // A moved note is not offered back as a removed one.
    assert_eq!(pair.listed(), "");
    Ok(())
}

#[tokio::test]
async fn deletions_hidden_among_moves_are_still_counted_and_nothing_is_touched()
-> Result<(), Box<dyn Error>> {
    let mut pair = Pair::sharing(&NOTEBOOK).await?;
    pair.rename("book/one.md", "renamed/one.md")?;
    // Moved and edited: the old text is gone, so this one counts.
    pair.rename("book/two.md", "renamed/two.md")?;
    write(&pair.sender.content, "renamed/two.md", "two, rewritten")?;
    pair.delete("keep/four.md")?;
    pair.send().await?;

    assert_eq!(pair.asked().await?, "2, of 7");

    for (path, text) in NOTEBOOK {
        assert_eq!(pair.received(path).as_deref(), Some(text));
    }
    assert_eq!(pair.received("renamed/one.md"), None);
    Ok(())
}

#[tokio::test]
async fn one_new_file_excuses_only_one_of_several_identical_removals() -> Result<(), Box<dyn Error>>
{
    let mut pair = Pair::sharing(&[
        ("a.md", "same"),
        ("b.md", "same"),
        ("c.md", "same"),
        ("d.md", "other"),
    ])
    .await?;
    pair.delete("a.md")?;
    pair.delete("b.md")?;
    pair.rename("c.md", "moved.md")?;
    pair.send().await?;

    assert_eq!(pair.asked().await?, "2, of 4");
    Ok(())
}

#[tokio::test]
async fn an_empty_note_never_stands_in_for_another() -> Result<(), Box<dyn Error>> {
    let mut pair = Pair::sharing(&[("a.md", ""), ("b.md", ""), ("c.md", "text")]).await?;
    pair.rename("a.md", "new-a.md")?;
    pair.rename("b.md", "new-b.md")?;
    pair.send().await?;

    assert_eq!(pair.asked().await?, "2, of 5");
    Ok(())
}

#[tokio::test]
async fn a_move_whose_new_file_was_deleted_again_is_a_deletion() -> Result<(), Box<dyn Error>> {
    let mut pair = Pair::sharing(&NOTEBOOK).await?;
    pair.rename("book/one.md", "renamed/one.md")?;
    pair.rename("book/two.md", "renamed/two.md")?;
    pair.send().await?;
    pair.delete("renamed/one.md")?;
    pair.delete("renamed/two.md")?;
    pair.send().await?;

    assert_eq!(pair.asked().await?, "2, of 6");
    Ok(())
}

#[tokio::test]
async fn an_approval_does_not_cover_a_move_that_became_a_deletion() -> Result<(), Box<dyn Error>> {
    let mut pair = Pair::sharing(&NOTEBOOK).await?;
    pair.delete("keep/four.md")?;
    pair.delete("keep/five.md")?;
    pair.rename("book/one.md", "renamed/one.md")?;
    pair.send().await?;
    assert_eq!(pair.asked().await?, "2, of 6");
    pair.approve()?;
    pair.delete("renamed/one.md")?;
    pair.send().await?;

    assert_eq!(pair.asked().await?, "3, of 6");
    assert_eq!(pair.received("book/one.md").as_deref(), Some("one"));
    Ok(())
}

#[tokio::test]
async fn the_old_note_stays_when_the_new_one_cannot_be_written() -> Result<(), Box<dyn Error>> {
    let mut pair = Pair::sharing(&NOTEBOOK).await?;
    pair.rename("book/one.md", "renamed/one.md")?;
    pair.rename("book/two.md", "renamed/two.md")?;
    pair.send().await?;
    // Someone saves a different file under the new name just before it is written.
    let mut faults = [InstallFault::guard(
        "renamed/one.md",
        Some(b"mine".to_vec()),
    )];
    let failed = pair
        .receiver
        .sync_with(&pair.repository, &pair.network, &strict(), &mut faults)
        .await;

    assert!(failed.is_err());
    assert_eq!(pair.received("book/one.md").as_deref(), Some("one"));
    assert_eq!(pair.received("renamed/one.md").as_deref(), Some("mine"));

    // The next sync decides again. A stopped sync leaves files already in place,
    // so those old names now count as deletions and are asked about.
    assert_eq!(pair.asked().await?, "2, of 7");
    pair.approve()?;
    pair.receive(&strict()).await?;
    assert_eq!(pair.received("book/one.md"), None);
    assert_eq!(pair.received("renamed/two.md").as_deref(), Some("two"));
    assert_eq!(pair.received("renamed/one.md").as_deref(), Some("mine"));
    Ok(())
}

/// Another device renames a note in a way this one's disk cannot tell apart.
async fn renamed_to_the_same_name_here(old: &str, new: &str) -> Result<(), Box<dyn Error>> {
    let mut notes = NOTEBOOK.to_vec();
    notes.push((old, "kept"));
    let mut pair = Pair::sharing(&notes).await?;
    // Two sends, because the sender's own disk may not tell the names apart either.
    pair.delete(old)?;
    pair.send().await?;
    write(&pair.sender.content, new, "kept")?;
    pair.send().await?;
    pair.receiver.disk = Disk::FoldsNames;
    let ask_first = Settings {
        mass_delete_count_threshold: 0,
        ..strict()
    };

    let first = pair.receive(&ask_first).await;

    assert_eq!(pair.received(old).as_deref(), Some("kept"), "{first:?}");
    // From now on it is a deletion like any other, and waits for approval.
    assert!(pair.receive(&ask_first).await.is_err());
    assert_eq!(pair.received(old).as_deref(), Some("kept"));
    Ok(())
}

#[tokio::test]
async fn a_change_of_capitals_never_removes_the_note_it_cannot_replace()
-> Result<(), Box<dyn Error>> {
    renamed_to_the_same_name_here("one.md", "One.md").await
}

#[tokio::test]
async fn a_change_of_accent_encoding_never_removes_the_note_it_cannot_replace()
-> Result<(), Box<dyn Error>> {
    renamed_to_the_same_name_here("caf\u{e9}.md", "cafe\u{301}.md").await
}

#[tokio::test]
async fn an_interrupted_move_does_not_remove_the_note_once_the_new_one_is_gone()
-> Result<(), Box<dyn Error>> {
    let mut pair = Pair::sharing(&NOTEBOOK).await?;
    pair.rename("book/one.md", "renamed/one.md")?;
    pair.send().await?;
    pair.receiver.disk = Disk::StopsBeforeStaging;
    assert!(pair.receive(&strict()).await.is_err());
    pair.receiver.disk = Disk::Ordinary;
    pair.delete("renamed/one.md")?;
    pair.send().await?;
    fs::remove_file(pair.receiver.content.join("renamed/one.md"))?;
    let ask_first = Settings {
        mass_delete_count_threshold: 0,
        ..strict()
    };

    let next = pair.receive(&ask_first).await;

    assert!(next.is_err(), "nothing was asked");
    assert_eq!(pair.received("book/one.md").as_deref(), Some("one"));
    pair.approve()?;
    pair.receive(&ask_first).await?;
    assert_eq!(pair.received("book/one.md"), None);
    assert_eq!(pair.listed(), "book/one.md\n");
    Ok(())
}
