# Google Antigravity (Gemini) — Session Guide

**Scope:** contributors using Gemini 4 Hydrogen with the "high" thinking level in Google Antigravity on PSC, through the owner's existing Google plan (no extra cost).
**Status:** optional supplement; it does not make Gemini mandatory.
**Last reviewed:** 2026-11-28
**Authority:** `AGENTS.md`, `RULES.md`, `AI_POLICY.md`, `AI_COST_POLICY.md` and `docs/IMPLEMENTATION_PLAN.md` remain authoritative.

## Why Gemini, and for what

Gemini 4 Hydrogen follows clear instructions well, but independent reviews describe it as a poor judge of its own output [Community, 2026-11]. So it takes **well-specified, low-risk steps** (tier G in the implementation plan), and **a Sonnet session reviews every Gemini pull request** before the owner merges it. The automatic CI checks catch most mistakes.

Gemini never works on the sync engine, conflict or deletion logic, sign-in and token handling, or security reviews.

## Settings

- Model: **Gemini 4 Hydrogen**, thinking level **High** (Extra only if a step keeps failing).
- One step per session. Do not let it continue into the next step.
- Do not use any paid add-on or extra usage.

## Session prompt

Paste at the start of each Antigravity session, filling in the step:

```text
Repository: INFORMATION89/Personal-Systems-Coordinator.
Read AGENTS.md and GEMINI.md. Then read step <STEP> in docs/IMPLEMENTATION_PLAN.md and only the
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
  Tool and tier: "Antigravity, Gemini 4 Hydrogen (high), tier G".
- In the PR summary, explain in plain words for a non-programmer what changed and how to check it.
- After two failed CI fixes, stop and report.
```
