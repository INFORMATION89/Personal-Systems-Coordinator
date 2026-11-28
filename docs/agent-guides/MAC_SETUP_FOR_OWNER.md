# Setting Up Your Mac for AI Coding Sessions

**For:** the owner. No coding knowledge needed.
**Last reviewed:** 2026-11-28
**Goal:** let the agent in Google Antigravity (and Claude Code, if used locally) work on PSC by itself and open pull requests for you to review.

Do this once. Each part says when it is needed, so you can stop after Part 3 for now.

## Part 1. Make sure the plan is on `main` (once)

Antigravity opens the repository's main branch. The rules (`AGENTS.md`, `GEMINI.md`) and plans must be merged into `main` first, otherwise the agent works without them. Merge the pull request that brings them in (Claude Code can open it for you) before your first Antigravity session.

## Part 2. Install the basic tools (once, about 15 minutes)

Open the **Terminal** app (press Cmd+Space, type "Terminal", press Enter). Paste each line, press Enter, and wait for it to finish.

1. Apple's developer tools, which include Git and Python. A window appears; click **Install**:
   ```bash
   xcode-select --install
   ```
2. Homebrew, the standard installer for developer tools on a Mac. Follow what it prints at the end (it may ask you to paste two more lines):
   ```bash
   /bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)"
   ```
3. GitHub's command-line tool, so the agent can open pull requests:
   ```bash
   brew install gh
   ```
4. Sign in to GitHub with a **fine-grained access token** (recommended, because it can reach only this repository):
   - On GitHub: Settings → Developer settings → Personal access tokens → **Fine-grained tokens** → Generate new token.
   - Repository access: **Only select repositories** → `Personal-Systems-Coordinator`.
   - Permissions: **Contents: Read and write** and **Pull requests: Read and write**; everything else "No access".
   - Expiration: 30–90 days.
   - Then run the line below and choose **GitHub.com**, **HTTPS**, **Paste an authentication token**, and paste it **here in Terminal only**:
   ```bash
   gh auth login
   ```
   The token is stored in the Mac's keychain. **Never paste it into Antigravity's chat, Claude, or any file in the project.** If it leaks, delete it on GitHub and create a new one.
5. Download the repository into a folder called Developer in your home folder:
   ```bash
   mkdir -p ~/Developer && cd ~/Developer && gh repo clone INFORMATION89/Personal-Systems-Coordinator
   ```

## Part 3. Set up Antigravity (once)

1. Open Antigravity and sign in with your Google account.
2. **Open folder:** `Developer/Personal-Systems-Coordinator` in your home folder.
3. **Model:** choose **Claude Sonnet 4.6 (Thinking)**. (See `ANTIGRAVITY_GEMINI.md` for when to use the others.)
4. **Terminal commands:** in Antigravity's agent settings, set terminal execution to **Request Review**. The agent then asks before running a command. Add these to the **Allow list** so routine checks don't interrupt you:
   `git status`, `git diff`, `git log`, `git branch`, `ls`, `cat`, `python3`, `gh pr view`, `gh pr checks`, `cargo fmt`, `cargo clippy`, `cargo test`
   Community reports say this setting has sometimes been ignored; if the agent runs commands without asking, tell it in the chat to ask first.
5. The rules load automatically: Antigravity reads `AGENTS.md` and `GEMINI.md` in the project folder.

**When the agent asks to run a command:**
- **Approve:** checks and tests (`cargo test`, `python3 …`), creating a branch, `git commit`, `git push` to a branch named after the step, `gh pr create`.
- **Say no and ask why:** anything that deletes files outside the project, `git push` to `main`, `--force`, `sudo`, installing software you didn't expect, or anything that mentions passwords or tokens.

## Part 4. Each step (every time)

1. In Antigravity, start a **new conversation** for each step. A fresh conversation keeps the agent focused and saves quota.
2. Check **View Usage** to see how much quota is left.
3. Paste the session prompt from `ANTIGRAVITY_GEMINI.md`, with the step name filled in (for example `A0a`).
4. Let it work. Approve commands as described above. If it asks a question you can't answer, paste the question into Claude and ask for a plain-language explanation.
5. When it says the pull request is open, start a Claude Code session with Sonnet and paste the review prompt from `docs/IMPLEMENTATION_PLAN.md` §5a with the PR number.
6. If the review approves, merge the pull request on GitHub (green **Merge** button). If it lists fixes, paste them into a new Antigravity conversation for the same step.

## Later parts (only when the plan reaches them)

| When | Install | Command |
|---|---|---|
| Step A3 (WebDAV check) | **Docker Desktop**, to run a test Nextcloud server | Download from docker.com, open it once |
| Design Freeze, before step B0 | **Rust** | `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \| sh`, then restart Terminal |
| Step B19 (Mac app) | **Xcode** from the App Store | — |
| Step B20 (Android) | **Android Studio** | Download from developer.android.com |

## Sources

- [Antigravity: rules (AGENTS.md, GEMINI.md, .agents/rules)](https://antigravity.google/docs/rules)
- [Antigravity: agent settings (Request Review and Allow list)](https://antigravity.google/docs/agent-settings)
- [Antigravity: agent permissions](https://antigravity.google/docs/permissions)
- [Forum report: terminal setting not honoured](https://discuss.ai.google.dev/t/always-proceed-terminal-command-setting-has-no-effect/127846) (community)
- [Homebrew](https://brew.sh), [GitHub CLI](https://cli.github.com), [rustup](https://rustup.rs)
