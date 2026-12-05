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

`PSC_CRASH_NOTES` (default 32) and `PSC_CRASH_ROUNDS` (default 24) size the
run, so longer and larger soaks need no code change:

```sh
PSC_CRASH_SEED=7 PSC_CRASH_NOTES=128 PSC_CRASH_ROUNDS=40 cargo test --locked \
  --release -p psc-ffi --test public_api \
  folder_soak_recovers_from_timed_process_kills -- --ignored --nocapture
```

On Linux x86-64 (container, release build, 2026-12-05) all rounds passed with
no torn or lost file: seeds 7 and 11 at 128 notes and 40 rounds (80 kills, 76
during partial publication, 4 before the first update), and seed 3 at 512 notes
and 20 rounds (14 during partial publication, 6 before). Kills landing after all
updates appeared were absent at these sizes; the 32-note default still reaches
that case.

## Folder sync timing

An opt-in test measures the engine on a local disk through the public API, with
no network. It uses 512 small Markdown notes, then one edited note, then one
20 MiB incompressible file, with a writer and a reader device.

```sh
cargo test --locked --release -p psc-ffi --test public_api \
  folder_sync_timing_report -- --ignored --nocapture
```

The test asserts that the large file arrives byte for byte and that no sync
reports an error. It sets no time limits, because timing varies by machine.

Measured 2026-12-05 in a Linux cloud container (release build, one run):

| Step | Time |
| --- | --- |
| 512 notes, first upload | 482 ms |
| 512 notes, first download | 376 ms |
| 512 notes, nothing changed | 11 ms |
| One note edited, upload | 12 ms |
| One note edited, download | 13 ms |
| 20 MiB image, upload | 78 ms |
| 20 MiB image, download | 99 ms |

These numbers cover scanning, hashing, the state database and folder writes
only. Network sync, a phone's storage and battery cost, and GitHub request
volume need the separate measurements below.

The file counts describe the tested workload. Large-image throughput,
physical phone runs and live GitHub workloads need separate measurements.
