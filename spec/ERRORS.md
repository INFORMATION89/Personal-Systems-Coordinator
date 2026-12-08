# PSC Error Codes Specification

**Status:** draft for Design Freeze (Step A7) · 2026-11-28  
**Authority:** [docs/ARCHITECTURE.md](../docs/ARCHITECTURE.md) §3, §5.4, §5.6, §8.1, and `RULES.md` §3a.

**Core rule:** PSC contains **no user-facing text** (`ARCHITECTURE.md` §8.1). Every failure returned across `psc-ffi` is a structured error code (with optional machine-readable fields). Host applications translate these codes into their own copy and languages.

---

## 1. Error codes

### Network, auth, and provider errors

| Code | Structured fields | Retryable | When it occurs | Host app action |
|---|---|---|---|---|
| `offline` | — | Yes (when network returns) | Device has no network connectivity or DNS/connect fails before reaching the provider. | Show offline status; retry on next network/schedule trigger. |
| `auth_expired` | — | No (needs user sign-in) | Stored OAuth/app token is expired, revoked, or rejected with `401` and cannot be refreshed. | Prompt user to sign in again via `begin_connect` / `complete_connect`. |
| `rate_limited` | `retry_after_seconds: u64?` | Yes (after delay) | Provider returned `429` or rate-limit headers even after bounded retries. | Pause sync until `retry_after_seconds` elapses (or next scheduled run). |
| `quota_exceeded` | — | No (user action needed) | Remote storage quota is full (`507` / Drive storage quota error). | Inform user that their cloud storage is full. |
| `permission_denied` | — | No (user action needed) | Provider rejected access (`403`) due to missing repository/folder permissions or revoked scope. | Ask user to check folder/repo permissions or reconnect the route. |
| `provider_error` | `http_status: u16?` | Sometimes (`5xx` yes, `4xx` no) | Unexpected HTTP or provider API error not covered by a more specific code. | Log/report diagnostics; retry later if `5xx`. |

### Sync safety and compatibility errors

| Code | Structured fields | Retryable | When it occurs | Host app action |
|---|---|---|---|---|
| `confirmation_required` | `pending_deletions: u64`, `total_files: u64`, `batch_id: string` | After user confirmation | Mass-deletion guard triggered (`> 25%` or `> 50` files would be deleted, `ARCHITECTURE.md` §5.4). | Ask the user to confirm; call `confirm_pending_deletions(batch_id)` if approved. |
| `stale_deletion_batch` | — | After a new sync | `confirm_pending_deletions` named a batch that a later sync replaced (or none is waiting). Nothing was approved. | Run sync again and present the new `confirmation_required` batch. |
| `update_required` | `found_format: u32`, `supported_format: u32` | No (app update needed) | `workspace.json`, app registry, or device file has `min_reader_format > supported_format_version` (§5.4). | Stop syncing that workspace and prompt the user to update the app. |
| `route_mismatch` | `expected_route: string`, `requested_route: string` | No | Workspace is already bound to a different route in `psc-state` (§5.6). | Refuse combining routes; offer to disconnect first or use the bound route. |
| `folder_name_conflict` | `folder: string`, `owner_app_id: string` | No | App tried to register a `folder` name already claimed by another app in `PSC/apps/` (§3 rule 4). | Fix app configuration or choose a different folder name. |
| `public_repo_rejected` | — | No | User selected a public GitHub repository; PSC refuses public repositories (§3 table, §7). | Ask the user to select or create a **private** repository. |
| `file_too_large` | `path: string`, `size_bytes: u64`, `max_bytes: u64` | No | A local or remote file exceeds the effective per-file limit for the active route (`spec/CONFIG.md` §4). | Inform the user which file exceeded the size limit (skip or resize it). |

### Lifecycle, configuration, and local storage errors

| Code | Structured fields | Retryable | When it occurs | Host app action |
|---|---|---|---|---|
| `cancelled` | — | Yes | Caller cancelled the operation via the cancellation token or time budget expired (§5.2). | Treat as normal interruption; resume on next cycle. |
| `sync_in_progress` | — | Yes (later) | Device-local sync lock for this app and workspace is already held (§5.2 step 1). | Ignore or wait for the active sync to finish. |
| `invalid_config` | `field: string` | No | Required configuration field in `Psc::new` is missing or malformed (`spec/CONFIG.md` §1). | Fix host app configuration passed to `Psc::new`. |
| `corrupt_metadata` | `path: string` | No | A file in `PSC/` cannot be parsed as valid JSON or fails required schema checks. | Surface diagnostic error; do not overwrite silently. |
| `storage_error` | — | Sometimes | Local filesystem I/O failure or `psc-state` SQLite error (never contains tokens or personal paths in public error). | Check disk space / folder permissions and retry. |
| `not_connected` | — | After connecting | The handle has no active workspace or its route was disconnected. | Complete the connection before reading workspace data or syncing. |
| `wrong_scope` | — | After selecting the matching state | The database belongs to a different app or workspace. | Choose the matching state directory or start with a fresh one. |
| `credential_storage` | — | Sometimes | The host could not read, save, or delete credentials in its secure store. | Restore access to the platform credential store and retry. |
| `guard_unavailable` | — | After obtaining coordination | The host cannot exclude concurrent writers or the content and recovery directories cannot support an atomic move. | Obtain a valid lease and keep recovery staging on the same volume as local content. |
| `pending_recovery` | — | After recovery | An interrupted operation still references the current route. | Complete recovery using the bound route before disconnecting. |
| `local_cleanup_failed` | — | Sometimes | The host could not finish the requested cleanup after the route disconnected. | Retry cleanup under the app’s retention policy. |

---

## 2. Non-error status warnings (reported in `SyncReport` / `SyncStatus`)

Some conditions do **not** fail the sync cycle; instead they are surfaced in `SyncReport` (`ARCHITECTURE.md` §3, §5.3):
- **Ignored unsupported file types:** files whose extension is not in `allowed_extensions` (`§3 rule 5`).
- **Unexpected files in `PSC/`:** files written by external tools into `PSC/` (`§3 rule 2`).
- **Conflict copies created:** list of `(original_path, conflict_copy_path)` pairs (`§5.3`).
- **Pending deletions:** app-relative paths whose removal remains pending because PSC cannot safely stage or verify it (§5.4).
- **Stale device full reconcile:** when a device was offline longer than `tombstone_retention_days` and performed a safe full reconcile (`§5.4`).
