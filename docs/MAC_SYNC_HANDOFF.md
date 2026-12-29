# Mac sync handoff: what PSC still needs before Commonplace syncs on a Mac

**Status:** plan, written 2026-12-21. Nothing in it is approved or merged by this document.
**Since then (2026-12-29):** #94 is merged and Commonplace has Mac sync on its `main` (Commonplace #63, #68). The tables below describe 2026-12-21. The Windows and Android pin bump (C1) is still open. Current state: [continue.md](../continue.md).
**Prepared with:** Claude Opus 5.5, at the owner's request. Documentation only.
**Baseline:** PSC `main` at `4f9e9de`. Commonplace pins PSC `1107ca2` (Commonplace `docs/PSC_SDK.md`).
**Goal:** Commonplace's Mac app syncs its notes through PSC with the same behaviour as the Windows and Android apps. The owner wants this in the week of 2026-12-28, after PSC #94 merges.

## Where things stand

| Item | State on 2026-12-21 |
|---|---|
| [#94](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/94) AL-5 sync safety | Draft. Head `4124c4f`. All six checks passed on 2026-12-14, including the macOS jobs after a rerun. Two independent Opus reviews: the last one (2026-12-14) found F1 and F2 fixed and asked for nothing more. Waits for the owner's merge. Adds state migration 004, which only runs forward: an older PSC refuses the newer database. |
| [#92](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/92) Android CI downloads | Draft, clean. Retries Maven and NDK downloads. Also rewrites `continue.md` and the task board, which are out of date (both dated 2026-12-07). Not needed for Mac sync. |
| macOS Swift package (B19) | On `main`. `bindings/macos/build-package.sh` builds a universal static XCFramework (arm64 and x86_64) and a Swift package with `KeychainServices`, `ManagedFileCoordinator` and `BrowserHandoff`. CI builds it and runs `swift test` on each PR that touches `crates/psc-ffi`, `bindings/macos` or `Cargo.lock`. Signed Keychain and live GitHub checks were never run; the owner deferred Mac device checks on 2026-12-07. |
| Windows and Android in Commonplace | Synced through PSC `1107ca2` since Commonplace #13 merged on 2026-12-19. The apps work around five PSC gaps (Commonplace D-025 to D-030). #94 fixes two of them. |
| Commonplace's Mac app | Evaluation build only: it opens `~/Library/Application Support/Commonplace Evaluation` and refuses the real library. Development builds are ad-hoc signed and not sandboxed (Commonplace D-052). It has no sync code. |
| Commonplace's Mac sync plan | The Mac-first plan (batches M1 to M5) was on branch `claude/dazzling-galileo-7fiamy`, which no longer exists. Commonplace `main` has no M4 text, and its plan still says not to restart the Mac-first sequence. The pin-bump steps for after #94 exist only on Commonplace branch `claude/al-5-beta-prep` (`docs/HANDOFF.md`, "When PSC #94 merges"). |

## What Commonplace's Mac sync needs from PSC

1. **#94 on `main`.** Without it, a note deleted before a disconnect comes back after reconnecting, and a dropped connection reads as a storage error. The Mac app would have to copy the D-025 and D-029 workarounds that #94 retires.
2. **A Swift package built from the same commit Commonplace pins.** The package and its CI job already exist. Commonplace has to build it in its own Mac CI job, the way it already builds the Windows and Android packages from `PSC_REVISION`.
3. **A Keychain that works in Commonplace's Mac build.** `KeychainServices` stores the GitHub credential in the data protection keychain (`kSecUseDataProtectionKeychain`). Apple's [TN3137](https://developer.apple.com/documentation/technotes/tn3137-on-mac-keychains) (official documentation, read 2026-12-21) says macOS builds the data protection keychain's access groups from code-signing entitlements that a provisioning profile must authorize. Commonplace's ad-hoc signed build has no profile, so saving the credential may fail with error -34018. Inference from the documentation; untested.
4. **PSC and Commonplace's core linked into one app.** PSC's Mac package is a static library; Commonplace's core is a dynamic library (`libcommonplace_ffi.dylib`). Commonplace D-052 chose that split for this case. Both carry their own Rust standard library and their own UniFFI symbols, prefixed with their crate names. Inference; nobody has built the two together yet.
5. **Mac back in PSC's alpha scope.** PSC's docs still say Mac acceptance is deferred (`continue.md`, task board B19). That needs the owner's word, then a one-line doc change.

Not needed for Mac sync. The Mac app can use the same workarounds as Windows and Android until these land:

- A "resolved" call or an id per conflict (Commonplace D-026).
- Indexing a conflict copy when PSC writes it (D-027).
- Checking Stop and the time budget during the final batch upload (D-028).
- Android's own certificate check (D-024). It affects Android only; macOS uses the system trust store through `rustls-tls-native-roots`.
- Live GitHub checks (B14), R2, B26, the stable release.

## Shortest path

**Who:** Agent means a Claude Code or Codex session. **Owner** means you: a review, a merge, a choice or a check on your own device. Tasks on the same line letter can run at the same time.

### Week of 2026-12-21: PSC ready

| # | Task | Who | Done when |
|---|---|---|---|
| A1 | Bring #94 up to date with `main` (merge, not rebase), mark it ready for review and let CI run once on the new head. `main` gained only documentation since the last run (#95). | Agent | All six checks pass on the new head. No code change. |
| A2 | Merge #94. This approves state migration 004. | **Owner** | #94 is on `main`. Record the merge commit; it becomes Commonplace's new pin. |
| A3 | Decide that the Mac joins the private alpha as a third client, syncing the evaluation library with synthetic notes and the test repository. Then update `AGENTS.md`, the task board and the integration guide to say so. | **Owner** decides, Agent writes | One docs PR in PSC; no code. |
| B1 | Keychain check (parallel with A1 to A3). Build the PSC sample (`swift run PSCSample`, see `bindings/macos/README.md`) signed the same way as Commonplace's Mac app, and try to save and read one dummy credential. Try a second build signed with a free Apple ID "Personal Team" development profile in Xcode. | Agent prepares the steps, **Owner** runs them on the Mac (about 15 minutes) | You know which signing works. If neither works, go to decision 2 below. |
| B2 | Link check (parallel). In a Commonplace branch, add the PSC Swift package next to the core in the Mac app, call one PSC function and one core function, and run the Mac CI job. | Agent | Commonplace's Mac CI job builds and the logic tests pass with both libraries linked. Nothing ships. |

### Week of 2026-12-28: Commonplace Mac sync (M4)

These tasks are Commonplace work. They are listed here so the PSC side stays in step.

| # | Task | Who | Done when |
|---|---|---|---|
| C1 | Pin bump on Windows and Android, as written on Commonplace branch `claude/al-5-beta-prep` (`docs/HANDOFF.md`, "When PSC #94 merges"): new `PSC_REVISION`, Windows package version, Android package version, the returning-note tests flipped to expect the note to stay deleted, and the wording for a dropped connection. | Agent | Commonplace CI passes on all jobs. |
| C2 | Check the returning-note fix on the Pixel (section 2 of the Pixel checklist on the same branch). | **Owner** | The deleted note stays deleted after disconnect and reconnect. |
| C3 | Mac sync controller, following Commonplace `docs/specs/SYNC_CONTRACT.md`: one `ManagedFileCoordinator`, sync on the writer queue, connect with GitHub's device flow, status, conflicts screen, bulk-delete approval and error wording. Port the Windows `SyncTests.cs` cases by name. Build the PSC package in the Mac CI job from `PSC_REVISION`. 🔒 Needs an independent review. | Agent, then an independent review session | Ported tests pass in CI; the review finds no blocking issue. |
| C4 | Mac and Pixel against the test repository: connect, edit on both, offline edits, a conflict, a delete and a restore. Credentials survive quitting the Mac app. | **Owner** | Notes match on both devices and nothing is lost. Record the PSC commit, macOS version and signing used. |
| C5 | Merge the Mac sync PR. | **Owner** | Commonplace `main` syncs on Mac. |

If #94 is still unmerged on 2026-12-27, C3 can start against #94's head with a temporary pin, but C4 and C5 wait. That is the point where the break plan makes Mac sync a stretch goal.

## Decisions for the owner

1. **Merge #94** (task A2). It changes the device-local database format; an older PSC build refuses the new one, which fails safe. Recommendation: merge. Both reviews are done and CI passed.
2. **How the Mac build signs for the Keychain**, only if B1 shows the ad-hoc build fails:
   - Free Apple ID Personal Team profile: no cost, profiles expire and need renewing in Xcode. Whether it grants the keychain entitlement on macOS is untested.
   - Apple Developer Program: USD 99 a year (paid service, owner approval). Also needed later to sign and notarize Commonplace for anyone else.
   - A development-only option in PSC that uses the older file-based keychain: no cost, but it changes PSC's credential code, so it needs its own reviewed PR, and macOS may ask for the login password after each rebuild.
   Recommendation: run B1 first. If the Personal Team works, use it for the alpha and decide on the paid program when Commonplace is ready for other people.
3. **Mac in the private alpha** (task A3), with the evaluation library and synthetic notes, not your real notes. Real notes on the Mac stay a separate approval after C4.
4. **Wording for a dropped connection** after the pin bump (C1). The AL-5 handoff suggests "Couldn't reach GitHub. Check your connection." in place of "GitHub returned an error. Try again later."
5. **What to do with #92.** It is not needed for Mac sync. Merging it after #94 fixes flaky Android CI and refreshes `continue.md`; its `continue.md` should then point to this plan.

## Risks

- B1 and B2 test assumptions nobody has checked. If either fails, Mac sync moves by however long the fix takes; the Keychain fallback alone is a reviewed PSC code change.
- Your reviews and merges set the pace. A2, C2, C4 and C5 are yours, and C3 needs an independent review.
- The macOS CI job has stalled on runner availability before (#94, 2026-12-14). A stall is an infrastructure problem; rerun it once and say so in the PR.
