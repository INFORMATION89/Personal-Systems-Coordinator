# Continue PSC

Updated 2026-12-04. The owner approved [Design Freeze](docs/DECISIONS.md) on 2026-11-30, and PSC is in Phase B. Use the [task board](docs/TASK_BOARD.md) for assignments and the [implementation plan](docs/IMPLEMENTATION_PLAN.md#b2-sync-engine) for prerequisites.

## Where work stands

- **B0–B3, merged.** The Rust workspace and automated checks are in [PR #21](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/21), the offline scenario runner and in-memory storage are in [PR #24](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/24), the core configuration and file models are in [PR #22](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/22), and device-local SQLite state is in [PR #25](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/25).
- **B4, merged.** [PR #26](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/26) added the local file scanner and same-cycle rename detection. The [Ubuntu and macOS workspace checks](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/46570832099) passed.
- **B5, merged.** [PR #28](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/28) added the basic sync cycle with guarded writes and durable checkpoints. Thirteen [offline scenarios](fixtures/README.md) ran against in-memory content and SQLite. [Ubuntu and macOS workspace checks passed](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/46775250259).

## Resume here

B6 adds durable [conflict copies](docs/ARCHITECTURE.md#53-conflicts) and [guarded destination recovery](docs/ARCHITECTURE.md#guarded-destination-writes). Its implementation merged into the preparation branch in [PR #30](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/30).

[PR #31](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/31) brought B6 conflict handling and B7 deletion recovery into main. [PR #33](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/33) adds [workspace metadata](docs/ARCHITECTURE.md#json-formats-v1) and targets main.

[PR #34](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/34) merged B9 into main. It adds sync reports, lifecycle events, cancellation and time budgets. All 58 in-memory scenarios execute.

[PR #35](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/35) merged the B10 adapter into the B9 branch after B9 landed on main. [PR #36](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/36) merged the adapter and all 58 temporary-folder scenarios into main. The tests exercise storage with controlled writers and simulated faults. Native coordination for ordinary shared folders remains open. The [B11 standalone demo](crates/psc-cli/README.md) from [merged PR #37](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/37) verifies both directions of sync and conflict recovery using generated files. The CLI calls a Rust-only developer entry point in `psc-ffi` so it can exercise the crate boundary ahead of the B18 public bindings. It also adds read-only `status` and `conflicts` commands for an existing device database. Folder initialization and guarded sync still need a host that covers every writer. B17 folder connect reads metadata to bind device-local state.

[Merged B12 PR #38](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/38) adds the shared HTTPS client with request and body timeouts, bounded retries, provider delay handling, an offline hint, and diagnostics scrubbed of request and response data. [B13 PR #39](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/39) adds browser PKCE, GitHub App device sign-in and refresh, and a secure credential store interface. The host supplies the desktop loopback listener or mobile browser hand-off and secure storage. Synthetic responses check callback validation, polling and refresh.

[PR #41](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/41) brought the B13 and B14 foundations to main. [PR #43](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/43) stages content, metadata and tombstones in one guarded GitHub commit. The engine retains staged conflict bytes until GitHub confirms publication and then advances the local checkpoint. Recorded-response tests exercise a successful batch, concurrent ref rejection, deletion and rename. [All 75 workspace tests passed on Ubuntu and macOS](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/46902487871). PR #43 merged the engine integration and the first 31 GitHub scenarios. [PR #44](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/44) extends coverage to 47 of the 58 shared scenarios with temporary local folders and synthetic GitHub REST responses. It covers provider errors, cancellation, racing local saves, and interruption before saving the checkpoint. [PR #49](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/49) put conflict-name retry recovery on main and increased coverage to 49 of 58 shared scenarios. The [live checks](docs/B14_LIVE_VALIDATION.md) remain pending. The B17 route guard from [PR #42](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/42) is on main through PR #43. The B17 CLI connect and disconnect implementation merged in [PR #46](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/46). B14-F merged in PR #45. WebDAV and Drive remain assigned to 1.1.

## Next task

B18 merged into main in [PR #48](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/48). The public `Psc` API exposes folder and GitHub connection, host credential and file coordination callbacks, guarded initialization and sync, cancellation and time budgets, metadata inspection, deletion approval, and lifecycle callbacks.

B19's reviewed native macOS host, Swift package, and sample reached main in [PR #51](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/51). Universal XCFramework packaging and XCTest passed. Signed Keychain and live GitHub testing remain open.

B20 has an [Android AAR and host sample](bindings/android/README.md) with emulator coverage for Keystore and folder sync through WorkManager. The arm64 phone check and live GitHub test are separate.

B14 still needs live validation on the dedicated GitHub test repository. B11 still needs safe host coordination for folder initialization and guarded sync in ordinary shared folders.

## Phase A evidence

- **A2, complete:** [PR #10](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/10) merged. Swift, Kotlin/JVM, and C# passed the standalone Rust binding checks. The [architecture evidence table](docs/ARCHITECTURE.md) records the tested platforms and remaining gaps.
- **A4, complete:** [PR #12](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/12) records the live GitHub experiment. Device sign-in worked; direct bootstrap on a non-default branch succeeded; two files landed in one commit; and a stale update returned HTTP 422 without replacing the winner. Compare reported 300 of 301 paths, while a complete tree read found all 301. One immediate read matched with and without `no-cache`.
- **A4 size check:** The owner-run Mac probe returned HTTP 201 with a blob SHA for the small Base64 control, 10 MB, and 30 MB. The 60 MB request returned HTTP 422 without a SHA. [PR #13](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/13) records the results.
- **A1/A5, complete:** [A1](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/14) verified same-project desktop access and observed isolation across projects. [A5](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/15) verified the checksum, found no strong ETag for a conditional write, and found zero list matches for a browser-uploaded file in the short observation window.
- **A6, A8 and R1, complete.** [PR #16](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/16) reconciled the experiments with the design. [PR #17](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/17) added deterministic offline scenarios and validation. [PR #19](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/19) recorded the design review and its sync safeguards.

Keep account identifiers and credentials out of repository handoff notes. Record evidence in the experiment report and refresh the main README at major milestones.
