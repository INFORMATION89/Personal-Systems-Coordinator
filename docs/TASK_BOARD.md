# Task Board

**What this is:** the live list of who does what next. Agents read it to find their next task; the owner reads it to see progress. The steps themselves are defined in [Implementation plan](IMPLEMENTATION_PLAN.md); this board only tracks status.

**How to use it**
- An agent takes the **first task marked `Ready` for its tier**, unless the owner names a different one.
- When it opens a PR, it changes the task to `In review` and adds the PR number, in the same PR.
- When the owner merges, the next session (any agent) marks it `Done` and moves the tasks that depended on it to `Ready`.
- `Waiting` means a dependency, an owner action or test resources are missing; the "Waiting for" column says what.

**Tiers:** S = Claude Code (Sonnet) · C = ChatGPT · O = Claude Opus · Owner = you.

## Phase A — Decide

| Step | Task | Tier | Status | Waiting for | PR |
|---|---|---|---|---|---|
| A0 | Owner decisions D1–D7 | Owner | Done | — | — |
| A0a | Guide for creating test resources | (Antigravity) | In review | ChatGPT review | #4 |
| A0a-R | Review PR #4 | C | **Ready** | — | #4 |
| A0b | Create test Google project, two OAuth clients, test accounts, test GitHub App and test repository | Owner | Waiting | PR #4 merged | — |
| A7 | Spec files: JSON Schemas, CONFIG, ERRORS, FIXTURES (finish draft branch `docs/a7-specification-files`) | C | **Ready** | — | — |
| A3 | WebDAV probe, run in CI against Nextcloud | C | **Ready** | — | — |
| A2 | Binding experiment: Rust called from Swift, Kotlin, C# | S | **Ready** | — | — |
| A4 | GitHub experiment (first online route) | S | Waiting | A0b (test GitHub App and repository) | — |
| A1 | Google Drive experiment E1 (for version 1.1) | S | Waiting | A0b (test Google project) | — |
| A5 | Google Drive details (only if A1 passes) | S | Waiting | A1 | — |
| A6 | Update ARCHITECTURE.md with A1–A5 results | S | Waiting | A1–A5 | — |
| A8 | Test scenario files | S | Waiting | A7 | — |
| A8-R | Second review of the A8 scenarios | C | Waiting | A8 | — |
| R1 | Design review: architecture, spec and scenarios | C | Waiting | A6, A8 | — |
| Freeze | Design Freeze | Owner | Waiting | R1 | — |

## Phase B — Build (first release)

Phase B tasks are listed here when Design Freeze is reached. Their order and tiers are in [Implementation plan](IMPLEMENTATION_PLAN.md) §3 and §3a.
