# Continue PSC

Updated 2026-12-01. The owner approved [Design Freeze](docs/DECISIONS.md) on 2026-11-30, and PSC is in Phase B. Use the [task board](docs/TASK_BOARD.md) for assignments and the [implementation plan](docs/IMPLEMENTATION_PLAN.md#b2-sync-engine) for prerequisites.

## Where work stands

- **B0–B3, merged.** The Rust workspace and automated checks are in [PR #21](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/21), the offline scenario runner and in-memory storage are in [PR #24](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/24), the core configuration and file models are in [PR #22](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/22), and device-local SQLite state is in [PR #25](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/25).
- **B4, in review.** [PR #26](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/26) adds the local file scanner and same-cycle rename detection. The [Ubuntu and macOS workspace checks](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/46570832099) passed. The PR also updates the board to reflect the B1 and B3 merges.

## Resume here

1. Check the review and merge status of B4 in PR #26.
2. Once B4 merges, mark it done and make B5 ready on the task board. B5 depends on B1 and B4.
3. Build and verify the basic sync cycle against in-memory storage. B5 covers creating, updating and downloading files, with conditional writes and durable checkpoints. The [sync cycle design](docs/ARCHITECTURE.md#52-sync-cycle) and [offline scenarios](fixtures/README.md) define the expected behavior.

## Phase A evidence

- **A2, complete:** [PR #10](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/10) merged. Swift, Kotlin/JVM, and C# passed the standalone Rust binding checks. The [milestone documentation](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/11) is a separate PR.
- **A4, complete:** [PR #12](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/12) records the live GitHub experiment. Device sign-in worked; direct bootstrap on a non-default branch succeeded; two files landed in one commit; and a stale update returned HTTP 422 without replacing the winner. Compare reported 300 of 301 paths, while a complete tree read found all 301. One immediate read matched with and without `no-cache`.
- **A4 size check:** The owner-run Mac probe returned HTTP 201 with a blob SHA for the small Base64 control, 10 MB, and 30 MB. The 60 MB request returned HTTP 422 without a SHA. [PR #13](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/13) records the results.
- **A1/A5, complete:** [A1](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/14) verified same-project desktop access and observed isolation across projects. [A5](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/15) verified the checksum, found no strong ETag for a conditional write, and found zero list matches for a browser-uploaded file in the short observation window.
- **A6, A8 and R1, complete.** [PR #16](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/16) reconciled the experiments with the design. [PR #17](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/17) added deterministic offline scenarios and validation. [PR #19](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/19) recorded the design review and its sync safeguards.

Keep account identifiers and credentials out of repository handoff notes. Record evidence in the experiment report and refresh the main README at major milestones.
