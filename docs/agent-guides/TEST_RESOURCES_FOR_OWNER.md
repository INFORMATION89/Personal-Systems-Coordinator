# Creating Test Accounts and App Registrations (Step A0b)

**For:** the owner. No coding knowledge needed.  
**Step:** `A0a` guide for `A0b` in [the implementation plan](../IMPLEMENTATION_PLAN.md).  
**Last reviewed:** 2026-11-28  
**Goal:** set up safe, separate test accounts and app registrations so upcoming Phase A experiments (`A1` Google Drive, `A4` GitHub, `A5` Drive details) can run without touching your personal Google Drive or GitHub repositories, and with zero paid cost.

---

## Before you start

- **Keep personal data separate:** do not use your personal Google account or your main GitHub account for test data (`RULES.md` §7.4).
- **Nothing costs money:** both Google Cloud (in Testing mode, with no billing account attached) and GitHub (free tier, private repo, GitHub App) are free for these steps.
- **Never put IDs or secrets in the repository:** you will save the Client IDs and secrets in a private folder on your Mac outside `Personal-Systems-Coordinator` in Part 5.

---

## Part 1. Two Google test accounts

You need **two** dedicated Google accounts for testing (for example, `psc.test.one@...` and `psc.test.two@...`). Having two lets experiments test normal sync on one account and multi-account isolation on the other without risking your personal files.

