# Session Handoff

**What this is:** the note a new session reads to continue the work without replaying old conversations (`AI_COST_POLICY.md` §4.5 and §5a). Each session overwrites it with the current state. Task status lives in [Task board](TASK_BOARD.md); this file only says where the last session stopped.

**Last updated:** 2026-11-29 · Prepared with Claude Code, tier O (owner-requested process work)

## Where things stand

- `main` has the tier C setup (ChatGPT), the task board and the ChatGPT guide (PR #6, merged).
- Branch `claude/kind-babbage-2zvnil` has **unmerged** work. **No PR is open for it yet.**
  - Session hygiene rules: `AI_COST_POLICY.md` §5a, with pointers in `AGENTS.md`, `RULES.md`, the session prompt (`IMPLEMENTATION_PLAN.md` §5) and `DECISIONS.md`.
  - Enforcement: `ci/pr_hygiene.py` fails a PR if `AGENTS.md` + `CLAUDE.md` reach 200 lines (they have 74 now). `.claude/settings.json` blocks reading build and dependency folders.
  - A `.gitignore` for Python cache files, and this handoff file.

## Next actions

1. **Owner:** ask a Claude Code session to open the PR for `claude/kind-babbage-2zvnil`, wait for the checks to go green, then merge it. Prompt for that session:
   ```text
   Repository INFORMATION89/Personal-Systems-Coordinator. Read AGENTS.md and docs/HANDOFF.md.
   Open a PR from claude/kind-babbage-2zvnil to main using .github/pull_request_template.md,
   and tell me in plain words when its checks are green. Do not merge.
   ```
2. **ChatGPT (tier C):** in order: review PR #4 (A0a-R), then A7 (spec files), then A3 (WebDAV probe). Prompt: "Repository INFORMATION89/Personal-Systems-Coordinator. Read AGENTS.md and docs/agent-guides/CHATGPT.md, then do your next task from docs/TASK_BOARD.md."
3. **Owner:** after PR #4 merges, do A0b (test Google project, OAuth clients, test accounts, test GitHub App and repository), following the guide in PR #4.
4. **Sonnet (tier S):** A2 (binding experiment) now. A4 and A1 after A0b. Use the session prompt in `IMPLEMENTATION_PLAN.md` §5.

## Open questions for the owner

- How much RAM does your Mac have? This decides whether a local model (Qwen) can help. It is optional and doesn't block anything.
- Should each task on the board also get a GitHub issue? Recommendation: not yet. The board is enough while there is only one active task per tier.

## Notes for the next session

- `main` gained `spec/schemas/workspace.schema.json` after PR #6. It is probably ChatGPT's A7 work. Check the task board before assuming A7's status.
- Commonplace's own docs need updating to match PSC. That needs a separate session on the Commonplace repository, not this one.
- Never force-push. If the branch's PR has already merged, merge `main` into the branch instead.
