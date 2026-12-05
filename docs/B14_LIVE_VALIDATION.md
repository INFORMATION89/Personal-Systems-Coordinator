# B14 GitHub verification

The offline replay runs the real GitHub adapter against synthetic REST replies.
It now covers 49 shared scenarios. An interruption before GitHub creates the tree
verifies that the retry publishes the staged conflict copy only once, including
when another writer takes the original candidate name.
The snapshot tests verify that duplicate tree entries and incomplete subtrees
cannot become a usable snapshot.

## Route-specific replay scope

When a competing writer takes the first conflict name after a batch interruption,
the retry restores the competing version under a local byte guard and publishes
the staged edit at another name. Both versions survive without an extra copy.

The replay runs 49 of the 58 shared scenarios. The test lists the other nine and
fails if that list changes. Four folder deletion-journal scenarios belong to the
folder route. `lost_cursor_full_reconcile` does not apply because GitHub issues
no listing cursor. `duplicate_listing` and `partial_listing_keeps_local` are
covered by the snapshot tests, and `create_race_matching_bytes` and
`stale_upload_conflict` by the adapter tests for a concurrent winner and for
stale branch and file guards.

The GitHub adapter has no provider-issued listing cursor. Folder deletion-journal
scenarios stay with the folder route, where the deletion and its record cannot
be published as one Git commit.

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
4. Publish a first sync of at least 150 small synthetic notes and one non-text file. Verify that GitHub stores each note byte-for-byte, including CRLF line endings and a leading byte-order mark, and that the sync needed few write requests. A refused sync with `incomplete` means a stored blob differed from the local hash. Report the case and set `github_inline_content_max_bytes` to 0 while it is investigated.
5. Revoke the test App authorization and verify that the host prompts for sign-in
   again. Record or compare only redacted error codes. Keep secondary-throttling
   behavior in the synthetic tests unless GitHub returns it during ordinary test
   use. Do not generate traffic to force a throttle.

Record platform, branch commit IDs, scenario outcomes and synthetic file counts.
Leave the original B14 acceptance item open until the dedicated live checks run.
