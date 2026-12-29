# PSC Implementation Plan: Start to First Release

**Status:** Design Freeze approved 2026-11-30; delivery revised by owner 2026-12-29 (Mac first, then Android, then Windows). Integrate the baseline, then private alpha and real Commonplace Windows/Android integration, private beta and stable release.
**Prepared with:** Claude Code, tier O (planning only; no code). Owner review pending.
**Design:** [Architecture and design decisions](ARCHITECTURE.md). This plan builds exactly that design.

The plan has two phases:
1. **Phase A, Decide:** owner decisions, a few small throwaway experiments, and the exact specification files. **No product code.** It ends at **Design Freeze.**
2. **Phase B, Build:** product code, step by step, until the first release. See §3a and the task board for assignments.

Coding starts only after Design Freeze, when everything needed for the first viable product is decided.

## 1. Working agreement

**Roles**

| Who | Does |
|---|---|
| **Owner** | Answers the decisions in `ARCHITECTURE.md` §1, creates test accounts and registrations, tests on personal devices, reviews and merges PRs |
| **Sonnet** (Claude Code) | Phase A experiments assigned S, Phase B product coding and tests, and Sonnet-owned research and documentation |
| **ChatGPT** (tier C, GitHub connection; ended 2026-12-29, now Sonnet) | The steps marked C in §3a, one step per session (`docs/agent-guides/CHATGPT.md`); every ChatGPT PR reviewed by a Claude Code Sonnet session (§5a). Also reviews selected Claude PRs and does review R1, so each model checks the other and Claude Pro usage goes to coding. Cannot build or run code locally, so its code is verified by CI only |
| **Opus** | Two reviews only: R1 at Design Freeze (optional) and R2 before release (security). Nothing else, to save plan usage |

**Efficiency on the Claude Pro plan**
- Prefer one focused implementation PR and at most one truly independent task; integrate reviewed changes frequently. Avoid new stacked refactors and administrative-only PRs.
- Start each session with the prompt in §5. Sonnet reads `AGENTS.md`, the step and only the files it names.
- Don't repeat research. If a question isn't answered by `ARCHITECTURE.md`, Sonnet stops and asks instead of exploring.
- No parallel sessions unless two steps are independent and the plan allows it.

**Quality rules** (from `RULES.md` and `ARCHITECTURE.md` §9)
- Follow the architecture exactly. If it seems wrong or incomplete, stop and ask; never improvise a new system.
- Use the libraries in `ARCHITECTURE.md` §9.1. New dependencies need a reason in the PR and must pass `cargo-deny`.
- No hard-coded limits, names or user-facing text.
- Every step leaves CI green, with tests for what it added.

**Explaining to the owner.** The owner doesn't read code. Every PR summary explains in plain words what changed, what it means for the product and what to test. Technical choices inside the architecture are made by the coding session and recorded in the PR. Structural choices go to the owner with pros, cons and a recommendation.

## 2. Phase A — Decide (no product code)

