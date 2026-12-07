# PSC release acceptance handoff

**Status:** prepared 2026-12-07; acceptance pending.  
**Prepared with:** ChatGPT, tier C documentation; human review pending.  
**Baseline:** main `7ebd8977f684d1a5baf8d07c2b32978a8ae08938`; [Rust workspace CI](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/47577830402) passed Ubuntu and macOS. Use a single selected source revision for the native packages and evidence; this baseline is not an approved release.

## Before testing (owner or Sonnet on owner devices)

Owner-approved 2026-12-07 staged path: integrate reviewed baseline, private alpha, Windows/Android Commonplace consumer, private beta, then stable approval. Bring forward the minimal Windows package/credential host (B21-alpha) and retain existing signed Mac and Android acceptance. Use synthetic notes and record source revision; early evidence is not final candidate certification.

Complete and verify the [pre-release simplification track](SIMPLIFICATION_REVIEW_2026-12-06.md) before certifying a final source revision. Recover existing physical test evidence now, but repeat only checks invalidated by the refactor; do not present older evidence as final candidate acceptance.

- Reuse the owner-reported private test repository, test GitHub App, dedicated test GitHub account and existing Google test resources. Confirm only missing items in [A0b](agent-guides/TEST_RESOURCES_FOR_OWNER.md); do not recreate accounts or ask for credentials in chat. A1/A4/A5 experiment evidence is already on main ([handoff](../continue.md)).
- Choose and record a candidate source revision, obtain matching macOS and Android review bundles or build them locally per [release procedure](../release/README.md), verify SHA-256 checksums and use a signed Mac host with the required Keychain entitlement. Install the debug Android sample on a physical arm64 phone. Never treat emulator results as physical acceptance.
- Use synthetic data in a dedicated test branch and disposable local state; preserve existing test evidence and do not delete or reset an existing workspace without owner permission. Keep account identifiers, tokens, authorization codes, personal paths and file contents out of shared reports.

## Acceptance sequence

| Gate | Procedure | Evidence needed |
| --- | --- | --- |
| B19 signed Mac host | [Mac package guide](../bindings/macos/README.md) and GitHub sign-in on the signed host | Sign-in, secure credential persistence across restart, sign-out/revocation behavior; record results without credential values. |
| B14 GitHub live | [Five live checks](B14_LIVE_VALIDATION.md) | Initialization race; nested note and guarded tombstone; divergent edit and retry; 150+ small notes and one binary including CRLF/BOM byte checks and request count; revocation. Coordinate revocation after B23/B24 or reauthorize before continuing. |
| B23 native convergence | [Two-device protocol](B23_ACCEPTANCE.md) | Mac and phone use the same revision and test workspace, seed note/PNG/layout, edit offline, reconnect, verify both note versions and unchanged files, then zero-change sync. |
| B24 remaining recovery and scale | [Recovery evidence](B24_RECOVERY_TESTS.md) | Physical phone and live provider timing, request counts, recovery after controlled interruption, file integrity and battery measurement method/window; report actual results and constraints, not cloud timing as phone performance. |
| R2 / B25 | [Implementation plan](IMPLEMENTATION_PLAN.md) | Independent Opus review and finding dispositions; Sonnet fixes and re-checks where needed. |
| B26 / Release | [Release procedure](../release/README.md) | Exact package/inventory match, embedded notices (libffi revision gap), provider terms, GitHub App and package metadata approvals, Google verification timing decision, explicit owner release approval. |

All rows are **pending final evidence**. A failed or unavailable check remains open; do not weaken the gate or repeat live requests without a reason.

## Evidence record (copy for each check)

| Field | Value |
| --- | --- |
| Task / scenario | |
| Date and source revision | |
| Device / OS / signed or debug build | |
| Synthetic workload / file count | |
| Expected vs observed outcome | |
| Byte integrity / conflict / deletion result | |
| Duration / request count / battery method (if applicable) | |
| Redacted failure code / limitations | |
| Result: pass, fail, or not run | |

Record commit IDs and approved non-sensitive evidence in the relevant B14/B23/B24 documents; keep account identifiers and credentials local. Run only checks needed to close these gates. No new registrations, paid usage or releases are authorized.

## Independent R2 review brief (Opus)

Review the selected revision independently against [architecture](ARCHITECTURE.md), [rules](../RULES.md), [decisions](DECISIONS.md), the public contracts and actual implementations. Focus on authentication and revocation, Keychain/Keystore handling, redaction, least privilege, untrusted provider paths and metadata, guarded writes and conflict preservation, deletion/tombstone safety, crash recovery and checkpoint durability, bounds/retries, and dependency/license evidence. Review the B14/B23/B24 results when available; distinguish confirmed bugs from untested assumptions. Report severity, file/line evidence, reproducible failure, recommended fix and required regression test. Do not implement, approve the release, or mark R2 done on the basis of this brief.

## Owner decision still required

The approved first release is GitHub and local folders on macOS and Android; Drive is 1.1 ([decision register](DECISIONS.md)). B26 still lists Google consent verification. Proposal: move that requirement to the Drive 1.1 release gate while retaining all GitHub 1.0 consent, provider terms and approval requirements. Alternative: retain it as a 1.0 prerequisite. The proposal does not change the plan or waive verification until the owner explicitly approves.

## Client integration

Commonplace is the lead client. Before PSC 1.0, use a pinned private alpha SDK in [Commonplace AL-1–AL-5](https://github.com/INFORMATION89/Commonplace/pull/7) on Windows and Android. Use [integration guide](APP_INTEGRATION.md) and [Commonplace integration contract](INTEGRATION_COMMONPLACE.md). Test local create/edit/rename/delete, offline autosave, opt-in GitHub, manual sync/status, both offline versions recoverable, guarded deletion, restart recovery, zero redundant content transfers after convergence, and safe disconnect. Existing Mac/Android acceptance remains required. No consumer code is changed here.

Sources: repository documents linked above and main CI, checked 2026-12-07; owner-reported resources are not independently inspected. No new device/provider experiments were performed for this handoff.
