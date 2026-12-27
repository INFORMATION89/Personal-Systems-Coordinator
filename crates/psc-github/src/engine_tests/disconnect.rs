//! A delete that was not sent yet survives a disconnect and reconnect (sync contract 9.10).

use std::error::Error;

use super::*;

const NOTES: [&str; 6] = ["a.md", "b.md", "c.md", "d.md", "e.md", "f.md"];
const DELETED: &str = "a.md";

#[tokio::test]
async fn an_unsent_delete_stays_deleted_after_a_busy_sync_and_a_reconnect()
-> Result<(), Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let repository = selected_with(10, 500_000)?;
    let network = Recorded(Mutex::new(Replies::new(false, false)));
    let mut device = CaseDevice::new(scratch.path(), "device", DEVICE)?;
    for name in NOTES {
        fs::write(device.content.join(name), name)?;
    }
    device.sync(&repository, &network).await?;

    fs::remove_file(device.content.join(DELETED))?;
    network
        .0
        .lock()
        .map_err(|_| io::Error::other("recorded state lock"))?
        .commit_after_listing = Some(("Sample/other.md".into(), b"meanwhile".to_vec()));
    assert!(device.sync(&repository, &network).await.is_err());

    device.state.try_sync()?.disconnect_route()?;
    device.state.try_sync()?.bind_route("github")?;
    device.sync(&repository, &network).await?;

    assert!(!device.content.join(DELETED).exists());
    assert_eq!(fs::read(device.content.join("other.md"))?, b"meanwhile");
    let replies = network
        .0
        .lock()
        .map_err(|_| io::Error::other("recorded state lock"))?;
    assert!(!replies.files.contains_key("Sample/a.md"));
    assert!(replies.files.contains_key("Sample/other.md"));
    Ok(())
}
