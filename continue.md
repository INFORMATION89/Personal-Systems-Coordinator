# Continue PSC

Updated 2026-11-29. Use the [task board](docs/TASK_BOARD.md) and [implementation plan](docs/IMPLEMENTATION_PLAN.md) for current assignments and prerequisites. PSC is in Phase A. Product implementation starts after the owner records Design Freeze.

## Where work stands

- **A2, complete:** [PR #10](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/10) merged. Swift, Kotlin/JVM, and C# passed the standalone Rust binding checks. The [milestone documentation](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/11) is a separate PR.
- **A4, partial:** [PR #12](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/12) records the live GitHub experiment. Device sign-in worked; direct bootstrap on a non-default branch succeeded; two files landed in one commit; and a stale update returned HTTP 422 without replacing the winner. Compare reported 300 of 301 paths, while a complete tree read found all 301. One immediate read matched with and without `no-cache`.
- **A4 size check, open:** A small UTF-8 blob succeeded. Two 10 MB Base64 uploads returned HTTP 401 even though repository access remained available after the retry. The 30 and 60 MB uploads were not attempted. The current file size cap is still provisional.

## Resume here

1. Continue A4 with the [probe and run notes](prototypes/a4-github/README.md). Use the same dedicated private test repository and the upload-only mode for the existing experiment branch. Start with a small Base64 control, then retry 10 MB from a different authorized environment. If access is confirmed, test the remaining sizes and record actual responses before recommending a cap. The owner authorized Sol to take A4; a new device approval is needed for a fresh sign-in.
2. A1 can proceed independently once the [Google test setup](docs/agent-guides/TEST_RESOURCES_FOR_OWNER.md) is ready. A5 follows only if A1 passes.
3. Fold the Phase A findings into the design in A6, then build the A8 offline fixture suite from the updated specification.

Keep account identifiers and credentials out of repository handoff notes. Record evidence in the experiment report and refresh the main README at major milestones.
