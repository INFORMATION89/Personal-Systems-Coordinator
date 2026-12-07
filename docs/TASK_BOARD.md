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
| A0b | Create test Google project, two OAuth clients, test accounts, test GitHub App and test repository | Owner | In progress (resources reported created) | Owner reports existing test repository, GitHub App, Google account and dedicated GitHub account. A1/A4/A5 experiment evidence is on main; confirm any outstanding checklist items and local availability before live acceptance. Do not recreate resources or record identifiers. | #12–#15 |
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
| R2 | Independent security and privacy review | O (Opus) | In progress (preliminary) | [Preliminary review](R2_PRELIMINARY_2026-12-07.md) on `b5ecbce`: 1 High (R2-P-1), 4 Medium, 4 Low, 2 Info. Final R2 repeats on the selected candidate with live/device evidence. | — |
| B25 | Fix R2 findings and re-check | S | Ready (after S6) | Fix R2-P-1, R2-P-3, R2-P-4, R2-P-6 to R2-P-9 with regression tests; R2-P-2 needs owner approval (SDK signature); R2-P-5 needs an Android HTTPS check first. Needs a Rust toolchain or CI as compiler. | — |
| Release | Owner approves PSC 1.0 | Owner | Waiting | Applicable acceptance evidence, R2/B25, B26 and package/publication approval. | — |

**Reconciled 2026-12-07 (updated after the S5 review):** main at `7ebd897` contains #77 and all independent implementation work through #76. Open stack #78 to #83 has green CI; the S5 review is recorded. [Rust workspace run 47577830402](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/47577830402) passed on Ubuntu and macOS. No open PRs or issues at inspection. B11 was closed as is by the owner; #61 notice tooling was carried to main in #63. Merged implementation and prior experiments are not final acceptance.

**Next work:** S6 is Ready (it includes the S5 review follow-ups); S7 needs owner approval; the owner decides on merging the #78 to #83 stack. The remaining owner gates are in the [owner checklist](OWNER_CHECKLIST.md). Then complete the [simplification track](#pre-release-simplification) before selecting the final candidate for B14/B19/B23/B24 acceptance. Reuse previous evidence and existing test resources; preparation may proceed in parallel, but do not certify superseded code. Follow the [release acceptance handoff](RELEASE_ACCEPTANCE_HANDOFF.md) after the refactor is verified. Preserve tier assignments and owner approval gates in the [implementation plan](IMPLEMENTATION_PLAN.md) §3 and §3a. The B26 Google verification requirement conflicts with the approved Drive deferral to 1.1; owner clarification is still required, and this board does not waive it. Owner approved continuing the scoped simplification on 2026-12-07; all unrelated changes and reserved decisions remain subject to existing gates.

### Pre-release simplification

Source: [Opus audit, 2026-12-06](SIMPLIFICATION_REVIEW_2026-12-06.md) and the cumulative branch `claude/simplify-s4-replay` at `b86a2c09`. These rows describe branch work, not merged or accepted work. PR #78 is the documentation prerequisite; the integration branch preserves both histories.

| Step | Task | Tier | Status | Waiting for | PR |
|---|---|---|---|---|---|
| S0 | Anti-vibe-coding lint config and temporary warning ratchet | C | In review | Compare individual diagnostics at unchanged source lines against the target branch. Verify on both CI targets. S7 restores strict enforcement. | #79 and S0–S2 follow-up |
| S1 | Replace capability flags with named enums | S | In review | Existing implementation; check guarded/create-only and atomic/journaled behavior against baseline. | Integration PR |
| S-D | Remove empty Drive and WebDAV crates | S | In review | Owner approved 2026-12-06; retain 1.1 plans, verify workspace/build/package references. | Integration PR |
| S2 | Consolidate error and exported report records | S | In review | Retain staged error regressions; compare generated Swift/Kotlin code and C declarations with the original. Verify native packages separately. | #79 and S0–S2 follow-up |
| S3 | Shared deletion record, settings and validated internal path/hash/revision/device ID types | S | In review | After the S4 Linux replay suite passed, consolidated settings and typed internal boundaries. Linux and macOS workspace, native packages, SDK comparison, and tombstone round-trip passed. | #79, #82 |
| S4 | Unify replay harness | S | In review | Share fixture loading, clock steps, fault definitions, and device assertions across all three routes. Memory and folder share the engine driver. GitHub retains its publication and recovery driver. Linux and macOS passed 58 scenarios per memory/folder route and 49 GitHub scenarios with nine exclusions. | #81 |
| S5 | Simplify storage mutation interface with `apply(Change)` | S, then O | In review (Opus review: approved) | CI passed at `b5ecbce`. [Independent Opus review](REVIEW_S5_2026-12-07.md) found no blocking safety issues; low-severity follow-ups S5-1 (unsupported-change test) and S5-2 (explicit match arms) move into S6. Awaits owner merge of the stack. | #83 |
| S6 | Move developer-only modules into CLI; simplify oversized functions; S5-1 and S5-2 follow-ups | C or S | Ready | S5 review done. Preserve CLI behavior and SDK ABI/API unless separately approved. | — |
| S7 | Final lint enforcement and measured complexity report | C | Owner approval required | After S6 and explicit owner approval, restore strict CI, resolve warnings and record final metrics. | — |

**Integration gate:** preserve the original six branches; review the cumulative diff and required CI before accepting the implemented subset. Do not mark S3/S4 done until their remaining work is completed or explicitly re-scoped. Final release acceptance waits for S5 safety review, S6/S7, native packages, and existing release gates. The 50% line reduction is an aspiration, not a reason to delete tests, guards or useful interfaces.

### App integration

| Step | Task | Tier | Status | Waiting for | PR |
|---|---|---|---|---|---|
| B22 | App integration guide and compatibility policy | C | Done | The guide merged in #53. The proposed stable package policy needs owner approval before publication. | #53 |
