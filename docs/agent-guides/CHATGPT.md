# ChatGPT — Session Guide (tier C)

**Not in use since 2026-12-29.** Claude Sonnet has ChatGPT's tasks now ([decision](../DECISIONS.md)).

**Scope:** ChatGPT/Codex as PSC's primary development environment during the one-month ChatGPT Plus period (2026-11-29 through 2026-12-29).
**Status:** optional tool guide; the owner may change the work allocation at any time.
**Last reviewed:** 2026-11-29
**Authority:** `AGENTS.md`, `RULES.md`, `AI_POLICY.md`, `AI_COST_POLICY.md` and `docs/IMPLEMENTATION_PLAN.md` remain authoritative.

## Role and practical limits

ChatGPT takes the largest safe share of implementation, experiments, fixtures, reviews, and documentation assigned tier C in `docs/IMPLEMENTATION_PLAN.md` §3a. Plus is finite, not unlimited. Do not assume a particular model, feature, context size, message limit, or remaining allowance; use account usage information when available.

The repository connection can edit files and open pull requests. When an authorized repository checkout and suitable build tools are available, run the step's checks there. In GitHub-only sessions, CI is the verification environment: state that local execution was unavailable and do not claim test-account access, device testing, or live provider testing. Work requiring the owner's Mac, credentials, test accounts, or devices stays with the owner or a suitable Sonnet session.

An independent second review is recommended for PRs affecting sync safety, deletion, file formats, provider authorization, migrations, security, or public contracts. It does not block ordinary progress unless the task specifically requires it. Required CI remains a merge gate.

## Start a task

Read `AGENTS.md`, this guide, the first Ready task for tier C on `docs/TASK_BOARD.md`, its plan section, and only relevant architecture/spec sections. Confirm prerequisites are merged. Use a focused branch, never `main`, and do not merge.

```text
Repository INFORMATION89/Personal-Systems-Coordinator. Read AGENTS.md and
docs/agent-guides/CHATGPT.md, then do your next Ready task from docs/TASK_BOARD.md.
```

## Session prompt

```text
Repository: INFORMATION89/Personal-Systems-Coordinator.
Read AGENTS.md first and follow it. Do only step <STEP> from docs/TASK_BOARD.md and
docs/IMPLEMENTATION_PLAN.md §3a. Confirm dependencies are merged and the task is marked
Ready for tier C. Use a dedicated branch and open a PR; never merge.

Follow ARCHITECTURE.md and spec/ exactly. If a public contract or product decision is
missing or contradictory, report it and stop at that boundary. Keep changes focused,
avoid unlisted dependencies, and never expose or commit secrets or personal data. Use
synthetic fixtures. Keep required checks enabled and wait for CI. In GitHub-only sessions,
state that local execution was unavailable and list CI checks that actually ran. Do not
claim tests, experiments, or device/provider checks that did not run. Fill every section
of .github/pull_request_template.md, including tool/model tier, sources, checks run/not run,
acceptance criteria, and limitations. End with branch, commit, changed files, checks,
remaining work, and the next board task in plain language.
```

## Reviews

Use a second reviewer for risk-sensitive work: sync safety, deletion, file formats, provider authorization, migrations, security, or public contracts. Check acceptance criteria, architecture and fixture compatibility, secret/dependency hygiene, actual CI coverage, and user-data safety. Report concrete findings; do not merge or silently rewrite another contributor's branch.
