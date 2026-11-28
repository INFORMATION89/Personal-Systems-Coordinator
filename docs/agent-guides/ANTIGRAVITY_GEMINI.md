# Google Antigravity — Session Guide

**Scope:** using Google Antigravity's free **Starter Quota** on PSC (no extra cost). Its quota is separate from the owner's Claude Pro allowance.
**Status:** optional supplement; it does not make Gemini mandatory.
**Last reviewed:** 2026-11-28
**Authority:** `AGENTS.md`, `RULES.md`, `AI_POLICY.md`, `AI_COST_POLICY.md` and `docs/IMPLEMENTATION_PLAN.md` remain authoritative.

First-time setup on the owner's Mac: see [MAC_SETUP_FOR_OWNER.md](MAC_SETUP_FOR_OWNER.md).

## Which model to pick

From the models the starter quota offers (seen 2026-11-28):

| Model | Use | Why |
|---|---|---|
| **Claude Sonnet 4.6 (Thinking)** | **Default** for tier G steps | The strongest coding model on the free quota, and the same family as the project's main coder |
| **Claude Opus 4.6 (Thinking)** | Review R1 only | Strongest reasoning; saves the Claude Pro allowance for coding |
| Gemini 4 Hydrogen (Medium) | Fallback when the Claude quota runs out | Capable at following clear instructions; independent reviews say it judges its own output poorly [Community, 2026-11], and Medium scores clearly below High |
| Gemini 3.8 Flash | Don't use | Marked "Leaving Soon" |
| GPT-OSS 120B | Don't use | Weaker for this kind of work |

Gemini 4 Carbon, Argon and Neon need a paid Google AI plan; don't upgrade for this project. Check **View Usage** before starting a step, and read the "Notice" on a model before choosing it.

## What tier G does

Tier G takes **well-specified, low-risk steps** (listed in the implementation plan §3a), and **a Claude Code Sonnet session reviews every pull request** from Antigravity before the owner merges it. The automatic CI checks catch most mistakes. Tier G never works on the sync engine, conflict or deletion logic, sign-in and token handling, or security reviews.

## Settings

- One step per session. Do not let it continue into the next step.
- Do not use any paid upgrade or extra usage.

## Session prompt

Paste at the start of each Antigravity session, filling in the step:

```text
Repository: INFORMATION89/Personal-Systems-Coordinator.
Read AGENTS.md and GEMINI.md (GEMINI.md applies to every model in Antigravity). Then read step <STEP> in docs/IMPLEMENTATION_PLAN.md and only the
sections of docs/ARCHITECTURE.md and spec/ that the step needs.

Do only step <STEP>. It must be marked G in docs/IMPLEMENTATION_PLAN.md section 3a; if it is not,
stop and say so. Check that the steps it depends on are merged; if not, stop and say so.

Rules:
- Follow ARCHITECTURE.md and spec/ exactly. If something is missing, unclear or seems wrong, stop
  and ask in the PR; do not invent a new design.
- Before finishing, check your own work against the step's "done when" line, item by item, and
  list each item as met or not met in the PR.
- No hard-coded limits, names or user-facing text. No new dependencies unless the step names them.
- Never commit secrets or tokens.
- One branch, one PR using .github/pull_request_template.md, 1-3 commits.
  Tool and tier: "Antigravity, <model you are>, tier G".
- In the PR summary, explain in plain words for a non-programmer what changed and how to check it.
- After two failed CI fixes, stop and report.
```
