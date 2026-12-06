# Task Board

**What this is:** the live list of who does what next. Agents read it to find their next task; the owner reads it to see progress. The steps themselves are defined in [Implementation plan](IMPLEMENTATION_PLAN.md); this board only tracks status.

**How to use it**
- An agent takes the **first task marked `Ready` for its tier**, unless the owner names a different one.
- When it opens a PR, it changes the task to `In review` and adds the PR number, in the same PR.
- When the owner merges, the next session (any agent) marks it `Done` and moves the tasks that depended on it to `Ready`.
- `Waiting` means a dependency, an owner action or test resources are missing; the "Waiting for" column says what.

**Tiers:** C = ChatGPT/Codex (CI-verifiable coding and docs) · S = Claude Code Sonnet or an owner-authorized equivalent for implementation (Codex qualifies for CI-verifiable build steps). Independent reviews and work requiring owner access follow their own assignments · O = Claude Opus (security/design review only) · Owner = you.

## Phase A — Decide

| Step | Task | Tier | Status | Waiting for | PR |
|---|---|---|---|---|---|
| A0 | Owner decisions D1–D7 | Owner | Done | — | — |
| A0a | Guide for creating test resources | Historical | Done | — | #4 |
| A0a-R | Review PR #4 | C | Done | — | #4 |
| A0b | Create test Google project, two OAuth clients, test accounts, test GitHub App and test repository | Owner | **Ready** | — | — |
| A7 | Spec files: JSON Schemas, CONFIG, ERRORS, FIXTURES | C | Done | — | #5 |
| A3 | WebDAV probe, run in CI against Nextcloud | C | Done | — | #8 |
| A2 | Rust host-binding feasibility experiment (Swift, Kotlin, C#) | C | Done | — | #10 |
| A4 | GitHub experiment (first online route) | C (owner-authorized) | Done | — | #12, #13 |
| A1 | Google Drive experiment (for version 1.1) | C (owner-authorized) | Done | — | #14 |
| A5 | Google Drive details | S (balanced model) | Done | — | #15 |
| A6 | Update ARCHITECTURE.md with A1–A5 results | S (balanced model) | Done | — | #16 |
| A8 | Deterministic sync scenario files and CI schema validation | C | Done | — | #17 |
| A8-R | Second review of the A8 scenarios | C | Done | — | #17; [review record](DESIGN_REVIEW_R1.md) |
| R1 | Design review: architecture, spec and scenarios | C | Done | — | #19; [R1 review](DESIGN_REVIEW_R1.md) |
| Freeze | Design Freeze | Owner | Done | — | [Owner approval](DECISIONS.md) |

**Readiness checked 2026-11-30.** The Phase A experiment evidence, architecture reconciliation, and A8 fixture suite are on `main`. The R1 safeguards merged in PR #19 and the owner approved Design Freeze.

## Phase B — Build (first release)

| Step | Task | Tier | Status | Waiting for | PR |
|---|---|---|---|---|---|
| B0 | Rust workspace, lint and license configuration, and Linux and macOS build checks | C | Done | — | #21 |
| B1 | Offline scenario runner and test infrastructure | S (Codex, owner-authorized) | Done | — | #24 |
| B2 | Core configuration, error codes, and workspace metadata models | C | Done | — | #22 |
| B3 | Device-local SQLite state, migrations, and crash-safety tests | S (Codex, owner-authorized) | Done | — | #25 |
| B4 | Local scanner and same-cycle rename detection | S (Codex, owner-authorized) | Done | — | #26 |
| B5 | Basic sync cycle with guarded writes and safe checkpoints | S (Codex, owner-authorized) | Done | — | #28 |
| B6 | Preserve divergent edits with durable conflict copies | S (Codex, owner-authorized) | Done | — | #30 |
| B7 | Confirmed deletions, tombstones and deletion recovery | S (Codex, owner-authorized) | Done | — | #32 |
| B8 | Workspace format, initialization, registry and device metadata | S (Codex, owner-authorized) | Done | — | #33 |
| B9 | Sync reports, cancellation, time budgets and full offline verification | S (Codex, owner-authorized) | Done | — | #34 |
| B10 | Real-folder adapter and scenario replay | S (Codex, owner-authorized) | Done | Offline adapter and replay merged. Native coordination is required for ordinary shared folders. | #35, #36 |
| B11 | Standalone folder CLI and scripted two-folder demo | C | Done (closed as is) | Owner chose option A on 2026-12-05: close B11 as it stands. Demo and state inspection merged; the CLI does not initialize or sync ordinary folders, because it cannot enforce coordination of every writer (ARCHITECTURE §5.2). The Mac and Android hosts cover that path; see [the brief](B11_FOLDER_COORDINATION_DECISION.md). Read-only folder connection is in B17. | #37, #46, #65 |
| B12 | HTTP client, retry limits, timeouts and redacted diagnostics | S (Codex, owner-authorized) | Done | Offline transport and license checks passed | #38 |
| B13 | Browser PKCE, GitHub device sign-in and credential store interface | S (Codex, owner-authorized) | Done | Sign-in flows merged; native host implementations are in B19/B20. Live sign-in and secure storage checks remain open. | #39, #41 |
| B14 | GitHub adapter with guarded commits | S (Codex, owner-authorized) | In progress | Engine integration merged. GitHub replay covers 49 of 58 shared scenarios; the nine exclusions are classified and guarded by the test ([details](B14_LIVE_VALIDATION.md)). B14-F fixes merged; large-upload request reduction and [live checks](B14_LIVE_VALIDATION.md) remain open. The truncated-tree request cap (finding 7) is on main (#64); inline small-text publication (finding 1) is on main (#67) and still needs its live check (step 4 of the live validation). Formal R2 review pending. | #40, #41, #43, #44, #45, #49, #64, #67 |
| B14-F | Fix interim review findings 1, 2, 3 and 5 ([handoff](REVIEW_B12-B14_2026-12-02.md#handoff-for-the-fix-session)) | C (Codex) | Done | Includes rate-limit classification and retry timing, refresh rejection and stored expiry, and batch checkpoint completion after publish. Large-upload request reduction and live GitHub checks remain open. Opus review pending. | #45 |
| B15 | WebDAV adapter | S | Waiting | Version 1.1, after the first release | — |
| B16 | Google Drive adapter | S | Waiting | Version 1.1 and Drive safety checks | — |
| B17 | CLI route binding, connect and disconnect | S (Codex, owner-authorized) | Done | Route guard and CLI commands merged. Offline checks cover route mismatch and pending recovery. Live GitHub validation remains under B14. | #42, #43, #46 |
| B18 | Public Rust API and UniFFI bindings | S (Codex, owner-authorized) | Done | Connections, guarded workspace initialization and sync, cancellation, budgets, callbacks, and structured reports have offline tests. Native hosts are implemented in B19/B20. Live validation remains under B14/B23. | #48 |
| B19 | macOS Swift package, native host services and sample | S (Codex, owner-authorized) | Done | Mac host integration reached main in #51. Universal packaging and XCTest passed. Signed Keychain and live GitHub checks remain open. | #50, #51 |
| B20 | Android AAR, native host services and sample | S (Codex, owner-authorized) | Done | The package and native sample merged in #52. The three tests passed on arm64 and x86_64 emulators. Physical phone acceptance remains open. | #52 |
| B21 | Windows binding and package | S | Waiting | Version 1.1, after the first release | — |
| B23 | Two-device Commonplace-shaped acceptance | C (automated portion); Owner (device check) | Waiting | Automated folder convergence and [physical-device protocol](B23_ACCEPTANCE.md) are on main. Mac and Android phone acceptance through the dedicated GitHub repository remains open; depends on live authorization and test resources. | #52, #54 |
| B24 | Process restart, bounded scale and version 1 upgrades | C (automated portion); Owner/S (device and provider checks) | In progress | [Recovery coverage](B24_RECOVERY_TESTS.md) includes host kills, a 512-file workload, migration with pending deletions and timed interruption stress (72 local trials reported in #59). #59 is on main. Physical phone and live GitHub measurements remain open. Folder timing report (#68) and environment-sized soak runs (#70) are on main; Linux soaks of 128 and 512 notes passed. | #55, #57, #58, #59, #68, #70 |

### Release preparation

| Step | Task | Tier | Status | Waiting for | PR |
|---|---|---|---|---|---|
| B26 | Release notes, dependency inventories and notices | C (preparation portion); Owner/S (final clearance) | In review | Release notes, inventories and checksummed CI review bundles are on main (#60). #61's notice tooling is on main (#63). The seven missing Rust crate texts are on main (#66). A Maven-evidence inventory of the Android JVM dependencies is on main (#69); the inventory now matches the Gradle report (45 components) and each bundle reports differences (#74); the `listenablefuture` license (inherited) and JNA's embedded libffi notice are recorded with checksums in the bundle (#76), leaving only the unstated libffi revision. Signed device evidence, provider approvals and publication remain open. | #56, #60, #61, #63, #66, #69, #74, #75, #76 |
| B26-N | Carry reviewed Rust notice tooling from #61 to main | C | Done | Carries #61's notice tooling onto current main without duplicating #60. | #61, #63 |
| S0 | Lint config with AI-code guards and a warning ratchet in CI ([plan](SIMPLIFICATION_REVIEW_2026-12-06.md)) | C | Done | Owner approved replacing the `-D warnings` CI step with the ratchet until S7 (2026-12-06). | — |
| S1 | Replace capability flags with `Writes` and `Commit` enums ([plan](SIMPLIFICATION_REVIEW_2026-12-06.md)) | S | Done | Net +42 lines: `guards_replacement()`/`is_batched()` bool helpers remain; S2 removes them. | — |
| S-D | Delete empty `psc-gdrive` and `psc-webdav` crates; mark them version 1.1 in the architecture ([plan](SIMPLIFICATION_REVIEW_2026-12-06.md)) | S | Done | Owner approved 2026-12-06 | — |
| S2 | One error enum; export core records through UniFFI and delete ffi copies; remove S1's bool helpers ([plan](SIMPLIFICATION_REVIEW_2026-12-06.md)) | S | Done | Net -143 lines in 4 crates. Bindings unchanged except generated doc comments on the report and error types. | — |
| S3 | One deletion record, one settings record, typed path/hash/revision ([plan](SIMPLIFICATION_REVIEW_2026-12-06.md)) | S | Done | Deletion records merged into one (net -28 lines, 8 crates). Settings and typed path/hash/revision not done: they change the host bindings or touch every crate; need owner decision. | — |
| S4 | One replay test harness for all adapters ([plan](SIMPLIFICATION_REVIEW_2026-12-06.md)) | S | Ready | S3 is done | — |
| S5 | Storage interface `apply(Change)` ([plan](SIMPLIFICATION_REVIEW_2026-12-06.md)) | S, then Opus review | Waiting | Owner approved 2026-12-06; waits for S4 | — |
| S6 | Move developer modules from ffi to the CLI; split long functions ([plan](SIMPLIFICATION_REVIEW_2026-12-06.md)) | C | Waiting | After S5 | — |
| S7 | Turn lint warnings into errors; final size report ([plan](SIMPLIFICATION_REVIEW_2026-12-06.md)) | C | Waiting | After S6 | — |

**Reconciled 2026-12-05:** #59 and #60 are merged into `main` (`8b8d67b`). #61 is merged into `codex/b26-review-bundles`, but its changes are not on `main`; the branch comparison shows notice tooling changes remain outstanding. All three PRs passed their pre-merge CI; the latest main run [47488890682](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/47488890682) was in progress at reconciliation. Merged implementation is not final acceptance.

**Next work:** finish B11 and carry #61 forward as separate scoped tasks; then close applicable B14 coverage and efficiency gaps and run the live and physical-device protocols. Preserve the tier assignments and owner approval gates in the [implementation plan](IMPLEMENTATION_PLAN.md) §3 and §3a. The plan's Google verification requirement in B26 needs owner clarification because Drive is deferred to 1.1; this board does not waive it.

### App integration

| Step | Task | Tier | Status | Waiting for | PR |
|---|---|---|---|---|---|
| B22 | App integration guide and compatibility policy | C | Done | The guide merged in #53. The proposed stable package policy needs owner approval before publication. | #53 |
