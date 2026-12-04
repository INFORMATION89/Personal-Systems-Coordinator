# B24 recovery and scale evidence

| Check | Workload and pass condition |
| --- | --- |
| Folder host restart | Kill a separate host process at two repeatable points, before its sync lease is granted and as it releases the lease after sync. Reopen the original device state. Verify the unpublished edit uploads once and the published edit needs no second upload. Both paths must retain the exact local bytes and one workspace copy. |
| SQLite durability | The state suite interrupts the process at eight journal and transaction boundaries. Reopened state must expose the last committed checkpoint and the expected recovery record. |
| Version 1 upgrade | Open a database created from the actual version 1 schema with a checkpoint, common base and staged deletion record. Verify the migration keeps all three, then stage, reopen and finish a conflict copy on the upgraded state. |
| Bounded folder soak | Reconcile 512 files, including 384 valid PNGs and 128 Markdown notes. Make eight note edits in each of four rounds. Compare every final file on both devices and in the workspace. A final sync must transfer or delete zero files. |

Run the suites from the checkout root.

```sh
cargo test --locked -p psc-ffi --test public_api
cargo test --locked -p psc-state
```

The scale figure is the automated workload, not a product limit. The host
crash tests use fixed synchronization points so failures can be reproduced.
Long randomized interruption runs, large-image throughput, physical phone
runs and live GitHub workloads need separate measurements.
