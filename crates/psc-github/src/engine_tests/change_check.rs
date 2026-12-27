//! A change check must say "changed" until everything that can arrive has arrived.

use std::error::Error;

use psc_state::StateInspection;

use super::fixture_replay::InstallFault;
use super::*;

const OTHER: &str = "Sample/other.md";

struct Fixture {
    scratch: tempfile::TempDir,
    repository: Repository,
    network: Recorded,
    watch: BranchWatch,
}

impl Fixture {
    fn new() -> Result<Self, Box<dyn Error>> {
        Ok(Self {
            scratch: tempfile::tempdir()?,
            repository: selected_with(10, 500_000)?,
            network: Recorded(Mutex::new(Replies::new(false, true))),
            watch: BranchWatch::default(),
        })
    }

    fn device(&self) -> Result<CaseDevice, Box<dyn Error>> {
        CaseDevice::new(self.scratch.path(), "device", DEVICE)
    }

    fn replies(&self) -> Result<std::sync::MutexGuard<'_, Replies>, Box<dyn Error>> {
        Ok(self
            .network
            .0
            .lock()
            .map_err(|_| io::Error::other("recorded state lock"))?)
    }

    /// What an open app does on each tick.
    async fn sync_if_changed(
        &mut self,
        device: &mut CaseDevice,
        watch: &mut BranchWatch,
    ) -> Result<bool, Box<dyn Error>> {
        std::mem::swap(&mut self.watch, watch);
        let changed = self.changed(device).await;
        std::mem::swap(&mut self.watch, watch);
        let changed = changed?;
        if changed {
            device.sync(&self.repository, &self.network).await?;
        }
        Ok(changed)
    }

    async fn changed(&mut self, device: &CaseDevice) -> Result<bool, Box<dyn Error>> {
        let synced = StateInspection::open(&device.database)?.checkpoint()?;
        let answer = self
            .repository
            .tip_if_changed(&self.network, self.watch.etag())
            .await?;
        Ok(self.watch.moved(answer, synced.as_deref())?)
    }
}

#[tokio::test]
async fn a_synced_device_learns_that_nothing_moved_with_one_request_and_no_writes()
-> Result<(), Box<dyn Error>> {
    let mut fixture = Fixture::new()?;
    let mut device = fixture.device()?;
    assert!(fixture.changed(&device).await?, "never synced");
    device.sync(&fixture.repository, &fixture.network).await?;
    let before = {
        let replies = fixture.replies()?;
        (replies.commits, replies.ref_updates, replies.uploaded_blobs)
    };

    assert!(!fixture.changed(&device).await?);
    assert!(!fixture.changed(&device).await?);

    let replies = fixture.replies()?;
    assert_eq!(replies.tip_requests, 3);
    assert_eq!(replies.unmodified_tips, 1);
    assert_eq!(
        before,
        (replies.commits, replies.ref_updates, replies.uploaded_blobs)
    );
    Ok(())
}

#[tokio::test]
async fn another_devices_commit_is_a_change_until_it_is_synced() -> Result<(), Box<dyn Error>> {
    let mut fixture = Fixture::new()?;
    let mut device = fixture.device()?;
    device.sync(&fixture.repository, &fixture.network).await?;
    assert!(!fixture.changed(&device).await?);

    fixture
        .replies()?
        .outside_write(OTHER.into(), b"elsewhere".to_vec());
    assert!(fixture.changed(&device).await?);

    device.sync(&fixture.repository, &fixture.network).await?;
    assert!(!fixture.changed(&device).await?);
    Ok(())
}

#[tokio::test]
async fn a_commit_that_lands_while_this_device_syncs_is_a_change() -> Result<(), Box<dyn Error>> {
    for has_local_edit in [false, true] {
        let mut fixture = Fixture::new()?;
        let mut device = fixture.device()?;
        device.sync(&fixture.repository, &fixture.network).await?;
        if has_local_edit {
            fs::write(device.content.join("mine.md"), b"local")?;
        }
        fixture.replies()?.commit_after_listing = Some((OTHER.into(), b"meanwhile".to_vec()));

        // The branch moved under the sync, so it does not record a new checkpoint.
        assert!(
            device
                .sync(&fixture.repository, &fixture.network)
                .await
                .is_err()
        );

        assert!(fixture.changed(&device).await?);
    }
    Ok(())
}

