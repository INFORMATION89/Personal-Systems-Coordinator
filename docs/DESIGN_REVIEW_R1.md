# R1 Design Freeze review

Reviewed 2026-11-30 against `main` at `b7b5ab7`. A6 ([#16](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/16)), the manual conflict decision ([#18](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/18)), and A8 ([#17](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/17)) are merged.

## A8-R and first-release scope

The 33 fixtures passed [schema validation](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/46452773034) and [PR hygiene](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/46452801411). The conflict fixtures cover an occupied conflict-copy name, interruption during upload, and interruption after upload before checkpointing. The expected file maps retain both edits and rule out extra copies after retry. B1 adds the runner and later Phase B steps exercise the engine.

The release plan and decision register agree on GitHub and local folders in v1, with a GitHub ceiling of 30,000,000 bytes per file. Drive and WebDAV are planned for v1.1; Drive writes remain subject to the conditional-update evidence in Architecture §11. A2 supports the Swift and Kotlin UniFFI direction. Android packaging and device tests remain Phase B acceptance work.

## Findings to resolve before Freeze

| Finding | Risk | Closure |
|---|---|---|
| Folder write preconditions (§5.2, §6) | Temporary-file rename prevents a partially written file. A competing writer can still change the destination between the revision check and rename. The same risk applies to replacing a local file after download if the editor saved meanwhile. | Document the coordination guarantee and its limits. Where a reliable precondition is unavailable, preserve both versions or report the conflict before a destructive write. Add Phase B acceptance cases for a destination changing during replacement and conditional delete. |
| Interruption between deletion and its tombstone (§5.2 steps 7–9) | The file can disappear before its deletion record is durable. A retry then sees a missing file and must not interpret that absence as an authorized deletion. The existing delete fixture assumes success and the crash fixtures do not stop at this boundary. | Specify how a pending deletion survives a restart. Commit the file removal and tombstone together where supported. For the folder route, define the recoverable ordering and how a retry handles a changed or ambiguous target. Require a scenario with interruption at this boundary and a second device that subsequently syncs. |

The review recommends retaining both v1 routes with these safeguards. The open work is to make the safety rules precise enough to implement and test. Final approval and the entry in the decision register belong to the owner.

## Evidence

Reviewed [architecture §§5–7](ARCHITECTURE.md), [integrity rules §5](../RULES.md), the [decision register](DECISIONS.md), [configuration](../spec/CONFIG.md), [errors](../spec/ERRORS.md), [fixture contract](../spec/FIXTURES.md), and [scenario coverage](../fixtures/README.md). No sync engine, device, or provider run was performed for this review.
