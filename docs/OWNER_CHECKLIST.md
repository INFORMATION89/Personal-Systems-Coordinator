# Owner checklist

**Prepared:** 2026-12-07 by Claude Code Sonnet. Human review pending.
**Purpose:** one place for everything only the owner can do before PSC 1.0. Technical detail stays in the linked documents.

## Read this first

- **Nothing on this list has been run on a simplified candidate.** No live-provider check and no physical-device check has been run since the simplification work. Earlier results are listed below as "already exists". They show the idea works. They are **not** final-candidate evidence, and they must not be reported as such.
- Run the checks below **after** the stack is merged and one candidate revision is chosen. Use that one revision for every check.
- Use synthetic data only. Reuse the existing test resources; do not create new accounts or apps. Never put account names, emails, tokens, codes, repository names or personal paths in a report.
- A failed or skipped check stays open. Do not weaken a gate to close it.
- Copy the evidence table from the [release acceptance handoff](RELEASE_ACCEPTANCE_HANDOFF.md#evidence-record-copy-for-each-check) for every check.

## Order of work

1. Decide the items in [Pending owner decisions](#pending-owner-decisions).
2. Merge the stack and choose the candidate revision.
3. Download or build the macOS and Android packages from that revision. Check the SHA-256 file. See the [release procedure](../release/README.md).
4. Run B19, B20, B14, B23, B24 (below).
5. Opus runs the final review (R2). Sonnet fixes what it finds (B25).
6. B26 approvals and your release decision.

## Gates

### B19. Signed Mac host and Keychain

**You do:** run the Mac sample from the candidate package on a Mac, signed with the Keychain entitlement. Follow the [Mac package guide](../bindings/macos/README.md). Sign in to GitHub with the test App. Quit and reopen the app. Sign out, then check that access is gone.

**Already exists (not final evidence):** the Swift package builds and its XCTest passes in CI (#51). Real Keychain use with a signed host has never been run. The A4 live GitHub experiment (#12) showed device sign-in works in principle.

**Record:** sign-in worked or not; the sign-in is still there after restart; sign-out and revocation behave correctly. Never record credential values.

### B20. Physical Android phone and Keystore

**You do:** install the debug sample from the candidate Android package on a real arm64 phone. Sign in to GitHub with the test App and sync a note. Follow the [Android guide](../bindings/android/README.md).

**Already exists (not final evidence):** the Android package builds in CI. The three sample tests passed on arm64 and x86_64 emulators (API 36) with the real Keystore and WorkManager (#52). An emulator is not a phone. No physical phone has run this.

**Record:** phone model class and Android version, debug build, sign-in result, sync result, and whether the sign-in survives an app restart.

### B14. Live GitHub checks

Run the five checks in [B14 live validation](B14_LIVE_VALIDATION.md). Use the private test repository, a dedicated branch and separate local state for two devices.

| # | Check | Pass looks like |
|---|---|---|
| 1 | Sign in with the GitHub App device flow. Initialize an empty test repository from two device states at once. | Private repo with write access is accepted. Missing credentials give a message with no provider data. Both devices see the same workspace ID. |
| 2 | Sync a nested note, fetch it on the other device, delete it, confirm if asked, sync again. | The note path and its deletion record change in one commit. The second device deletes only after it sees the record. |
| 3 | Edit the same note on both devices and sync in turn. | Both versions survive. Base and branch tip match after publishing and after a retry. |
| 4 | First sync of 150 or more small notes plus one non-text file, including CRLF line endings and a leading byte-order mark. | Bytes match exactly. Few write requests. A refusal reading `incomplete` is a failure: report it and set `github_inline_content_max_bytes` to 0 while it is studied. |
| 5 | Revoke the test App authorization. | The host asks for sign-in again. Record only redacted error codes. Do not try to force a rate limit. |

Do check 5 last, or sign in again before continuing, because revocation breaks the other checks.

**Already exists (not final evidence):**
- A4 live experiment (#12, #13): device sign-in worked; a first write to a non-default branch worked; two files landed in one commit; a stale update returned HTTP 422 and did not replace the winner; a compare call reported 300 of 301 paths while a full tree read found all 301; uploads of 10 MB and 30 MB succeeded and 60 MB failed.
- 49 of the 58 shared scenarios replay offline against synthetic GitHub replies. These do not touch the real service.
- Inline small-text publishing (#67) and the tree-size cap (#64) are merged, and check 4 is their first live test.

**Record:** each check pass, fail or not run; commit IDs on the test branch; file counts; write request count for check 4. Keep the repository name out.

### B23. Two-device convergence (Mac and phone)

**You do:** follow the [two-device protocol](B23_ACCEPTANCE.md). Both devices use the same candidate revision and the same test workspace. Seed a note, a layout file and a PNG. Edit the same note offline on both, reconnect one device at a time, then sync again.

**Already exists (not final evidence):** the automated two-device test runs in CI on the public Rust API with real folders. It does not use live GitHub or real devices.

**Record:** both note versions are kept (one as a conflict copy), layout and PNG are unchanged, and a final sync changes nothing. Note both device OS versions and the candidate revision.

### B24. Physical phone and live provider measurements

**You do (with Sonnet's written procedure):** on the phone and against live GitHub, measure sync time, request count, recovery after a controlled interruption, file integrity, and battery use. State the method and the time window used for battery.

**Already exists (not final evidence):** automated recovery tests are on main (#55 to #59). Seeds 24, 1 and 73 passed 72 timed kills on macOS arm64. Linux container soaks of 128 and 512 notes passed (2026-12-05). A Linux container timing report exists (512 notes first upload 482 ms; 20 MiB image upload 78 ms). Those timings are local disk only. They say nothing about a phone, the network, battery or GitHub request volume.

**Record:** actual numbers and limits. Do not present container timings as phone performance.

### B26. Release approvals

You decide, with Sonnet preparing the material:

- Public GitHub App and its consent text.
- Provider terms check for a paid Commonplace.
- Package metadata and publication (including the proposed stable package policy from B22).
- Notices: one gap is known. The libffi revision inside the JNA library is not stated in the Android package. The notice text from the JNA 5.18.1 tag is used and the gap is recorded.
- The Google verification question (decision (c) below).
- Your final release approval.

**Already exists:** release notes draft, dependency lists, license notices and checksummed review bundles are on main (#56, #60 to #76). Signed device evidence and the approvals above are still open.

## Pending owner decisions

### (a) Merge the #78 to #83 stack

All six PRs have green CI. Order: #78 into `main`, then #79, #80, #81, #82, #83. #79 is a draft. Mark it ready first. The independent Opus review of S5 found no blocking issues.

- **Pro:** the simplified code becomes the base for all further work.
- **Con:** large change set; the live and device checks have not run on it yet.
- **Recommendation:** merge, then run the live and device checks on the merged revision.

### (b) Approve S7

S7 restores strict lint enforcement and records final metrics. It waits for S6 and for your approval. S6 is Ready and does not need an approval.

### (c) Google consent verification versus Drive in 1.1

**The conflict:** you decided that Google Drive moves to version 1.1. B26 in the plan still lists "Google consent screen verification" as part of release preparation for 1.0.

**Proposal** (from the [release acceptance handoff](RELEASE_ACCEPTANCE_HANDOFF.md#owner-decision-still-required)): move the Google verification requirement to the 1.1 Drive release gate. Keep every GitHub 1.0 requirement: consent text, provider terms, approvals.

| | |
|---|---|
| Pro | 1.0 has no Google code, so no Google verification applies to it. This removes a long outside wait from the 1.0 date. Verification then happens when Drive work actually starts. |
| Con | 1.1 can be delayed by Google's review time. The Google work cannot be done in parallel with 1.0 sign-off unless you start it early. |
| Alternative | Keep verification as a 1.0 prerequisite. Safe but slows 1.0 for a feature it does not ship. |
| Recommendation | Move it to the 1.1 gate, and submit verification early in 1.1 planning. |

**This is NOT waived.** Until you approve the move, the requirement stays on the 1.0 list. Docs and the plan have not been changed.

### (d) Tools on this Windows machine

This machine has no Rust toolchain and no GitHub CLI. Claude sessions here cannot compile, run tests or open PRs.

- **Option 1:** install Rust with `rustup` (the project pins its version) and the GitHub CLI. Sessions can then build, test and open PRs locally.
- **Option 2:** keep CI and Codex as the compiler, as now.

| | |
|---|---|
| Pro (1) | Faster fixes. Failures are found before CI. PRs open without you. |
| Con (1) | Setup time. Android and macOS builds still need Android tools and a Mac. |
| Pro (2) | Nothing to install. |
| Con (2) | Every change waits for CI. You open PRs by hand (see (e)). |
| Recommendation | Option 1. |

### (e) Open pull requests from pushed branches

Without the GitHub CLI, a session can push a branch but cannot open the PR. Open it yourself with this link. Replace `<base>` and `<head>` with branch names:

`https://github.com/INFORMATION89/Personal-Systems-Coordinator/compare/<base>...<head>`

Then fill in the PR template. Open PRs from the branch you want reviewed, and target the branch named in the task.

## Sources

Repository documents linked above and the S5 review, checked 2026-12-07 (documentation in this repository; no new experiments were run for this checklist). Status claims about CI come from the coordinator's report of 2026-12-07.
