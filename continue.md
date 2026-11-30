# Continue PSC

Updated 2026-11-30. Use the [task board](docs/TASK_BOARD.md) and [implementation plan](docs/IMPLEMENTATION_PLAN.md) for current assignments and prerequisites. PSC is in Phase A. Product implementation starts after the owner records Design Freeze.

## Where work stands

- **A2, complete:** [PR #10](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/10) merged. Swift, Kotlin/JVM, and C# passed the standalone Rust binding checks. The [milestone documentation](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/11) is a separate PR.
- **A4, results in review:** [PR #12](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/12) records the live GitHub experiment. Device sign-in worked; direct bootstrap on a non-default branch succeeded; two files landed in one commit; and a stale update returned HTTP 422 without replacing the winner. Compare reported 300 of 301 paths, while a complete tree read found all 301. One immediate read matched with and without `no-cache`.
- **A4 size check:** The owner-run Mac probe returned HTTP 201 with a blob SHA for the small Base64 control, 10 MB, and 30 MB. The 60 MB request returned HTTP 422 without a SHA. [PR #13](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/13) records the results.

## Resume here

1. Review PR #13. In A6, consider a conservative GitHub upload cap of 30,000,000 bytes for v1, the largest size verified by A4. The 60 MB rejection leaves the exact provider ceiling undetermined.
2. A1 merged in [PR #14](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/14). A5's checksum, revision and browser-upload observations are in [PR #15](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/15). A6 is drafted in [PR #16](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/16).
3. Fold the Phase A findings into the design in A6, then build the A8 offline fixture suite from the updated specification.

Keep account identifiers and credentials out of repository handoff notes. Record evidence in the experiment report and refresh the main README at major milestones.
