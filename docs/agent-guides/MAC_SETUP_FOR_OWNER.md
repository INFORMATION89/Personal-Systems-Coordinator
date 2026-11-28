# Setting Up Your Mac for AI Coding Sessions

**For:** the owner. No coding knowledge needed.
**Last reviewed:** 2026-11-28
**Goal:** prepare your Mac for the checkpoints where you try PSC yourself, and for running Claude Code locally if you ever want to.

Do this once. Each part says when it is needed, so you can stop after Part 3 for now.

## Part 1. Make sure the plan is on `main` (once)

Done: the rules and plans were merged into `main` (PR #3).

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
   The token is stored in the Mac's keychain. **Never paste it into ChatGPT, Claude, or any file in the project.** If it leaks, delete it on GitHub and create a new one.
5. Download the repository into a folder called Developer in your home folder:
   ```bash
   mkdir -p ~/Developer && cd ~/Developer && gh repo clone INFORMATION89/Personal-Systems-Coordinator
   ```

## Part 3. When you need this guide

Day-to-day work runs in Claude Code (cloud sessions) and ChatGPT (through its GitHub connection), so nothing on your Mac is needed for them. Parts 1–2 and the table below matter when **you** test something on your Mac: the checkpoints, the Mac app (B19) and the Android app (B20).

## Later parts (only when the plan reaches them)

| When | Install | Command |
|---|---|---|
| Step A3 (WebDAV check) | **Docker Desktop**, to run a test Nextcloud server | Download from docker.com, open it once |
| Design Freeze, before step B0 | **Rust** | `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \| sh`, then restart Terminal |
| Step B19 (Mac app) | **Xcode** from the App Store | — |
| Step B20 (Android) | **Android Studio** | Download from developer.android.com |

## Sources

- [Homebrew](https://brew.sh), [GitHub CLI](https://cli.github.com), [rustup](https://rustup.rs)
