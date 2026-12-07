# Simplification review — 2026-12-06

Reviewer: Claude Code (Opus), review only. Code changes go to Sonnet or ChatGPT/Codex sessions through the tasks below (board rows S0–S7).
Baseline: `main` at 7ebd897.

## Owner summary

The code works and is well tested, but it is larger than it needs to be. Two kinds of excess stand out:

- **Overlapping building blocks.** The same idea is written down two or three times: two error lists, three "deleted file" records, two "snapshot" records, seven settings records, and several fake servers for tests.
- **Too many ways to do one thing.** The storage interface has 17 operations, 6 of which delete or move a file. It also has 8 on/off switches, but the real adapters use them in only three combinations.

Merging the duplicates and replacing the switches with named choices is a realistic way to make the code about **2x smaller** (roughly 19,700 → 9,000–10,000 lines) without dropping any feature or safety check.

**4x is not reachable without dropping features.** About 6,300 of the lines are tests, and those protect sync safety. Cutting below about 2x would mean deleting tests or shipped features, and that is your call (see Decisions needed).

## Measurements (inference, measured 2026-12-06 on 7ebd897)

| Crate | Lines | Branch tokens (`if`, `match`, `else`, `=>`, `?`) |
|---|---:|---:|
| psc-github | 4,067 | 590 |
| psc-ffi | 3,778 | 722 |
| psc-core | 3,694 | 580 |
| psc-testkit | 2,374 | 444 |
| psc-folder | 1,589 | 335 |
| psc-transport | 1,379 | 190 |
| psc-state | 1,301 | 337 |
| psc-adapter | 954 | 81 |
| psc-cli | 560 | 118 |
| psc-gdrive, psc-webdav | 6 | 0 |
| **Total** | **19,702** | **3,397** |

## Abstractions questioned

Each row is one big-picture building block. **Keep** means it earns its place.

| # | Abstraction | Finding | Verdict |
|---|---|---|---|
| A1 | `Capabilities`: 8 on/off flags | `change_feed` and `content_hash` are never set to true. The other six appear only in three combinations: GitHub (guarded writes, batched commit, atomic removal), coordinated folder (guarded writes and moves), and uncoordinated folder (create-only writes). Core code tests flag pairs such as `server_side_move && atomic_removal` and `!conditional_write && !create_if_absent`. Those checks allow 256 states where only three are real. | Replace with two enums: `Writes { Guarded, CreateOnly }` and `Commit { Immediate, Batched }`. Delete the unused flags. |
| A2 | `StorageAdapter`: 17 methods, 6 of them delete or move | The six are `delete`, `delete_with_tombstone`, `stage_removal`/`staged_removal`/`publish_staged_removal`, `move_file`, `move_with_tombstone` and `forget_tombstone`. Default methods hide whether an adapter supports a batch. | Replace with `apply(Change)`, where `enum Change { Put{..}, Remove{tombstone}, Move{tombstone}, ForgetTombstone }`, plus `list`, `get`, `metadata` and `tombstones`. The adapter picks a staged or atomic removal internally. **Needs care:** crash-safe staging for folders must keep its replay tests. |
| A3 | Two `PscError` enums (core and ffi) plus `AdapterError`, `SyncError`, `StateError`, `RepositoryError` | The ffi enum copies core's variants by hand, and every layer has its own conversion code. | One `psc_core::Error` enum that UniFFI exports directly. Adapters keep one small internal enum each. |
| A4 | Three tombstone records (`core::metadata::Tombstone`, `adapter::DeletionRecord`, folder and GitHub copies) | They hold the same four fields: path, hash, time and device. | One `DeletionRecord` in `psc-adapter`. |
| A5 | Two `Snapshot`s (`psc-state`, `psc-github`) plus `MetadataSnapshot` | They have different meanings under the same name. | Rename to say what each is, or merge where the meaning matches. This is a naming fix, not a size cut. |
| A6 | Seven settings records (`HostConfig`, `Settings`, ffi `Config`/`ConfigOverrides`, `SyncOptions`, `AdapterConfig`, `RepositoryConfig`, `FolderConfig`) | `ConfigOverrides` duplicates `Config` with every field optional. | One `Settings` with defaults, built by the host. Adapter configs stay but take `&Settings`. |
| A7 | `psc-ffi` developer modules (`developer_demo`, `developer_connection`, `developer_state`: 630 lines) | These are developer tools shipped inside the product binding. | Move to `psc-cli` behind the existing commands, or delete where the CLI already covers them. |
| A8 | ffi records (`SyncEvent`, `SyncStatus`, `SyncReport` in both `records.rs` and `synchronization.rs`) | They are hand-copied from core types. | Export core types with `#[derive(uniffi::Record/Enum)]` behind an `ffi` feature, and delete the copies. |
| A9 | Fake servers in tests: `Recorded` (twice in psc-github), `Batch` test transport, `FolderReplay` in testkit, `fixture_replay.rs` (981 lines) | There are four replay harnesses for one fixture format. | One `psc-testkit::Replay<T: StorageAdapter>` used by every adapter's scenario tests. |
| A10 | `psc-gdrive` and `psc-webdav` (empty crates) | They are scheduled for version 1.1 and contain no code. | Delete them now and recreate them when B15/B16 start. Structural: see Decisions needed. |
| A11 | `LocalFiles`, `FileCoordinator`, `FolderPlatform`, `PlatformServices`, `CredentialStore`, `StatusListener` traits | These are host boundaries; each is needed by a native host. | **Keep.** Check that each has at least two real implementations or a host use. |
| A12 | `psc-transport` as its own crate | Only `psc-github` uses it today. WebDAV and Drive will need it in 1.1. | **Keep** (cutting it would be reverted at B15). |
| A13 | `psc-state` (SQLite) | It owns device-local crash recovery, which is core to safety. | **Keep.** Trim only through A3 and A4. |