1. Go to [accounts.google.com](https://accounts.google.com) and create two new Google accounts.
2. Save their email addresses and passwords in your password manager.
3. Keep both accounts empty of personal files.

---

## Part 2. Google Cloud project `"PSC Test"`

This project holds the test registration for Google Drive experiments (`A1` and `A5`). You can create it under either your main Google account or one of the test accounts (do **not** add a billing account or credit card).

### 2.1 Create the project and enable Drive API

1. Open the [Google Cloud Console](https://console.cloud.google.com/).
2. Click the project selector at the top left → **New Project**.
3. Set **Project name** to **`PSC Test`**, then click **Create**.
4. Make sure **`PSC Test`** is selected in the top bar.
5. In the left menu (or search bar), go to **APIs & Services → Library**.
6. Search for **Google Drive API**, open it, and click **Enable**.

### 2.2 Set up the OAuth consent screen (Testing mode)

1. Go to **APIs & Services → OAuth consent screen** (or **Google Auth Platform → Overview / Audience** if Google shows the newer layout).
2. Choose **External** as the user type (so your test accounts can sign in) and click **Create**.
3. Fill in the required fields:
   - **App name:** `Personal Systems Coordinator (test)`
   - **User support email:** your email
   - **Developer contact email:** your email
4. Keep the publishing status as **Testing**. Do **not** submit for verification — Testing mode is free, requires no review, and allows up to 100 listed test users.
5. Under **Scopes** (or **Data Access**), add only this scope:
   - `https://www.googleapis.com/auth/drive.file` (*See, edit, create, and delete only the specific Google Drive files you use with this app*)
   - Do **not** add full Drive access (`.../auth/drive`).
6. Under **Test users** (or **Audience**), add the email addresses of **both Google test accounts** from Part 1, and save.

### 2.3 Create two Desktop OAuth clients

Experiment `A1` (`E1`) checks whether two separate OAuth clients inside the same Google Cloud project can see each other's `drive.file` files.

1. Go to **APIs & Services → Credentials** (or **Google Auth Platform → Clients**).
2. Click **Create Credentials → OAuth client ID**:
   - **Application type:** `Desktop app`
   - **Name:** `PSC Test Client A`
   - Click **Create**, then copy the **Client ID** and **Client secret** somewhere temporary (you will save them in Part 5).
3. Repeat to create a second client:
   - **Application type:** `Desktop app`
   - **Name:** `PSC Test Client B`
   - Click **Create**, then copy its **Client ID** and **Client secret**.

---

## Part 3. GitHub test account and private repository

1. Create a separate **GitHub test account** (not `INFORMATION89`) at [github.com/signup](https://github.com/signup).
2. Sign in to that test account and create **one private repository**, for example **`psc-sync-test`**:
   - Set visibility to **Private**.
   - Leave it empty (do not add a README or `.gitignore` yet) — experiment `A4` tests syncing into an empty repository on a non-`main` branch.

---

## Part 4. GitHub App `"Personal Systems Coordinator (test)"`

You can create the GitHub App under `INFORMATION89` (your main account) or under the test account. Creating it under `INFORMATION89` is fine as long as you allow installing it on any account (step 5 below).

1. On GitHub, go to **Settings** (profile menu) → **Developer settings** (bottom of the left sidebar) → **GitHub Apps** → **New GitHub App**.
2. Fill in the basic details:
   - **GitHub App name:** `Personal Systems Coordinator (test)`
   - **Homepage URL:** `https://github.com/INFORMATION89/Personal-Systems-Coordinator`
   - **Enable Device Flow:** **Checked** (required so desktop and CLI tools can sign in without a server or client secret).
   - **Callback URL:** leave blank (or enter `http://127.0.0.1` if GitHub requires a placeholder, though Device Flow does not use it).
   - **Webhook → Active:** **Unchecked** (PSC has no server).
3. Under **Permissions → Repository permissions**:
   - **Contents:** **Read and write** (GitHub will automatically set **Metadata** to **Read-only**, which is required).
   - Leave every other permission at **No access**.
4. Under **Where can this GitHub App be installed?**:
   - Choose **Any account** (so you can install it on your separate GitHub test account's private repo).
5. Click **Create GitHub App**.
6. On the app's settings page, copy the **Client ID** (starts with `Iv...`). You do **not** need to generate a client secret for Device Flow.
7. Install the app on your test repository:
   - Sign in as your **GitHub test account**, open the app's public/install page (or **Install App** in its sidebar), choose the test account, select **Only select repositories**, pick **`psc-sync-test`**, and click **Install**.

---

## Part 5. Save the Client IDs outside the repository

Never save Client IDs, Client secrets, or test-account passwords inside `Personal-Systems-Coordinator`.

1. Open **Terminal** and create a private folder outside the repository:
   ```bash
   mkdir -p ~/.config/psc-test
   chmod 700 ~/.config/psc-test
   ```
2. Create `~/.config/psc-test/credentials.env` (replace the placeholders with your actual values):
   ```bash
   cat <<'EOF' > ~/.config/psc-test/credentials.env
   # Google Cloud project: PSC Test (Testing mode, drive.file scope only)
   PSC_TEST_GOOGLE_CLIENT_A_ID="paste-client-a-id-here"
   PSC_TEST_GOOGLE_CLIENT_A_SECRET="paste-client-a-secret-here"
   PSC_TEST_GOOGLE_CLIENT_B_ID="paste-client-b-id-here"
   PSC_TEST_GOOGLE_CLIENT_B_SECRET="paste-client-b-secret-here"

   # GitHub App: Personal Systems Coordinator (test) (Device Flow, Contents R/W)
   PSC_TEST_GITHUB_APP_CLIENT_ID="paste-github-app-client-id-here"
   PSC_TEST_GITHUB_TEST_REPO="your-test-username/psc-sync-test"
   EOF
   chmod 600 ~/.config/psc-test/credentials.env
   ```
   *(If you prefer storing these in a password manager or macOS Keychain instead of a file, that works too — just keep them outside the repository.)*

---

## Checklist before marking A0b done

- [ ] Two dedicated Google test accounts created (no personal data)
- [ ] Google Cloud project **`PSC Test`** created with **Google Drive API** enabled and **no billing**
- [ ] OAuth consent screen in **Testing** mode with scope `.../auth/drive.file` and both Google test accounts listed as **Test users**
- [ ] Two **Desktop app** OAuth clients created (`PSC Test Client A` and `PSC Test Client B`)
- [ ] GitHub test account created with one **private** repository (`psc-sync-test`)
- [ ] GitHub App **`Personal Systems Coordinator (test)`** created with **Device Flow** enabled, **Webhook** off, **Contents: Read and write** only, and installed on `psc-sync-test`
- [ ] Client IDs (and Google desktop secrets) saved outside the repository (`~/.config/psc-test/credentials.env` or password manager)

---

## Sources consulted

- [Google Workspace: Choose Google Drive API scopes (`drive.file`)](https://developers.google.com/workspace/drive/api/guides/api-specific-auth) — checked 2026-11-28
- [Google Cloud Help: Setting up your OAuth consent screen & Testing mode](https://support.google.com/cloud/answer/10311615) — checked 2026-11-28
- [GitHub Docs: Registering a GitHub App & Device Flow](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/registering-a-github-app) — checked 2026-11-28
- Repository design and rules: `docs/IMPLEMENTATION_PLAN.md` (§2, A0b), `docs/research/PROVIDER_AUTHORIZATION.md`, `RULES.md` (§7.1, §7.4, §7.5)
