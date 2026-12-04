# B14 GitHub verification

The offline replay runs the real GitHub adapter against synthetic REST replies.
It now covers 48 shared scenarios. A targeted interruption before GitHub creates
the tree verifies that the retry publishes the staged conflict copy only once.
The snapshot tests verify that duplicate tree entries and incomplete subtrees
cannot become a usable snapshot.

## Known replay gap

The shared conflict-name collision scenario expects exactly one preserved local
copy and the winning writer's file. A simulated external write after an
interrupted GitHub tree submission preserved both versions, but the next sync
published an extra copy from the abandoned local candidate. The original
scenario remains outside the GitHub replay until batch recovery can distinguish
an abandoned candidate from a later user edit. The adapter also has no
provider-issued listing cursor. The folder deletion-journal scenarios stay with
the folder route, where the deletion and its record cannot be published as one
Git commit.

## Dedicated live workspace

Use the owner-provided private GitHub test repository and the GitHub test App
from the [test-resource guide](agent-guides/TEST_RESOURCES_FOR_OWNER.md). Use
synthetic notes on a dedicated branch, with separate local state for two
devices. Keep the App registration, tokens and authorization codes out of the
repository and the test report.

1. Connect with GitHub App device sign-in. Verify that a private repository with
   write access is accepted and that unavailable credentials are reported
   without including provider payloads. On an empty test repository, initialize
   simultaneously from two disposable device states and verify both observe the
   same workspace ID.
2. Sync a nested note from one device and fetch it from the other. Remove it
   from the first device, confirm the deletion if required, and sync again.
   Verify that the source path and its tombstone change in one commit and that
   the second device applies the deletion only after it observes the record.
3. Edit the same note on both devices. Sync in sequence and verify that both
   versions survive. Compare the recorded base and remote branch tip after
   publishing and after a retry.
4. Revoke the test App authorization and verify that the host prompts for sign-in
   again. Record or compare only redacted error codes. Keep secondary-throttling
   behavior in the synthetic tests unless GitHub returns it during ordinary test
   use. Do not generate traffic to force a throttle.

Record platform, branch commit IDs, scenario outcomes and synthetic file counts.
Leave the original B14 acceptance item open until the dedicated live checks run.