#[tokio::test]
async fn a_file_that_changed_during_the_sync_keeps_the_next_check_asking()
-> Result<(), Box<dyn Error>> {
    let mut fixture = Fixture::new()?;
    let mut device = fixture.device()?;
    device.sync(&fixture.repository, &fixture.network).await?;
    fixture
        .replies()?
        .outside_write(PROVIDER_NOTE.into(), b"newer note".to_vec());

    let mut busy = [InstallFault::guard(NOTE, None)];
    device
        .sync_with(
            &fixture.repository,
            &fixture.network,
            &Settings::default(),
            &mut busy,
        )
        .await?;

    assert!(fixture.changed(&device).await?);
    device.sync(&fixture.repository, &fixture.network).await?;
    device.sync(&fixture.repository, &fixture.network).await?;
    assert!(!fixture.changed(&device).await?);
    Ok(())
}

#[tokio::test]
async fn files_that_can_never_apply_here_do_not_keep_the_next_check_asking()
-> Result<(), Box<dyn Error>> {
    let mut fixture = Fixture::new()?;
    let mut device = fixture.device()?;
    {
        let mut replies = fixture.replies()?;
        replies.outside_write("Sample/tool.exe".into(), b"program".to_vec());
        replies.outside_write("Sample/bad:name?.md".into(), b"unusable".to_vec());
    }
    fs::write(device.content.join("local.exe"), b"local program")?;

    device.sync(&fixture.repository, &fixture.network).await?;

    assert!(!fixture.changed(&device).await?);
    Ok(())
}

#[tokio::test]
async fn an_oversized_file_stops_asking_until_the_branch_moves() -> Result<(), Box<dyn Error>> {
    let mut fixture = Fixture::new()?;
    let mut device = fixture.device()?;
    device.sync(&fixture.repository, &fixture.network).await?;
    let small = Settings {
        max_file_size_bytes: 8,
        ..Settings::default()
    };
    fixture
        .replies()?
        .outside_write(OTHER.into(), b"far too large for this device".to_vec());

    let failure = device
        .sync_with(&fixture.repository, &fixture.network, &small, &mut [])
        .await;
    assert!(failure.is_err());
    assert!(
        fixture.changed(&device).await?,
        "the host has not been told yet"
    );

    // The host records the tip that the failed sync listed.
    let listed = fixture.replies()?.tip.clone();
    fixture.watch.set_stuck(Some(listed));
    assert!(!fixture.changed(&device).await?);

    fixture
        .replies()?
        .outside_write("Sample/third.md".into(), b"new".to_vec());
    assert!(fixture.changed(&device).await?);
    Ok(())
}

#[tokio::test]
async fn two_devices_stop_asking_each_other_to_sync() -> Result<(), Box<dyn Error>> {
    let mut fixture = Fixture::new()?;
    let mut first = fixture.device()?;
    let mut second = CaseDevice::new(
        fixture.scratch.path(),
        "second",
        "0b4a52a6-7e0b-4c0e-9d3c-3a1f6f6d9c11",
    )?;
    first.sync(&fixture.repository, &fixture.network).await?;
    second.sync(&fixture.repository, &fixture.network).await?;
    fs::write(first.content.join("shared.md"), b"one edit")?;
    first.sync(&fixture.repository, &fixture.network).await?;

    let mut watches = [BranchWatch::default(), BranchWatch::default()];
    let mut devices = [first, second];
    let mut syncs = 0;
    for turn in 0..10 {
        let (device, watch) = (&mut devices[turn % 2], &mut watches[turn % 2]);
        syncs += usize::from(fixture.sync_if_changed(device, watch).await?);
    }
    let commits = fixture.replies()?.commits;

    for (device, watch) in devices.iter_mut().zip(&mut watches) {
        assert!(!fixture.sync_if_changed(device, watch).await?);
    }
    assert!(syncs <= 4, "{syncs} syncs for one edit");
    assert_eq!(commits, fixture.replies()?.commits);
    Ok(())
}