| Step | What | Who | Result |
|---|---|---|---|
| **A0** | ~~Owner answers D1–D7~~ **Done 2026-11-28:** Rust, macOS, Android, plain files, GitHub first, Apache-2.0, public repository | Owner | Recorded in `DECISIONS.md` |
| **A0b** | Owner creates test resources using the merged guide: Google Cloud project "PSC Test" with the Drive API enabled, consent screen in testing mode and **two desktop OAuth clients**; two Google test accounts; GitHub App "Personal Systems Coordinator (test)" with device flow and Contents read/write; a GitHub test account with one private repository. Client IDs stored outside the repository | Owner | Resources ready |
| **A1** | **Drive experiment E1:** client A creates a folder and a file; client B (same project, different client) lists and reads it. Also E3 (a client from a second project). Throwaway script in `prototypes/a1-drive/` | Sonnet | Per-client or per-project answer. With D5, decides Drive's place in v1 |
| **A2** | **Host-binding feasibility experiment:** Rust is already selected by the owner. Build a tiny Rust library with one async function, one callback interface and one error type, called from Swift, Kotlin and C# in CI; keep it in `prototypes/a2-bindings/`. Compare `uniffi-bindgen-cs` with the named `csbindgen` fallback for C# and report evidence and limits. This does not select or change the core language or binding strategy. | ChatGPT (tier C) | CI demonstrates the three host-call paths, or documents the failing path and a bounded fallback recommendation for owner review |
| **A3** | **WebDAV probe** against Nextcloud in Docker: If-Match and 412, ETag behaviour, folder ETag changes when a child changes, `MOVE`, error codes. Reusable script `tools/webdav_probe.py` | ChatGPT (tier C) | Confirms the WebDAV design in §6 |
| **A4** | **GitHub experiment:** device-flow sign-in with the test GitHub App; one commit per cycle with the Git data API, and a branch update that fails when the tip moved; empty-repository bootstrap on a non-`main` branch; whether no-cache headers are needed to avoid stale 409s; uploads of 10, 30 and 60 MB; change detection by commit comparison and its limits (`research/GITHUB_SYNC_PATTERNS.md` §4) | Sonnet | Confirms the GitHub design and sets the file-size cap |
| **A5** | **Drive details** (only if A1 passes): does the file metadata include `sha256Checksum`; how to update only if unchanged; what files created in the Drive web UI look like to the app | Sonnet | Confirms the Drive design |
| **A6** | Update `ARCHITECTURE.md` with A1–A5 results; list any changes | Sonnet | Design updated |
| **A7** | **Specification files:** JSON Schemas for every file in §3 of the architecture (`spec/schemas/`); `spec/CONFIG.md` with every configuration value, default, unit and reason; `spec/ERRORS.md` with every error code; `spec/FIXTURES.md` describing the scenario format | ChatGPT (tier C) | Exact, checkable spec |
| **A8** | **Scenario suite:** after A6 and the fixture-contract correction have merged, create deterministic files under `fixtures/` covering every row of `ARCHITECTURE.md` §5 and required cases in `RULES.md` §5 and §10. Validate each file with the strict fixture schema, including format assertions, using a small checker wired into CI. Include initial states, operations, faults, expected device/remote state, errors, and checkpoint/invariant outcomes. | ChatGPT (tier C) | Every required case maps to one or more fixtures; all fixtures pass the CI schema checker; expected behavior is not presented as an architecture decision without evidence |
| **R1** | **Optional Opus review** of the architecture, spec and scenarios together, in one session (by ChatGPT, with the strongest reasoning model on the owner's plan, to save the Claude Pro allowance) | ChatGPT | Findings fixed in a Sonnet session or accepted by the owner |
| **Design Freeze** | Owner confirms: decisions answered, experiments done, spec and scenarios approved | Owner | Approved 2026-11-30 and recorded in `DECISIONS.md`; `AGENTS.md` moves to Phase B |

A1–A5 are throwaway experiments that settle decisions. They are not product code, and nothing in `prototypes/` is reused in Phase B.

**A2/A8 readiness checked 2026-11-29.** PR #9 cleared the tier-C assignment for A2. A2 tests the Swift, Kotlin and C# call paths without A0b resources. A8 also belongs to tier C and waits for A6's architecture update. ChatGPT performs A8-R after A8 is submitted.

**If A1 fails:** apply the owner's D5 choice, then continue. **If A2's C# path fails:** use `csbindgen` and record it.

## 3. Phase B — Build

**First release (owner decision, 2026-12-29): GitHub and local-folder routes, on macOS first, then Android, then Windows.** WebDAV (B15) and Google Drive (B16) remain planned for 1.1. The signed Mac checks (B19) are a gate again. Whether 1.0 waits for Windows is open. Phase A still runs the WebDAV and Drive experiments (A1, A3), so version 1.1 starts from known results.

Each step lists what it depends on and when it is done. Per the owner's decisions: **desktop #1 = Windows (C#)**, **phone = Android (Kotlin)**, **desktop #2 = macOS (Swift), later**. GitHub is the first online route (D5).

### B.1 Foundation

| Step | What | Depends | Done when |
|---|---|---|---|
| **B0** | Cargo workspace with the crates from `ARCHITECTURE.md` §6 (empty but compiling); `rust-toolchain.toml`; lint configuration; `cargo-deny` configuration with an Apache-2.0-compatible license allowlist; CI on Linux and macOS running fmt, clippy, tests, deny and PR hygiene; an `AGENTS.md` note for crate boundaries | Design Freeze | CI green with empty crates |
| **B1** | `psc-testkit`: scenario runner reading `fixtures/`, fake clock, in-memory fault-injecting adapter (`psc-adapter`) | B0 | The runner loads every scenario and reports "not implemented" cleanly |
| **B2** | `psc-core` domain types and configuration module (from `spec/CONFIG.md`); JSON models for every file in architecture §3 with round-trip tests against `spec/schemas/`; error codes from `spec/ERRORS.md` | B0 | Schema round-trip tests pass |
| **B3** | `psc-state`: SQLite device-local state (index, bases, checkpoints, lock, route, device ID) with migrations and crash-safety tests | B2 | Crash-at-every-step tests pass |

### B.2 Sync engine

| Step | What | Depends | Done when |
|---|---|---|---|
| **B4** | Local scanner: change detection by size, modification time and hash; ignore list; allowed types; same-cycle rename detection | B3 | Scanner unit and property tests pass |
| **B5** | Sync cycle (architecture §5.2) for create, update and download against the in-memory adapter, with conditional writes and checkpoint safety | B1, B4 | Basic scenarios pass |
| **B6** | Conflicts and conflict copies (§5.3) | B5 | Conflict scenarios pass |
| **B7** | Deletions, tombstones, retention, mass-deletion guard, stale-device reconcile (§5.4) | B5 | Deletion and stale-device scenarios pass |
| **B8** | Format and version handling: unknown fields preserved, `update_required`, workspace creation race, registry and device files (§3, §4) | B5 | Version scenarios pass |
| **B9** | Status, sync report, events and cancellation and time budget | B5 | Status scenarios pass; **the full scenario suite passes against the in-memory adapter** |

### B.3 First route: local folder

| Step | What | Depends | Done when |
|---|---|---|---|
| **B10** | `psc-folder` adapter: temporary file plus atomic rename, placeholder (online-only) files handled, platform file coordination where required | B9 | Full scenario suite passes against a real temporary folder |
| **B11** | `psc-cli`: init, connect folder, sync, status, conflicts. A standalone sample with no Commonplace code | B10 | A scripted two-folder sync demo works on macOS |

**Checkpoint 1 (owner):** the owner runs the CLI demo by following a written guide. Sync works between two folders on the computer.

### B.4 Network routes

| Step | What | Depends | Done when |
|---|---|---|---|
| **B12** | `psc-transport`: HTTP client, retries and backoff with Retry-After, timeouts, offline detection, log redaction test | B9 | Transport tests pass; the redaction test proves no token is logged |
| **B13** | OAuth flows in `psc-transport`: PKCE with loopback for desktop, external browser hand-off for phones, GitHub device flow; credential store interface | B12 | Flows tested against recorded responses |
| **B14** | `psc-github` adapter (first online route, D5): one commit per cycle, private-repository check, change detection by commit comparison | B13 | Scenario suite passes on recorded responses; a manual live test passes on the test repository |
| **B15** | *Version 1.1:* `psc-webdav` adapter (from A3 results) | after release | Full scenario suite passes against Nextcloud in Docker in CI |
| **B16** | *Version 1.1:* `psc-gdrive` adapter (only if A1 passes) | after release | Same as B14, on the test project |
| **B17** | Route binding and mismatch guard (architecture §5.6); connect and disconnect for the folder and GitHub routes in the CLI | B14 | Route-mismatch scenarios pass; the CLI connects to every route |

**Checkpoint 2 (owner):** following a guide, the owner syncs two folders on the Mac through GitHub with the CLI.

### B.5 Apps and platforms

| Step | What | Depends | Done when |
|---|---|---|---|
| **B18** | `psc-ffi`: the public API from architecture §8.1, exported through UniFFI; async and callbacks; error codes | B17 | API tests pass through the Rust API |
| **B19** | macOS binding and package (Swift package with an XCFramework), Keychain credential store, `ASWebAuthenticationSession` hand-off, a minimal SwiftUI sample app | B18 | The sample app syncs through every route on macOS |
| **B20** | Android binding and package (AAR with `cargo-ndk`, Keystore-backed credentials, Custom Tabs hand-off, WorkManager example), and a sample app; emulator tests in CI | B18 | The sample syncs on the emulator; the owner confirms on a real phone |
| **B21-alpha** | Minimal Windows SDK (C# binding per A2, secure credential storage, native host coordination, pinned package and basic sample); bring forward only the scope needed for real GitHub alpha | Integrated baseline, A2 evidence | Actual Windows build and test; safe local save, connection/restart, opt-in GitHub and two-device consumer validation; no unsupported capability advertised |
| **B21** | Windows distribution and remaining host/package support | After alpha, part of the first release | Full Windows release evidence and owner approval |
| **B22** | Integration guide for app developers (setup, routes, status, conflicts, errors, what the host must provide), and version and compatibility policy | B19 | Guide reviewed against the API |

**Checkpoint 3 (owner):** Android phone ↔ Mac sync with the sample apps through GitHub. The Windows PC check follows with Windows.

### B.6 Commonplace and release

| Step | What | Depends | Done when |
|---|---|---|---|
| **Alpha** | Build matched private prerelease SDKs and smoke-test disposable data; Windows and Android; the macOS package keeps building | Reviewed integration baseline; B21-alpha for Windows | Versioned artifacts, checksums, native smoke tests and recorded limitations; private distribution needs owner approval |
| **Consumer** | Minimal real Commonplace in its own repo: native Windows note list/editor, Android companion, local Markdown, manual opt-in GitHub sync and conflict choices | Pinned private alpha | PC and phone create/edit/rename/delete, preserve both offline edits, recover after restart, converge without redundant transfers and retain files on disconnect |
| **B23** | Commonplace-shaped acceptance test: sample workspace with notes, images and layout JSON; two devices edit offline and converge without silently losing a note | B20, Consumer | Real Mac/Android consumer evidence; Windows evidence follows with Windows |
| **Beta** | Private validation of pinned candidate in Commonplace | B23; live auth and preliminary safety checks | Real device evidence, no unresolved known data-loss risk; publication needs approval |
| **B24** | Soak and crash tests (the process killed at random points), scale tests (large folders, many images), migration test from format 1 | B23 | No data loss across runs; limits documented |
| **R2** | **Opus security and privacy review:** sign-in flows, token handling, logging, file safety, dependency licenses | Opus | Findings fixed (Sonnet) or accepted (owner) |
| **B25** | Fix R2 findings | Sonnet | Re-checked |
| **B26** | Release preparation: public GitHub App (Google consent screen verification moved to the Drive 1.1 gate, owner decision 2026-12-07), provider-terms check for a paid Commonplace, SBOM and notices, versioned packages, release notes | Owner and Sonnet | All items done or explicitly accepted |
| **Release** | Owner approves PSC 1.0 | Consumer, beta, B14/B19/B23/B24, R2/B25/B26 | Stable API and package approval; accepted evidence and explicit publication approval |

**Active delivery:** [#85 baseline/alpha](https://github.com/INFORMATION89/Personal-Systems-Coordinator/issues/85), [#86 real Windows/Android consumer](https://github.com/INFORMATION89/Personal-Systems-Coordinator/issues/86), [#87 beta and stable acceptance](https://github.com/INFORMATION89/Personal-Systems-Coordinator/issues/87). Commonplace's [D-014/AL-1–AL-5 plan](https://github.com/INFORMATION89/Commonplace/pull/7) is the companion change. Keep all prior safety gates. No new speculative refactor track or scope expansion.

**Rough size (historical estimate):** about 10 sessions in Phase A and about 25–30 in Phase B for the first release (version 1.1 adds about 6–8), plus 1–2 review sessions. Fix-up sessions after failed CI or review are extra.

## 4. What is needed from the owner, and when

| When | Need |
|---|---|
| Now | Answers to D1–D7 (`ARCHITECTURE.md` §1) |
| A0b | Google test project with two OAuth clients, two Google test accounts, test GitHub App and test repository |
| A3 | Nextcloud runs in Docker in CI |
| B14 | A manual sync check using the dedicated GitHub test repository |
| Checkpoints 1–3 | Running the demos with the written guides |
| B20 | A phone (or approval to rely on the emulator plus one manual check) |
| B26 | Making the GitHub App public (Google verification: Drive 1.1 gate) |
| Always | Reviewing and merging PRs; nobody else merges |

## 3a. ChatGPT/Codex's steps and reviews (tier C, one-month primary environment)

**Ended 2026-12-29 (owner decision):** Claude Sonnet takes the remaining tier C steps, and a separate Sonnet session does the reviews. The rest of this section is the record of the ChatGPT month.

ChatGPT/Codex uses the repository connection or an authorized checkout, according to the session. In GitHub-only sessions, CI is the verification environment; no local build, device, or live-provider test may be claimed. Independent second review is recommended for PRs affecting sync safety, deletion, file formats, provider authorization, migrations, security, or public contracts. It does not block ordinary task progress unless the task defines it as required.

**Steps ChatGPT/Codex builds during the one-month Plus period**

| Step | Why it suits tier C |
|---|---|
| A2 | Rust host-binding feasibility experiment, verified by a CI matrix; does not revisit the owner's Rust decision |
| A3 | Completed in [PR #8](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/8); CI ran the probe against Nextcloud 34.0.6.2 |
| A7 follow-up | Existing specs are merged; this PR tightens the fixture schema/contract before A8 uses them |
| A8 | Fixture suite and strict schema checker wired into CI |
| B0 | Cargo workspace, lint and `cargo-deny` configuration, CI. Mechanical; fully checked by CI |
| B2 | Domain types and JSON models from `spec/`, with schema round-trip tests in CI |
| B11 | Command-line commands on top of an already tested API |
| B22 | Integration guide written from the finished API |
| B26 (parts) | Release notes, SBOM and notices preparation |
| Docs upkeep | Keeping README, plan status and decision register consistent (for example after each merge) |

**Reviews ChatGPT does**

| Review | When |
|---|---|
| PR #4 (A0a, written in Antigravity) | Completed after merge; no blocking findings |
| A8 scenario files | Before Design Freeze, as a second check on the expected results |
| **R1** | At Design Freeze: architecture, spec and scenarios together |
| Second review of B5–B9 (sync engine), B13 (sign-in) and B14 (GitHub adapter) | After the Claude Code Sonnet PR, before the owner merges |

**Stays with the owner or a suitable Sonnet session:** A0b (owner-created test resources), A1 and A5 (live Drive tests), A4 (live GitHub App tests), and any step requiring a Mac/device, credentials, or manual provider verification. Sonnet provides recommended independent review for risk-sensitive ChatGPT PRs and may take implementation overflow if Plus usage is constrained. **Opus:** R2/security review only.

ChatGPT/Codex is the primary contributor for CI-verifiable coding during this one-month period. Work requiring owner-created resources stays blocked until those resources exist. Do not start product code before Design Freeze.

## 5. Sonnet session prompt

Paste at the start of each Claude Code session, filling in the step:

```text
Repository: INFORMATION89/Personal-Systems-Coordinator.
Read AGENTS.md. Then read step <STEP> in docs/IMPLEMENTATION_PLAN.md and only the sections of
docs/ARCHITECTURE.md and spec/ that the step needs.

Do only step <STEP>. First check that the steps it depends on are merged; if not, stop and say so.

Rules:
- Follow ARCHITECTURE.md and spec/ exactly. If something is missing, unclear or seems wrong,
  stop and ask in the PR; do not invent a new design.
- Use the libraries in ARCHITECTURE.md section 9.1. Any other dependency needs a reason in the PR.
- No hard-coded limits, names or user-facing text; use the configuration module.
- Tests for everything you add. CI must be green. After two failed fixes, stop and report.
- Never commit secrets or tokens. Live tests use test accounts only and are marked live.
- One branch, one PR using .github/pull_request_template.md, 1-3 commits.
- In the PR summary, explain in plain words for a non-programmer what changed and how to check it.
- End with the handoff: branch, commit, files changed, checks run and not run, open questions,
  next step.
```

## 5a. Sonnet review prompt (for ChatGPT pull requests)

```text
Repository: INFORMATION89/Personal-Systems-Coordinator. Read AGENTS.md.
Review pull request <PR NUMBER>, opened by ChatGPT for step <STEP> of docs/IMPLEMENTATION_PLAN.md.

Check, and only check:
1. It does exactly step <STEP>, nothing more, and meets every item of its "done when" line.
2. It follows docs/ARCHITECTURE.md and spec/; list any deviation.
   ChatGPT could not build or run it: check CI actually exercised the change.
3. No hard-coded limits, names or user-facing text; no unlisted dependencies; no secrets.
4. Tests cover what was added, and CI is green.
5. The PR summary is accurate and understandable for a non-programmer.

Post the review on the PR as: approve, or a numbered list of required fixes. Fix small issues
yourself only if the owner asks. Keep the review short.
```

## 6. Handoff format

Every PR ends with:
- **Step and result** (done, or partly done and why).
- **What changed,** in plain words.
- **How to check it,** for the owner, if anything is visible.
- **Verified:** commands, scenarios, tests run.
- **Not verified,** and why.
- **Questions** for the owner.
- **Next step.**

## 7. Keeping the plan current

### Phase A progress (2026-11-28–29)

- **A0a — owner test-resource guide:** [PR #4](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/4), merged 2026-11-28. The tier C post-merge review is recorded on the PR; no blocking findings. It noted Google's seven-day expiry for Testing-mode test-user authorizations and refresh tokens as a practical caveat.
- **A7 — specification files:** [PR #5](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/5), merged 2026-11-28.
- **A3 — Nextcloud WebDAV probe:** [PR #8](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/8) merged 2026-11-29. GitHub Actions run [#46205677790](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/46205677790) against Nextcloud **34.0.6.2** passed **21 checks**. It observed HTTP 401 for unauthenticated access, 404 for a missing file, 409 when creating below a missing parent, 412 for stale If-Match and MOVE with `Overwrite: F`, and 201 for MOVE to an absent destination. Parent collection ETags changed after child creation and content update. Stale writes and rejected MOVE preserved newer content. This confirms tested behavior on this Nextcloud version; other servers remain untested.

- Track actionable work in GitHub issues and evidence in implementing PRs. Update README and the historical task board at meaningful milestones, preferably in the same PR. Do not create routine status-only PRs.
- If an experiment or review changes the design, update `ARCHITECTURE.md` first (in its own PR), then continue.
- New work becomes a new step with dependencies and a "done when". It is never added silently to another step.


### One-month execution sequence (2026-11-29 to 2026-12-29)

This is a dependency-aware target sequence, not a promise that provider access, review, CI, or Plus usage will be unlimited.

| Window | Work | Gate / owner input |
|---|---|---|
| Days 1–4 | Finish the fixture contract in PR #9 and run the A2 Rust host binding experiment in PR #10 | Required CI passes; independent review recommended when risk warrants it |
| Days 1–7 (in parallel) | Owner completes A0b using the test-resource guide | Test accounts/app registrations exist; credentials remain outside the repository |
| Days 5–12 | A4 GitHub experiment; A1 Drive E1 only when A0b is ready | Dedicated test resources; owner/Sonnet handles manual sign-in and live-provider steps |
| Days 13–16 | A5 only if A1 passes; then A6 records A1–A5 outcomes | Architecture/spec changes follow measured results |
| Days 17–20 | Create the A8 scenario suite and CI validator against the updated architecture and fixture contract | A6/A7 prerequisites merged; independent review recommended because fixtures govern sync safety |
| Days 21–24 | ChatGPT performs R1 after A6 and A8; resolve findings; owner decides whether to declare Design Freeze | No product code before the owner records Freeze |
| Days 22–30 | If Freeze is recorded: start B0, then B1/B2 and continue only through merged prerequisites. If Freeze is not recorded: finish Phase A evidence and unblock owner dependencies; do not start product code | CI remains green; required checks are unchanged |

If Plus usage becomes constrained, finish and verify the active PR first, then take the next smallest Ready tier-C task. Avoid half-finished parallel branches and never weaken verification.
