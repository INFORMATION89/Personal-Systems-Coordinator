# ChatGPT — Session Guide (tier C)

**Scope:** ChatGPT working on PSC through its GitHub connection (any ChatGPT plan the owner has).
**Status:** optional supplement; it does not make ChatGPT mandatory.
**Last reviewed:** 2026-11-28
**Authority:** `AGENTS.md`, `RULES.md`, `AI_POLICY.md`, `AI_COST_POLICY.md` and `docs/IMPLEMENTATION_PLAN.md` remain authoritative.

## What tier C is

ChatGPT is **tier C**: the project's second coder and independent reviewer. It takes the steps marked **C** in `docs/IMPLEMENTATION_PLAN.md` §3a and the reviews listed there. A Claude Code Sonnet session reviews every pull request ChatGPT opens (plan §5a), and ChatGPT reviews selected Claude pull requests, so each model checks the other's work.

**Its known limit:** through GitHub, ChatGPT can read and write the repository but cannot build or run code on the owner's Mac, use test accounts or devices. So:
- Every tier C code change must be verified by **CI** (GitHub Actions). If CI doesn't run it, it isn't verified.
- The PR states plainly: "Not built or run locally; verified by CI: <checks>".
- Steps that need test accounts, devices or credentials stay with Claude Code or the owner.

## Shortest prompt

Your tasks are on `docs/TASK_BOARD.md`. The owner can simply say:

```text
Repository INFORMATION89/Personal-Systems-Coordinator. Read AGENTS.md and
docs/agent-guides/CHATGPT.md, then do your next task from docs/TASK_BOARD.md.
```

That means: take the first task marked **Ready** for tier **C**, and use the matching prompt below (a step or a review).

## Session prompt (coding or docs step)

```text
Repository: INFORMATION89/Personal-Systems-Coordinator (default branch main).
Read AGENTS.md first and follow it. Then read step <STEP> in docs/IMPLEMENTATION_PLAN.md and only
the sections of docs/ARCHITECTURE.md and spec/ that the step needs.

You are tier C. Do only step <STEP>; it must be marked C in docs/IMPLEMENTATION_PLAN.md section 3a.
If it is not, stop and say so. Check that the steps it depends on are merged into main.

Rules:
1. Create one branch from current main, named after the step. Never push to main. Never merge.
2. Follow ARCHITECTURE.md and spec/ exactly. If something is missing, unclear or seems wrong,
   stop and ask; do not invent a new design.
3. Push the whole change in as few commits as possible (1-3). No CI-skip markers on code.
4. No hard-coded limits, names or user-facing text. No dependency the step doesn't name.
5. Never paste, print or commit secrets, tokens or personal data.
6. Open the PR with .github/pull_request_template.md and fill in EVERY section; the PR hygiene
   check fails otherwise. "Tool and tier": ChatGPT (<model>), tier C.
7. You cannot build or run code locally: write "Not built or run locally; verified by CI: ..."
   under "Checks run", and wait for CI. If CI fails, find the cause before pushing again; after
   two failed fixes, stop and report.
8. Check your work against the step's "done when" line and list each item as met or not met.
9. Explain the change in plain words for the owner, who does not read code.
10. Finish with a handoff: branch, commit, files changed, checks, what is not verified, next step.
```

## Review prompt (when ChatGPT reviews a pull request)

```text
Repository: INFORMATION89/Personal-Systems-Coordinator. Read AGENTS.md.
Review pull request <PR NUMBER> for step <STEP> of docs/IMPLEMENTATION_PLAN.md.

Check: (1) it does exactly the step and meets every "done when" item; (2) it follows
docs/ARCHITECTURE.md and spec/, listing any deviation; (3) no hard-coded values, unlisted
dependencies or secrets; (4) tests cover the change and CI is green; (5) the PR template is fully
filled in; (6) for sync, deletion, conflict or sign-in code: any path where user data could be
lost, overwritten or leaked.

Post a review on the PR: approve, or a numbered list of required fixes, in plain words. Do not
push changes to the PR yourself. Tool and tier in the review: ChatGPT (<model>), tier C.
```