## Strict typing rules for the cut tasks

- No `bool` fields that change behavior. Each one becomes a two-variant enum named for the choice.
- No `Option<Option<_>>`, and no groups of `Option` fields that are only valid together. Use one enum variant per valid combination instead.
- `match` must list every variant: `wildcard_enum_match_arm` is denied (18 hits today).
- Never write `String` for a path, hash, revision or device ID once A4 lands. Use the newtypes `RelPath`, `ContentHash`, `Revision` and `DeviceId`, which parse once at the boundary.
- `#[allow]` is banned. Use `#[expect(lint, reason = "…")]` so a stale exemption fails the build.

## AI-code lint rules

**Sources** (checked 2026-12-06):

- Official documentation: the Clippy lint groups and lint configuration pages at [doc.rust-lang.org/clippy](https://doc.rust-lang.org/clippy) and [lint_configuration](https://doc.rust-lang.org/clippy/lint_configuration.html). These confirm the `pedantic` group is allow-by-default and that `excessive_nesting` does nothing until a threshold is set.
- Community sources: practitioner posts recommend denying `unwrap_used`, `expect_used`, `panic` and `todo` (already in this workspace) and adding `allow_attributes` so agents cannot silence lints. See the [DEV posts by olivia_craft](https://dev.to/olivia_craft/14-claudemd-rules-that-make-ai-write-truly-safe-rust-code-184m) and the [Hacker News thread](https://news.ycombinator.com/item?id=50477372), which cautions that full `pedantic` creates noise.
- Lint names: all lints below were checked with `cargo clippy --explain` on clippy 0.1.100.

Measured hits on 7ebd897 with the proposed set as warnings (inference, measured 2026-12-06). There were 329 distinct hits in total. The largest were:

| Lint | Hits |
|---|---:|
| `missing_errors_doc` | 86 |
| `excessive_nesting` (threshold 4) | 59 |
| `unused_async_trait_impl` | 34 |
| `too_many_lines` (threshold 60) | 33 |
| `must_use_candidate` | 26 |
| `needless_pass_by_value` | 18 |
| `wildcard_enum_match_arm` | 18 |
| `cognitive_complexity` (threshold 15) | 10 |
| `too_many_arguments` (threshold 5) | 8 |
| `struct_excessive_bools` | 2 |
| `fn_params_excessive_bools` | 1 |

Proposed workspace config (task S0):

```toml
# Cargo.toml
[workspace.lints.rust]
missing_docs = "warn"
unsafe_code = "forbid"          # psc-ffi overrides with a reasoned expect

[workspace.lints.clippy]
pedantic = { level = "warn", priority = -1 }
missing_errors_doc = "allow"    # 86 hits of doc noise; errors are typed enums
must_use_candidate = "allow"    # noise for this codebase
# AI-code guards
allow_attributes = "deny"
allow_attributes_without_reason = "deny"
wildcard_enum_match_arm = "deny"
too_many_lines = "deny"
cognitive_complexity = "deny"
excessive_nesting = "deny"
too_many_arguments = "deny"
struct_excessive_bools = "deny"
fn_params_excessive_bools = "deny"
# already present
dbg_macro = "deny"
expect_used = "deny"
panic = "deny"
todo = "deny"
unwrap_used = "deny"
```

```toml
# clippy.toml
too-many-lines-threshold = 60
cognitive-complexity-threshold = 15
excessive-nesting-threshold = 4
too-many-arguments-threshold = 5
max-struct-bools = 1
max-fn-params-bools = 0
```

**Rollout.** S0 adds the config with the new deny lints set to `warn`. It also adds a CI step that fails if the warning count goes up, a "ratchet". Each later cut task fixes the hits in the code it touches. S7 flips the lints to `deny`. This avoids one huge lint-only PR.

## Tasks for Sonnet or ChatGPT/Codex

Order matters: each task makes the next one smaller. Every task must:

- Pass `cargo test --workspace --all-features --locked`, formatting, and the required CI checks. During the explicitly approved S0–S6 warning-ratchet period, use `ci/clippy_ratchet.sh` with the existing denied lints still enforced; S7 restores `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`. Do not claim strict Clippy passed while warnings remain.
- Keep every scenario and replay test green, and never delete a safety test to save lines.
- Report the line count and branch count before and after.

| ID | Task | Tier | Expected cut |
|---|---|---|---|
| S0 | Lint config and ratchet CI step (above); no code changes beyond `allow` → `expect` | C | ~0 |
| S1 | A1: replace `Capabilities` flags with `Writes` and `Commit` enums | S | ~150 lines and many branches in core |
| S2 | A3 + A8: one error enum and core records exported through UniFFI; delete ffi copies | S | ~800 |
| S3 | A4 + A6: one `DeletionRecord`, one `Settings`, path/hash/revision newtypes | S | ~600 |
| S4 | A9: one replay harness in testkit; port GitHub, folder and memory scenario tests | S | ~1,800 |
| S5 | A2: `StorageAdapter::apply(Change)`; folder staging moves inside the folder adapter | S, then **Opus review** (sync safety) | ~1,500 |
| S6 | A7: move developer modules from ffi into the CLI; split remaining functions over 60 lines | C | ~600 |
| S7 | Flip the lint ratchet to `deny`; final count | C | — |

Expected total: about 5,500 lines of direct cuts. Splitting long functions (S6) and adding typed newtypes (S3) remove a further 2,000–4,000 duplicated checks and branches. That brings the result to the **~2x** range.

**Session prompt** (paste into a Sonnet or Codex session):

> Read AGENTS.md, then `docs/SIMPLIFICATION_REVIEW_2026-12-06.md`. Take the first `Ready` S-task on `docs/TASK_BOARD.md`. Make only that task's change. Keep all scenario and replay tests passing, and never delete a safety test. Run the required workspace tests, formatting and applicable lint gate above. Report the lines and branch tokens per crate before and after, using the counting method in the review. Update the board row.

## Decisions needed (owner)

Owner decisions 2026-12-06: **1 approved (2x)**, **2 approved (delete empty crates, task S-D)**. **3 approved (S5, with Opus review before merge)**.

1. **Target: 2x, not 4x.** Recommendation: accept 2x. 4x requires deleting tests that protect against data loss, or deleting shipped features (developer demo, the GitHub publish path).
2. **Delete the empty `psc-gdrive` and `psc-webdav` crates now?** For: less build and CI surface, and no stubs implying support. Against: `docs/ARCHITECTURE.md` §6 lists them, so the document changes. Recommendation: delete them and keep the §6 rows marked "1.1".
3. **Change the storage interface (S5)?** It changes an internal contract described in `docs/ARCHITECTURE.md` §6 and touches crash-safe deletion. Recommendation: approve it, with an Opus review before merge.

## Integration and follow-up — 2026-12-07

Prepared with ChatGPT (tier C); this is reconciliation, not independent Opus verification. The owner approved continuation before final release acceptance, preserving functionality and all safety coverage. The 2x size target is aspirational; no hard line-count release gate.

- Six branches exist: `claude/simplify-s0-lints`, `claude/simplify-s1-capabilities`, `claude/simplify-sd-empty-crates`, `claude/simplify-s2-errors`, `claude/simplify-s3-records`, `claude/simplify-s4-replay`. The last is cumulative: 13 commits ahead of baseline `7ebd897`, zero behind. Preserve these original refs.
- GitHub comparison of `7ebd897...b86a2c09`: 25 Rust files changed, 426 additions and 652 deletions, net -226 Rust lines (~1.15% of original 19,702). Estimated current 19,476 lines; not a fresh line/branch-token count. The initial cut estimates are hypotheses, not delivered savings.
- S0/S1/S-D/S2 have committed implementations, not merged or accepted. S3 consolidated deletion records only; S4 shared fixture types/settings loader only. S5–S7 are not implemented. The original experimental board marked S3 done and had a malformed combined S4/S5 row; the reconciled board supersedes that status.
- No workflow/check-run results were found for `b86a2c09` when inspected. The integration PR is the initial required CI gate. Prior main CI and PR #78 CI are baseline evidence only.
- The current ratchet baseline is 234 warnings. The script counts total warnings; a new warning could be masked by a removed one, and a decreased count only prints a notice. Review that limitation, require documented per-lint/diagnostic comparison or a stronger ratchet before acceptance; do not increase the baseline or weaken prior denied lints. S7 must restore strict enforcement.
- S1/S2/S3 require focused review of guard semantics, error mapping, unknown tombstone fields, native binding compatibility and persisted-format compatibility. S4 must retain provider-specific fault simulations rather than treating a single generic harness as the goal.
- Final checks include native macOS package/XCTest and Android AAR/emulator, all existing replay and recovery scenarios, source/lockfile/license guards, and before/after public binding inspection. Any public API or data-format breaking change needs explicit owner approval. Internal typing/settings consolidation may proceed within the existing contract; no feature cuts or new providers.
- Sonnet: finish S3 and S4 in reviewable batches after existing CI/review; then implement S5 only after prerequisites are satisfied. Opus: independently review S5 before merge; distinguish safety findings from stylistic ones. ChatGPT/Codex: S6 and S7 after S5 clearance. Preserve existing CLI behavior, host boundaries, SQLite durability and transport isolation.
- Reuse the same selected candidate for final physical/device and provider acceptance. No package release or consumer integration is authorized by this reconciliation.

Sources: GitHub branch comparison, original Opus report, cumulative branch board, selected source files and workflow definitions, and PR #78 status, inspected 2026-12-07.

## S0–S2 verification follow-up, 2026-12-07

- [Inference, repository and GitHub checks] #78 and draft #79 both remain open. #78 passed Rust workspace and PR hygiene. #79 at `82da9fa` passed Rust workspace, PR hygiene, macOS packaging, and Android packaging and emulator checks. These runs predate the staged regression tests and the API comparison.
- [Inference, source review] Guarded writes, create-only writes, atomic publication, and folder staging still follow distinct paths. The memory adapter prevents journaled-removal emulation and batch emulation from being enabled together. Consolidated errors keep the native variant and field ordering; the staged tests cover actionable errors, retry details and stable serialization codes. The tombstone round-trip test was carried forward from the existing regression branch.
- [Inference, tested with synthetic diagnostics] The S0 follow-up compares warning kind, message and primary location at corresponding source lines against the target branch. It rejects a replacement warning even if the total stays the same and accepts unchanged warnings after lines are inserted. Existing denied lints still fail Clippy. The original Rust revision for the generated SDK comparison is `7ebd897`. The comparison ignores generated documentation and whitespace-only lines.
- [Inference, first CI run] Linux exposed stale warning line numbers when Cargo reused compiled artifacts from the reference tree. The reference and candidate now use separate build directories for linting and binding generation. The Windows-compatible workspace subset and three platform-independent configuration tests passed.
- [Inference, CI] With separate build directories, workspace tests and the Clippy comparison passed on Linux and macOS. The original Swift diff exposed documentation formatting around arguments. The comparison now compares source tokens and includes the C header and module map. Three synthetic cases verified that documentation layout is ignored and type and literal changes are caught.
- [Official, checked 2026-12-07] The dependency policy flagged [RUSTSEC-2026-0649](https://rustsec.org/advisories/RUSTSEC-2026-0649.html) and [RUSTSEC-2026-0650](https://rustsec.org/advisories/RUSTSEC-2026-0650.html). The lockfile and direct requirements now use the patched serde_json 1.0.157. Its published manifest retains the MIT or Apache-2.0 license. Existing package scripts regenerate the Rust notices and inventory.
- [Untested at submission] The corrected binding comparison and patched dependency policy require a fresh CI pass. Device and live-provider evidence requires the final simplified candidate.

| Revision | Production Rust lines | Test and fixture-support Rust lines | Total Rust lines | Branch tokens |
|---|---:|---:|---:|---:|
| Original `7ebd897` | 11,326 | 8,376 | 19,702 | 3,397 |
| Integration `82da9fa` | 11,177 | 8,299 | 19,476 | 3,380 |
| Staged tests `5aac461` | 11,177 | 8,369 | 19,546 | 3,383 |

Measured from tracked `crates/**/*.rs` contents. The test column includes integration tests, inline and separate unit-test modules, and all of `psc-testkit`, including its replay tooling. Branch tokens use the same textual count as the original review. The production reduction at the staged test revision is 149 lines. The latest Rust count gains 70 lines of regression tests over the integration revision.

The owner approved S3 after S4 replay verification on 2026-12-07. S7 still awaits separate approval. The original branch tips and the work already in #79 remain the evidence for existing changes. Continue the independent S4 replay work, preserving fixture counts and provider-specific faults. S5 remains gated on S3/S4 acceptance and requires independent Opus review before merge. S6 follows S5 per the board.
## S4 replay follow-up, 2026-12-07

- [Inference, source review] All three routes share the fixture loader and ID validation, fault definitions, clock behavior, and device assertions for local bytes, errors, reports, checkpoints, conflicts and common bases. The memory and real-folder adapters continue to use the same engine driver. GitHub keeps its recorded network, provider revision translation, real local install faults, and publication and checkpoint assertions.
- [Inference, measured] The five changed test and fixture-support Rust files decreased from 2,090 to 2,073 lines and from 349 to 338 branch tokens. Production Rust remains at 11,177 lines. The S4 candidate contains 8,357 test and fixture-support lines and 19,534 Rust lines overall, including the staged contract tests and their platform gates.
- [Inference, locally verified] All 58 fixture IDs matched their filenames, and all nine GitHub exclusion entries were unchanged. The two Windows-portable parser and clock tests passed with Rust 1.100.1.
- [Inference, first CI run] The warning check caught newly nested assertions and treated shorter existing functions as new size warnings. The assertion helpers now avoid the extra nesting. Existing size and complexity diagnostics can match the same uniquely named function in the same file only when their numeric measure holds steady or decreases. Five synthetic cases verified that new, renamed, ambiguous, and worsening functions still fail.
- [Untested at submission] Scenario replay for 58 memory and 58 folder cases and 49 GitHub cases, with 31 ordinary and 18 fault-injection cases, requires the Linux and macOS workspace CI. Windows only runs the portable loader and clock checks.

## S3 settings and types follow-up, 2026-12-07

- [Inference, source review] One host validator checks file limits and reserved workspace names with the existing native error order. The native SDK and CLI share the GitHub request and repository settings. The generated settings records remain the supported SDK boundary.
- [Inference, source review] Local folder paths are validated before descriptor-relative access. Calculated content hashes, validated Git object IDs and device identifiers remain distinct where they are used internally. The existing textual comparisons and serialization remain at storage and native boundaries. No SQLite migration is needed.
- [Inference, verified on Windows] The configuration suite passed four platform-independent cases, including zero limits and case-insensitive reserved names. The staged tombstone round-trip passed and preserved unknown nested JSON metadata.
- [Inference, measured] Relative to S4, S3 adds 67 production Rust lines and 24 test Rust lines, while removing two branch tokens. The candidate has 11,244 production lines and 8,381 test and fixture-support lines, or 19,625 Rust lines in total. The count includes the compatibility regressions and preserves the method documented above.
- [Untested at submission] Full workspace, replay, native interface and package checks require CI on the S3 head. The owner requested a pause after verification of S3 and will adjust model settings before work on S5, S6 or S7.

## S5 storage mutation follow-up

- [Inference, source inspection] The internal storage trait has 11 methods, down from 19, and one mutation entry point, down from nine. The route strategy enum encodes the four supported combinations. The batch lifecycle and staged-byte inspection remain separate because one publishes a complete batch and the other reads recovery evidence.
- [Inference, source inspection] The coordinator records a pending folder removal before staging. It verifies staged bytes, rechecks local recreation, records the staged phase durably, and retires the entry only after publication. The folder adapter enforces source absence and the staged hash under coordination. GitHub still applies the guarded ref update only at batch commit. The wire, SQLite, and native SDK types stay the same.
- [Inference, measured] Relative to S3 the S5 refactor adds 44 production and 58 test/support Rust lines while reducing the storage trait surface by eight methods. The existing guarded race, staged recovery, conflict, tombstone, and batch tests remain. The synchronous adapters use a reasoned lint expectation so dropping an unpolled future cannot execute a mutation.
- [Inference, tested on Windows] The portable workspace subset and host configuration suite passed. [Untested at submission] The Linux/macOS replay, package, and binding comparison checks run against the draft.
- **Independent Opus review requested.** Focus on guard failures and concurrent source recreation, recovery from both persisted deletion phases, publication retries, GitHub atomic batches, and checkpoint durability. S6 follows completed S5 review. S7 remains gated on explicit owner approval.

## S6 measurements, 2026-12-07

| Revision | Production Rust lines | Test and fixture-support Rust lines | Total Rust lines | Branch tokens |
|---|---:|---:|---:|---:|
| S5 `b5ecbce` | 11,319 | 8,385 | 19,704 | 3,382 |
| S6 | 11,804 | 8,948 | 20,752 | 3,490 |

- [Inference, measured] The expected cut of about 600 lines did not happen. Production code grew by 485 lines. Moving the developer tools shifted code from `psc-ffi` to `psc-cli` without removing it, and splitting long functions adds signatures and parameter structs. Part of the test growth is the new S5-1 tests.
- [Inference, measured] No `too_many_lines` warnings remain on the Linux target. Clippy warnings went from 192 to 106.

