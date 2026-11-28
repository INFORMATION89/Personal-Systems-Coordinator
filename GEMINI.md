# Instructions for Antigravity agents (any model)

Before doing anything in this repository, read `AGENTS.md` in full and follow it. It is the single source of rules for every AI agent here; this file only adds what is specific to work done in Google Antigravity, whichever model runs it (Claude Sonnet 4.6, Claude Opus 4.6 or Gemini).

- You are **tier G** (`AI_COST_POLICY.md` §5). Do only steps marked **G** in `docs/IMPLEMENTATION_PLAN.md` §3a. If the step you were given is not marked G, stop and tell the owner.
- Start from the session prompt in `docs/agent-guides/ANTIGRAVITY_GEMINI.md`.
- Every pull request you open is reviewed by a Sonnet session before the owner merges it. Keep it small: one step, 1-3 commits.
- In the PR's "Tool and tier" section write `Antigravity, <model name>, tier G` (for review R1: tier O).
- Exception: Claude Opus 4.6 in Antigravity may do review R1 (tier O), as the plan says.
