# Continue PSC

Updated 2026-12-07. PSC is in Phase B (Design Freeze approved 2026-11-30). Assignments are on the [task board](docs/TASK_BOARD.md). The owner's to-do list is in the [owner checklist](docs/OWNER_CHECKLIST.md).

## Words used here

- **Implemented:** the code exists on a branch.
- **Verified:** automated checks passed (CI, or recorded device runs).
- **Reviewed:** an independent reviewer read it and recorded findings.
- **Merged:** it is on `main`.
- **Released:** the owner approved PSC 1.0 and it was published. Nothing is released yet.

## Where work stands (2026-12-07)

**On `main` (merged):** all work through #77. Main is at `7ebd897`. The last [workspace run](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/47577830402) passed on Ubuntu and macOS. B11 was closed as is by the owner (#65). B14, B19, B20, B23 and B24 are merged as code and offline tests. Their live and physical checks are still open.

**Simplification stack (open, not merged).** Every PR below has green CI. Order of the stack:

| PR | Content | State |
|---|---|---|
| [#78](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/78) | Docs, targets `main` | Implemented, verified |
| [#79](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/79) | S0 to S4 integration (draft) | Implemented, verified |
| [#80](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/80) | S0 to S2 follow-up | Implemented, verified |
| [#81](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/81) | S4 shared replay harness | Implemented, verified |
| [#82](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/82) | S3 shared settings and typed internals | Implemented, verified |
| [#83](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/83) | S5 `apply(Change)` storage interface, head `b5ecbce` | Implemented, verified, reviewed |

The independent Opus review of S5 is [recorded](docs/REVIEW_S5_2026-12-07.md). It approved S5 with no blocking findings. Two small follow-ups (S5-1 test, S5-2 style fix) move into S6. That review covers the S5 diff only. It is not R2.

**Not done on any simplified candidate:** no live-provider run and no physical-device run. Earlier evidence (A4 live GitHub, emulator runs, Linux soaks) shows feasibility. It is not final-candidate acceptance.

**Machine note:** this Windows machine has no Rust toolchain and no GitHub CLI. Claude sessions here cannot build, test or open PRs. CI and Codex act as the compiler. See the [owner checklist](docs/OWNER_CHECKLIST.md#pending-owner-decisions).

## Critical path

1. **S6** (Ready): move developer-only modules into the CLI, simplify oversized functions, add S5-1 and S5-2.
2. **S7** needs explicit owner approval. It restores strict lint rules and records final metrics.
3. **Merge the stack** (owner): #78, then #79 to #83 in order.
4. **Select one candidate revision** and build the macOS and Android packages from it.
5. **Owner device and live checks** on that candidate: B19, B20, B14, B23, B24. Steps are in the [owner checklist](docs/OWNER_CHECKLIST.md) and the [release acceptance handoff](docs/RELEASE_ACCEPTANCE_HANDOFF.md).
6. **R2** final independent review (Opus), using the recorded evidence.
7. **B25** fixes and re-checks (Sonnet).
8. **B26** release clearance: notices, provider terms, GitHub App and package approvals, Google verification timing decision.
9. **Owner release approval** for PSC 1.0.

Do not certify the pre-refactor code. Do not publish or start production Commonplace integration before the release gate.

## Who does what next

| Work | Best fit |
|---|---|
| R2 final review; reviews of S-tasks that touch sync safety | Opus (review only) |
| S6 fixes, B25 fixes, device-test procedures and evidence write-ups | Sonnet |
| CI-verifiable tier C coding and docs | ChatGPT/Codex |
| Signed Mac, physical phone, live GitHub, credentials, approvals, merges, release | Owner |

Tier assignments stay as set in the [implementation plan](docs/IMPLEMENTATION_PLAN.md) and the task board. If your tool does not match the tier, stop and tell the owner.

## Keep in mind

- Reuse the owner's existing test resources. Do not recreate them. Keep account names, emails, tokens and repository names out of the repository.
- The B26 Google consent-verification requirement conflicts with the approved "Drive in 1.1" decision. It is not waived until the owner approves. See the [owner checklist](docs/OWNER_CHECKLIST.md#pending-owner-decisions).

## Phase A evidence

- **A2, complete:** [PR #10](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/10) merged. Swift, Kotlin/JVM, and C# passed the standalone Rust binding checks. The [architecture evidence table](docs/ARCHITECTURE.md) records the tested platforms and remaining gaps.
- **A4, complete:** [PR #12](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/12) records the live GitHub experiment. Device sign-in worked; direct bootstrap on a non-default branch succeeded; two files landed in one commit; and a stale update returned HTTP 422 without replacing the winner. Compare reported 300 of 301 paths, while a complete tree read found all 301. One immediate read matched with and without `no-cache`.
- **A4 size check:** The owner-run Mac probe returned HTTP 201 with a blob SHA for the small Base64 control, 10 MB, and 30 MB. The 60 MB request returned HTTP 422 without a SHA. [PR #13](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/13) records the results.
- **A1/A5, complete:** [A1](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/14) verified same-project desktop access and observed isolation across projects. [A5](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/15) verified the checksum, found no strong ETag for a conditional write, and found zero list matches for a browser-uploaded file in the short observation window.
- **A6, A8 and R1, complete.** [PR #16](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/16) reconciled the experiments with the design. [PR #17](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/17) added deterministic offline scenarios and validation. [PR #19](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/19) recorded the design review and its sync safeguards.

Keep account identifiers and credentials out of repository handoff notes. Record evidence in the experiment report and refresh the main README at major milestones.
