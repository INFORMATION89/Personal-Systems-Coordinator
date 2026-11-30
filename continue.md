# Continue PSC

Updated 2026-11-30. Use the [task board](docs/TASK_BOARD.md) and [implementation plan](docs/IMPLEMENTATION_PLAN.md) for current assignments and prerequisites. PSC is in Phase A. Product implementation starts after the owner records Design Freeze.

## Where work stands

- **A2, complete:** [PR #10](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/10) merged. Swift, Kotlin/JVM, and C# passed the standalone Rust binding checks. The [milestone documentation](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/11) is a separate PR.
- **A4, complete:** [PR #12](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/12) records the live GitHub experiment. Device sign-in worked; direct bootstrap on a non-default branch succeeded; two files landed in one commit; and a stale update returned HTTP 422 without replacing the winner. Compare reported 300 of 301 paths, while a complete tree read found all 301. One immediate read matched with and without `no-cache`.
- **A4 size check:** The owner-run Mac probe returned HTTP 201 with a blob SHA for the small Base64 control, 10 MB, and 30 MB. The 60 MB request returned HTTP 422 without a SHA. [PR #13](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/13) records the results.

- **A1/A5, complete:** [A1](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/14) verified same-project desktop access and observed isolation across projects. [A5](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/15) verified the checksum, found no strong ETag for a conditional write, and found zero list matches for a browser-uploaded file in the short observation window.

## Resume here

1. Review [A6 in PR #16](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/16), including the proposed 30,000,000-byte GitHub cap and the Drive write-safety requirement.
2. After A6 merges, build the A8 offline scenarios and checker from the updated design and fixture contract.
3. Review the design and scenario evidence before the owner records Design Freeze.

Keep account identifiers and credentials out of repository handoff notes. Record evidence in the experiment report and refresh the main README at major milestones.
