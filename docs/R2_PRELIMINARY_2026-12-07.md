# R2 preliminary review — 2026-12-07

**Reviewers:** Claude Code (Opus) subagent, read-only; findings R2-P-1 and R2-P-2 re-traced by the coordinating Opus session. Neither wrote the code under review.
**Revision:** `b5ecbce` (simplification candidate through S5). **Method:** code reading only; no Rust toolchain on the review machine, so nothing was compiled or run. "Confirmed" means the code path was traced by hand, not executed.
**Status:** preliminary. R2 stays open until it is repeated on the final candidate together with the B14/B19/B20/B23/B24 evidence.

## Owner summary

The core safety design holds: guarded writes, conflict copies before replacement, deletions staged instead of erased, atomic SQLite commits with `synchronous=FULL`, redacted tokens, bounded HTTP. One significant gap: if a file vanishes from GitHub or the shared folder **without** a deletion record, PSC correctly keeps the phone/Mac copy, but then silently stops uploading later edits to it and never tells the app. Three medium issues: a deletion approval can approve a different batch than the one shown to the user; GitHub sign-ins are never refreshed (re-sign-in roughly every 8 hours); and SQLite has no busy-wait, so a status check during a sync can fail the sync.

## Earlier interim findings (REVIEW_B12-B14) re-checked

#1, #2, #3, #5, #7 fixed. #4 moot (refresh is never called, see R2-P-3). #6 (force-push rewind) still open and undocumented, see R2-P-6.

## Findings

| ID | Severity | Status | Finding | Location | Fix direction | Regression test |
|---|---|---|---|---|---|---|
| R2-P-1 | High | Confirmed (twice) | Local edit is never uploaded when the remote file is absent and no active tombstone matches; `classify` returns `Deferred`, which is dropped (`Change::Deferred => {}`) and not reported. Triggers: manual deletion on GitHub/folder; a tombstone with `deleted_at` earlier than the reader's `last_sync_at` (cycle overlap or clock skew). Contradicts ARCHITECTURE §5.1 "Changed + Deleted → keep and re-upload". | `psc-core/src/sync.rs` `classify` (`_ => Change::Deferred`) and reconcile loop; `sync/deletion.rs` `DeletionHistory` filter `deleted_at >= last` | Local ≠ base and remote absent → upload with `WriteGuard::Missing` regardless of tombstone. Local = base and remote absent without tombstone → report it (new report field). Replace the `deleted_at >= last_sync` filter with an overlap margin or per-path evidence. | Fixtures: remote deleted without tombstone + local edit → uploaded; tombstone slightly older than `last_sync_at` → applied or reported, never silent. |
| R2-P-2 | Medium | Confirmed (twice) | `confirm_pending_deletions` approves whichever batch is recorded at confirm time, not the batch the user saw. | `psc-state/src/lib.rs` (`UPDATE scope SET deletion_confirmed = 1 WHERE slot = 1 AND deletion_batch IS NOT NULL`); `psc-ffi/src/api/mod.rs` | Return the batch fingerprint in `ConfirmationRequired`; require it in confirm and update only that batch. **Public SDK signature change → owner approval.** | sync→CR(A); more deletions; sync→CR(B); confirm(A) → B still needs confirmation. |
| R2-P-3 | Medium | Confirmed (subagent) | Refresh tokens are stored but never used; an expired GitHub App user token forces a new device sign-in. | `psc-ffi/src/api/github.rs` credential lookup; `psc-transport/src/auth.rs` `DeviceSignIn::refresh` has no product caller | Refresh before use and on 401; persist the rotated pair before use; failed refresh → `auth_expired`. | Fake token endpoint: expired access + valid refresh → refreshed and saved, no device flow. |
| R2-P-4 | Medium | Config confirmed; contention effect not run | No `busy_timeout`, rollback journal: host reads during `commit_progress` can return SQLITE_BUSY → `storage_error`. | `psc-state/src/lib.rs` `prepare_connection`; `inspection.rs` | `journal_mode=WAL` (keep `synchronous=FULL`) and a bounded `busy_timeout` from settings on every connection. | Hold a read via `StateInspection` while committing → commit succeeds. |
| R2-P-5 | Medium | Untested risk | `reqwest` `rustls-tls-native-roots` may not find the Android system trust store; no physical/emulator GitHub HTTPS run exists. | `psc-transport/Cargo.toml` | Verify first on the emulator; if it fails, use `rustls-platform-verifier`. | Instrumented HTTPS GET on Android. |
| R2-P-6 | Low–Medium | Path confirmed | Force-push rewind looks like remote edits; files with local = base are downgraded to older content. | `sync.rs` `classify` Download arm; `psc-github` publish | Detect a tip that does not descend from the checkpoint; preserve copies or require confirmation. At minimum document it. | Checkpoint C2, tip rewound to C1 → no silent downgrade. |
| R2-P-7 | Low | Confirmed (subagent) | Remote files with non-portable names (e.g. `:`) are skipped without a report entry. | `sync.rs` policy filter; `scanner.rs` | Add to `unsupported_files`. | Remote `a:b.md` → reported. |
| R2-P-8 | Low | Confirmed (subagent) | Downloaded blob bytes are not checked against their Git SHA. | `psc-github/src/lib.rs` blob read | Verify `sha1("blob <len>\0"+bytes)`. | Tampered content → `Incomplete`. |
| R2-P-9 | Low | Confirmed (subagent) | OAuth token responses are capped at the 50 MB file limit. | `psc-ffi/src/api/github.rs` `AuthClient::new` | Small dedicated cap from config. | Oversized token body → `BodyTooLarge`. |
| R2-P-10 | Info | Untested | No case-folding/Unicode-normalisation collision detection. Guarded installs should prevent loss; repeated cycles untested. | scanner, rooted, GitHub insert | Detect and report collisions. | macOS fixture with `A.md` + `a.md`. |
| R2-P-11 | Info | — | Disconnect removes the local credential but does not revoke it at GitHub; GitHub App user tokens reach every repository the App is installed on. | `psc-ffi/src/api/mod.rs` disconnect | Document; give hosts a revoke link. | — |

## Not covered yet

Conflict-copy publication internals, folder metadata/tombstone merging in depth, workspace registry parsing, checkpoint `changed_paths` semantics, native file coordinators and browser hand-off, UniFFI callback exceptions, Gradle licences, `Cargo.lock` advisories (no tool), developer modules (moving in S6), and all live/device evidence.

## Routing

B25 fixes go to Sonnet after S6, each with its regression test, then an independent Opus re-check. R2-P-2 needs owner approval (public SDK change). R2-P-5 should be checked on the Android emulator before any dependency change.

## B25 status

B25 addresses R2-P-1 to R2-P-4 (see the B25 pull request). The independent Opus review of B25 asked for changes, recorded with the follow-up fixes in `REVIEW_B25_2026-12-07.md`; its re-check is pending. R2-P-5 remains an untested Android emulator check. R2-P-6 to R2-P-11 are not changed by B25. That re-check is still required before R2 closes.
