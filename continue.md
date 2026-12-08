# Continue PSC — wrap-up before Commonplace

Updated 2026-12-07. Owner approved product-first delivery and Windows/Android Commonplace alpha. Freeze optional PSC refactoring. Finish the existing integration stack and minimum Windows SDK, then make Commonplace the primary development focus. [Commonplace PR #7](https://github.com/INFORMATION89/Commonplace/pull/7) defines AL-1–AL-5. No stable release or publication approved. Same day, the owner moved the first release to Windows and Android; macOS comes later and its CI package keeps building.

## Next: resolve and integrate [#85](https://github.com/INFORMATION89/Personal-Systems-Coordinator/issues/85)

1. #78: product-first plan plus forward-port of the existing #80 serde_json 1.0.157 security fix. Prior CI failed dependency policy for RUSTSEC-2026-0649 and RUSTSEC-2026-0650; reuse the updated lockfile entry and direct dependency versions from #80 without importing unrelated changes. Require fresh passing checks before merge; no advisory exceptions.
2. #79 → #80 → #81 → #82: reconcile each against the newly merged predecessor, preserving the new roadmap and dependency fix. #80 retains individual warning checking and native API comparison; #81/#82 preserve replay coverage, settings and wire contracts. Review exact current diffs, require green checks, merge in order. Do not add another speculative stack.
3. #83: all prior automated checks passed; independent Opus S5 review still required before merge, including guarded writes, staged deletion recovery, atomic GitHub commits and checkpoint durability.
4. #84: prior Linux and native packaging passed; macOS workspace cancelled. Review S6 by actual maintainability and SDK benefit; keep useful CLI separation and safety tests, undo cosmetic function splitting where unjustified. Require passing checks and review. S7: preserve safety lint denials and regression coverage, restore sustainable strict linting; no arbitrary LOC target or blanket suppression. Do not block useful consumer work on cosmetic cleanup.
5. B21-alpha: implement minimum C# binding, Windows secure credential/coordination host and pinned native package using A2 evidence; validate on actual Windows. Retain the macOS SDK and its CI package; Mac device acceptance is deferred. Produce matched prerelease packages and checksums; private distribution requires owner approval.

## Then: real product validation

- [#86](https://github.com/INFORMATION89/Personal-Systems-Coordinator/issues/86): Windows first, Android immediately after; minimal local Markdown editor/list, safe autosave, opt-in GitHub, manual sync/status/conflicts. Local Commonplace implementation can proceed independently once its plan lands. Sync integration uses pinned verified SDK, synthetic notes and existing test resources, never real personal data initially.
- [#87](https://github.com/INFORMATION89/Personal-Systems-Coordinator/issues/87): physical Windows/Android consumer and sample acceptance (Mac acceptance deferred), B14/B19/B23/B24, independent R2/B25, B26. Google verification moved to the Drive 1.1 gate (owner, 2026-12-07); not waived. See [acceptance handoff](docs/RELEASE_ACCEPTANCE_HANDOFF.md). Owner approves publication and stable API.

Use issues for live backlog and PRs for evidence. Retain historical evidence in task board/plan and prior commits. No new providers, paid services, release, or scope change. At this writing the stack remains open; the forward-ported fix and this handoff are unverified until fresh CI. Do not mistake earlier green checks for verification of new heads.
