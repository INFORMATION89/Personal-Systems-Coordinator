# B24 recovery and scale evidence

| Check | Workload and pass condition |
| --- | --- |
| Folder host restart | Kill a separate host process at two repeatable points, before its sync lease is granted and as it releases the lease after sync. Reopen the original device state. Verify the unpublished edit uploads once and the published edit needs no second upload. Both paths must retain the exact local bytes and one workspace copy. |
| SQLite durability | The state suite interrupts the process at eight journal and transaction boundaries. Reopened state must expose the last committed checkpoint and the expected recovery record. |
| Version 1 upgrade | Open a database created from the actual version 1 schema with a checkpoint, common base and staged deletion record. Verify the migration keeps all three, then stage, reopen and finish a conflict copy on the upgraded state. |
| Bounded folder soak | Reconcile 512 files, including 384 valid PNGs and 128 Markdown notes. Make eight note edits in each of four rounds. Compare every final file on both devices and in the workspace. A final sync must transfer or delete zero files. |
| Timed host kills | Interrupt a real folder sync 24 times at seeded delays after it starts. Compare each published file to its previous and current versions before recovery. Reopen the source and sync the second device. Both devices and the workspace must match all 32 updated notes after every restart. |

Run the suites from the checkout root.

```sh
cargo test --locked -p psc-ffi --test public_api
cargo test --locked -p psc-state
```

Run the opt-in timed stress test with a recorded seed.

```sh
PSC_CRASH_SEED=24 cargo test --locked -p psc-ffi --test public_api \
  folder_soak_recovers_from_timed_process_kills -- --ignored --nocapture
```

The seed repeats the delay schedule. Scheduling and I/O still determine
how far each run gets before termination. The report counts kills before
publishing, during partial publication, and after all updates appeared.

On macOS arm64, seeds 24, 1 and 73 passed all 72 recovery rounds. Of the
72 kills, 58 landed during partial publication and 14 before the first
update appeared. The fixed lease-release test covers termination after
a committed cycle.

The file counts describe the tested workload. Large-image throughput,
physical phone runs and live GitHub workloads need separate measurements.
