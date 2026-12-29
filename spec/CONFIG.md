# PSC Configuration Specification

**Status:** draft for Design Freeze (Step A7) · 2026-11-28  
**Authority:** [docs/ARCHITECTURE.md](../docs/ARCHITECTURE.md) §3, §5.3, §5.4, §7, §8.1, §9.2.

Every limit, interval, threshold, file extension, and ignore pattern in PSC is a named configuration value rather than a hard-coded literal. In Phase B, `psc-core`'s configuration module implements these keys and defaults (`IMPLEMENTATION_PLAN.md` §3 step B2).

---

## 1. Host-supplied setup fields (`Psc::new` config)

These values are supplied by the host application at startup (`ARCHITECTURE.md` §8.1) and have no global default.

| Key | Type | Unit / Format | Required | Reason |
|---|---|---|---|---|
| `app_id` | string | `^[a-z0-9][a-z0-9_-]*$` | Yes | Identifies the calling app in `PSC/apps/<app-id>.json`, `PSC/devices/`, and `PSC/tombstones/` (§3). |
| `app_display_name` | string | UTF-8 string | Yes | Human-readable app name recorded in the app registry (`display_name`). |
| `app_folder_name` | string | Folder name (not `PSC`) | Yes | Folder under the workspace root owned by this app (§3 rule 4). |
| `app_format` | integer | `>= 1` | Yes | App-owned data format version recorded in `PSC/apps/<app-id>.json`. |
| `app_version` | string | SemVer / version string | Yes | Host app version recorded in `PSC/devices/<device-id>/<app-id>.json`. |
| `device_label` | string | UTF-8 string | Yes | Host-supplied device label. Device status and display use the original value. Conflict filenames escape reserved characters in the label segment as defined in Architecture §5.3. |
| `local_folder` | path | OS directory path | Yes | App's local folder (source of truth on this device, §5.1). |
| `data_dir` | path | OS directory path | Yes | Directory for PSC's device-local SQLite database and locks (`psc-state`). |
| `provider_client_ids` | map | `route -> client_id` | For OAuth routes | OAuth / GitHub App client IDs supplied by the host app; never hard-coded in PSC (§7). |

---

## 2. Workspace and format defaults

| Key | Type | Default | Unit | Reason |
|---|---|---|---|---|
| `workspace_root_name` | string | `"Personal Systems Coordinator"` | folder name | Fixed root folder name across all routes (`ARCHITECTURE.md` §3 rule 4). |
| `psc_metadata_dir_name` | string | `"PSC"` | folder name | Visible metadata folder name; dot-folders are avoided because pickers/providers may hide or reject them (§3 rule 3). |
| `supported_format_version` | integer | `1` | version | Highest PSC metadata `format` this build reads and writes (§3, §5.4). |
| `conflict_timestamp_format` | string | `"YYYY-MM-DD HHmm"` | UTC datetime pattern | Produces portable conflict filenames across all devices and languages (§5.3). |
| `hash_algorithm` | string | `"sha256"` | algorithm | Content hash format `sha256:<hex>` used for three-way comparison and tombstones (§5.1). |

---

## 3. Content and ignore rules (`ARCHITECTURE.md` §3)

