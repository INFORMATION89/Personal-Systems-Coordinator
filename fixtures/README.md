# PSC offline sync scenarios

These offline scenarios record expected sync behavior. Validate them with `python3 tools/check_fixtures.py` after installing `ci/fixture-requirements.txt` in a virtual environment. The checker validates JSON Schema Draft 2020-12, date-time and UUID formats, and consistency of fixture IDs, device references, error expectations, and equal-revision hashes. The checker validates fixture data. Run `cargo run --locked -p psc-testkit -- fixtures` from the workspace root on Linux or macOS. The runner executes the full offline scenario suite (B5–B9) against in-memory files and a scratch SQLite database. It checks file contents, attempted writes, common bases, and checkpoints as specified by each case.

B10 also checks real temporary folders. Run `cargo test --locked -p psc-folder` for the storage guards and `cargo test --locked -p psc-testkit --test folder_cycle` for multi-device sync, conflict copies, interrupted removal recovery, and unavailable paths. Run `cargo test --locked -p psc-testkit --lib replays_the_fixture_corpus_on_real_folders` for the full 61-scenario replay against the folder adapter. The replay keeps the fixture clock, simulated device files and fault injection, and checks the actual remote folder, metadata and tombstones. On interruption it reopens both the folder adapter and the SQLite database. The two rename scenarios verify staged deletion and a separate upload. One checks that the default deletion guard requires approval, and the other checks that a retry does not duplicate the upload or deletion. These tests control every writer in their temporary directories.

| Requirement | Scenarios |
| --- | --- |
| All nine rows of the three-way comparison | `row_1_unchanged` through `row_9_edit_beats_remote_delete` |
| B5 first-time upload and download | `create_local_upload`, `create_remote_download` |
| B5 competing first upload and interrupted download install | `create_race_matching_bytes`, `download_interrupted_before_install` |
| B5 configured byte ceiling preserves both files and progress | `oversized_upload`, `oversized_download` |
| Conflict naming, collision safety and convergence after interruption | `row_5_conflict_converges`, `conflict_copy_upload_interrupted`, `conflict_copy_checkpoint_interrupted`, `conflict_copy_name_taken_on_retry` |
| Editing a newly published conflict copy before and after checkpoint recovery | `conflict_copy_immediate_edit`, `conflict_copy_edit_after_interrupted_checkpoint` |
| Reserved characters in conflict filename labels | `conflict_copy_escapes_device_label` |
| Rejected conditional write and reclassification | `stale_upload_conflict` |
| A guarded download conflict persists through retry while other files sync | `local_edit_during_download`, `conflict_copy_staged_until_guard_available` |
| Destination races and interrupted folder deletion | `folder_delete_staging_race`, `folder_delete_recovery`, `folder_delete_recreated`, `folder_delete_recreated_same_bytes` |
| A second deletion after an unchanged restore | `delete_restore_delete` |
| Explicit deletion and complete or partial listings without a tombstone | `row_7_tombstone`, `missing_without_tombstone`, `partial_listing_keeps_local`, `incoming_delete_checkpoint_interrupted` |
| An edit survives a removal without a tombstone; a slightly older tombstone still applies | `edit_without_tombstone_uploads`, `tombstone_older_than_last_sync` |
| Tombstone expiry and safe stale-device reconcile | `expired_tombstone_resurrects` |
| Mass deletion percentage and count triggers; explicit confirmation | `guard_percentage_*`, `guard_count_*`, `guard_batch_changed_after_confirmation` |
| Newer format rejected and unknown metadata preserved | `newer_format_refuses_writes`, `newer_registry_refuses_writes`, `newer_device_refuses_writes`, `metadata_update_preserves_unknown_fields` |
| Same-cycle rename uses a move; route mismatch is refused | `rename_uses_move`, `rename_checkpoint_interrupted`, `route_mismatch` |
| Crash, retry, duplicate delivery and lost cursor | `crash_before_checkpoint`, `crash_recovery`, `duplicate_listing`, `lost_cursor_full_reconcile` |
| Reports, host cancellation, and exhausted time budgets | `sync_report_progress`, `cancel_before_sync`, `zero_sync_budget` |
| Offline, revoked sign-in and access, throttling, 503, quota and cancellation | `fault_*` |

Fixtures use synthetic text, fixed IDs and a fake clock. Error fixtures disable retries so a single injected fault can reach the asserted result. Paths in the expected file maps are exact when a map is provided. Omitted assertion fields are unconstrained.

The checker uses [jsonschema 4.26.0](https://pypi.org/project/jsonschema/4.26.0/), MIT, maintained by the Python JSON Schema project and distributed as a 90.6 kB platform-independent wheel for Python 3.10+. Its pinned transitive packages in the requirements file report MIT licenses. These dependencies are for fixture validation only, outside the PSC runtime.

## GitHub adapter replay

Run `cargo test --locked -p psc-github replays_shared -- --nocapture` to replay 52 shared scenarios, including 18 with injected faults. The engine uses the real GitHub adapter, synthetic REST responses and temporary local folders. It checks exact file maps, any specified common bases and metadata, deletion records, conflict paths, report fields and the durable commit used for each successful checkpoint. The GitHub adapter also has focused tests for a competing branch update and interrupted batch recovery. The replay checks errors during branch observation or publication, cancellation, local install failures, and interruption before saving the local checkpoint or creating the remote tree. The remaining nine cases include route-specific listing and cursor behavior, write races, and folder deletion journals. See the [B14 validation plan](../docs/B14_LIVE_VALIDATION.md) for the conflict-name retry behavior and the live checks.