| Key | Type | Default | Unit | Reason |
|---|---|---|---|---|
| `allowed_extensions` | list of strings | `[".md", ".json", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".heic", ".svg"]` | lowercase file extensions (with leading dot) | Limits v1 sync to Markdown, JSON, and common image formats; other files are ignored and reported in status (§3 rule 5). |
| `ignored_names` | list of glob patterns | `[".DS_Store", "Thumbs.db", "desktop.ini", "~$*", "*.tmp", ".~lock.*"]` | filename globs | Skips OS and editor temporary clutter so it is never synced or treated as user content (§3 rule 6). |
| `extra_file_path` | optional string | none | path relative to the app folder | One file to sync by its exact path, with its conflict copies, when its extension is not allowed. Case-sensitive, and ignore rules still apply. It must be a plain relative path to a file with an extension; `..`, absolute paths and `\` or `:` are refused, and links are never followed. |
| `extra_folder_path` | optional string | none | path relative to the app folder | One folder whose own `.json` files sync, with their conflict copies. Their removals do not count toward the deletion limits. Case-sensitive, and ignore rules still apply. It must be a plain relative path; `..`, absolute paths and `\` or `:` are refused. |

---

## 4. Sync safety and retention thresholds (`ARCHITECTURE.md` §5.4, §9.2)

| Key | Type | Default | Unit | Reason |
|---|---|---|---|---|
| `tombstone_retention_days` | integer | `90` | days | Keeps deletion tombstones for 90 days; devices offline longer perform a safe full reconcile rather than applying unverified deletions (§5.4). |
| `tombstone_overlap_seconds` | integer | `86400` | seconds (1 day) | A deletion record dated this far before this device last synced still applies. A cycle dates its deletions when it starts and publishes them later, and device clocks differ (R2-P-1). Trade-off: within this window, an old deletion record that matches a file's path and content can remove an unchanged local copy that reappeared. The copy is staged, not erased, so it stays recoverable. Must not be longer than `tombstone_retention_days`. Not exposed to host apps. |
| `mass_delete_percent_threshold` | integer | `25` | percent (`1..=100`) | Pauses sync with `confirmation_required` if a cycle would delete more than 25% of an app's files (§5.4). |
| `mass_delete_count_threshold` | integer | `50` | files | Pauses sync with `confirmation_required` if a cycle would delete more than 50 files (§5.4). |
| `max_file_size_bytes` | integer | `52428800` | bytes (50 MiB) | Default per-file ceiling where no lower route ceiling applies (§9.2). |
| `github_max_file_size_bytes` | integer | `30000000` | bytes (30 MB) | GitHub-specific per-file ceiling. Apply the lower of this ceiling and `max_file_size_bytes`. This is the largest successful blob creation in A4 (§11). |
| `github_max_tree_requests` | integer | `100` | requests | When GitHub truncates the recursive tree listing, the adapter reads each directory separately. This caps those requests per snapshot and reports an incomplete snapshot beyond it, so a very large repository cannot exhaust the hourly request allowance (B12–B14 review finding 7). Must be at least 1. |
| `github_inline_content_max_bytes` | integer | `500000` | bytes | A GitHub publication sends small UTF-8 files inside its tree request instead of creating one blob per file, which cuts requests and stays clear of GitHub's content-creation limits (review finding 1). This is the total size per tree request; larger or non-UTF-8 files use separate blobs. The adapter reads the new tree back and refuses to publish if any inline file's blob ID differs from its local hash. `0` turns inlining off. |

---

## 5. Timing, budgets, and transport defaults (`ARCHITECTURE.md` §5.2, §8.1, §9.1)

These defaults apply when the caller or environment does not specify an override. All are configurable so tests and constrained background jobs can adjust them.

| Key | Type | Default | Unit | Reason |
|---|---|---|---|---|
| `default_sync_budget_ms` | integer or null | `null` (caller-supplied per `sync_now`) | milliseconds | Host apps pass a platform background time budget to `sync_now(budget, cancel)` (§5.2, §8.1). `null` means no engine-imposed cap beyond request timeouts. |
| `state_busy_timeout_ms` | integer | `5000` | milliseconds (5 s) | How long device-local state waits for another connection's lock (a status read during a commit, or the reverse) before failing with `storage_error`. The state database uses write-ahead logging with full synchronous commits (R2-P-4). |
| `github_token_refresh_margin_seconds` | integer | `300` | seconds (5 min) | A GitHub sync renews the saved access token first when it expires within this time, so it does not expire partway through a cycle (R2-P-3). Renewal needs a saved refresh token. Not exposed to host apps. |
| `request_timeout_ms` | integer | `30000` | milliseconds (30 s) | Prevents hung HTTP requests from exhausting a mobile background budget. |
| `max_retries` | integer | `3` | attempts | Bounded retries for transient `429` / `5xx` responses via `backon` (§9.1) without masking persistent failures. |
| `initial_backoff_ms` | integer | `1000` | milliseconds (1 s) | Initial exponential backoff delay when `Retry-After` is absent. |
| `max_backoff_ms` | integer | `30000` | milliseconds (30 s) | Caps backoff delay so a single retry does not stall a sync cycle. |
| `max_concurrent_transfers` | integer | `4` | parallel requests | Balances throughput against provider rate limits (e.g. GitHub 5,000 req/hr, `PROVIDER_AUTHORIZATION.md` §13). |
| `github_default_branch` | string | `"main"` | branch name | Default target branch when connecting a GitHub repository if the user does not choose another. |
