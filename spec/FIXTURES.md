# PSC Scenario Fixture Format Specification

**Status:** draft for Design Freeze (Step A7) · 2026-11-28  
**Schema:** [schemas/fixture.schema.json](schemas/fixture.schema.json)  
**Authority:** [docs/ARCHITECTURE.md](../docs/ARCHITECTURE.md) §5 and [RULES.md](../RULES.md) §5, §10.1–10.2.

Step `A8` writes deterministic, offline scenarios under `fixtures/` using this format. Step `B1` (`psc-testkit`) loads every scenario and prepares a deterministic clock and an in-memory fault-injecting adapter (`psc-adapter`). Step `B5` executes and checks the basic create, update, download, and interruption scenarios. Step `B6` adds the conflict and guarded destination scenarios. Step `B7` adds the confirmed deletion, deletion recovery, and stale-device scenarios. Step `B8` adds format compatibility and unknown-field preservation scenarios. Step `B9` completes the offline suite with reports, route-state, cancellation, time budget, and fault cases. `B10`/`B14`/`B15`/`B16` reuse the suite against real adapters.

---

## 1. File layout and naming

- Scenarios live in `fixtures/<id>.json` (one JSON object per file).
- `id` matches the filename without `.json` (lowercase alphanumeric with `-` or `_`, e.g. `conflict_both_modified.json`).
- Every file must validate against `spec/schemas/fixture.schema.json` using Draft 2020-12 validation with date-time and UUID format assertions enabled. The schema rejects unknown fields and requires operation-specific fields. Step A8 adds a small checker and runs it in CI.

---

## 2. Top-level structure

| Field | Type | Required | Description |
|---|---|---|---|
| `schema_version` | integer (`1`) | Yes | Fixture format version. |
| `id` | string | Yes | Unique scenario identifier. |
| `title` | string | Yes | Short human-readable title. |
| `description` | string | No | Optional explanation of what the scenario tests and why. |
| `covers` | array of strings | Yes | Exact references to `ARCHITECTURE.md` or `RULES.md` sections/rows covered (e.g. `"ARCHITECTURE §5.1 row 5 (Conflict)"`). |
| `config_overrides` | object | No | Overrides for `spec/CONFIG.md` defaults (e.g. smaller `mass_delete_count_threshold` for fast tests). |
| `initial_state` | object | Yes | Initial fake clock, route, remote files/metadata, tombstones, and per-device local/base state. |
| `faults` | array | No | Fault-injection rules triggered by adapter actions (`list`, `get`, `put`, `delete`, `move`, `checkpoint`, `replace_local`, `stage_delete`, `publish_tombstone`, `any`). |
| `operations` | array | Yes | Ordered list of actions to run (file edits, clock advances, `sync`, `confirm_pending_deletions`, etc.). |
| `expected` | object | Yes | Assertions checked after all `operations` complete. |

---

## 3. Initial state (`initial_state`)

- `clock`: initial UTC timestamp (RFC 3339) for the fake clock.
- `route`: `"memory"` (default), `"folder"`, `"github"`, `"webdav"`, or `"gdrive"`.
- `remote_files`: map of `path -> { "content": "<utf8>", "revision": "<rev>" }`.
- `remote_metadata`: optional pre-existing `PSC/` JSON objects (e.g. to test `min_reader_format > supported_format_version` for `update_required`).
- `tombstones`: initial tombstone records `{ "device_id", "path", "content_hash", "deleted_at" }`.
- `devices`: map of `<device-key> -> { "device_id" (uuid), "label", "platform", "bound_route", "local_files", "base_state", "checkpoint" }`.
- `base_state`: map of path to `{ "content_hash": "sha256:<64 lowercase hex>", "revision": "<non-empty revision>" }`, representing the device's last-known common version.
- `last_sync_at`: optional UTC time of the last completed sync, for scenarios that compare device age with retention.
- `checkpoint`: an opaque string or `null`; fixtures compare it only for equality and must not encode provider-specific cursor formats.

---

## 4. Fault injection (`faults`)

Each fault entry is consumed by the first matching adapter action during the scenario; `occurrence` counts matching actions from the start of the scenario. A fault is injected before that action changes remote state. `partial_listing`, `lost_cursor`, and `duplicate_listing` apply only to `list`; a `partial_listing` supplies `omitted_paths` and marks the result incomplete; `duplicate_listing` repeats each visible entry in the result; `crash_process` simulates process interruption at the matching action; `cancel_token` returns the normal cancellation result. Each fault entry specifies:
- `id`: unique fault label within the scenario.
- `on_action`: `"list"`, `"get"`, `"put"`, `"delete"`, `"move"`, `"checkpoint"`, `"replace_local"`, `"stage_delete"`, `"publish_tombstone"`, or `"any"`.
- `path`: optional path filter (omit to match any path).
- `occurrence`: `1`-based call count on which to trigger (default `1`).
- `fault`: one of `offline`, `auth_expired`, `rate_limited`, `quota_exceeded`, `permission_denied`, `provider_5xx`, `precondition_failed`, `partial_listing`, `lost_cursor`, `duplicate_listing`, `crash_process`, `cancel_token`.
- For a `precondition_failed` fault with `path`, optional `concurrent_content` simulates an external edit before the guarded action rejects its stale expectation. It changes the active device's local file for `replace_local`, or the remote file for `put` and `stage_delete`.
- `replace_local` hooks the guarded install of a download. `stage_delete` hooks the guarded move of a remote folder file. `publish_tombstone` hooks publication after durable staging; its path filter uses the content path. A crash at publication leaves staging and journal intact. The in-memory runner can emulate these folder capabilities.
- Optional `retry_after_seconds` (for `rate_limited`) or `http_status` (for `provider_5xx`).

---

## 5. Operations (`operations`)

Supported `op` values:
- `advance_clock`: `{ "op": "advance_clock", "days": 91 }` or `"seconds": 60`
- `local_write`: `{ "op": "local_write", "device": "mac", "path": "notes/a.md", "content": "..." }`
- `local_delete`: `{ "op": "local_delete", "device": "mac", "path": "notes/a.md" }`
- `local_rename`: `{ "op": "local_rename", "device": "mac", "from_path": "a.md", "to_path": "b.md" }`
- `remote_write`: `{ "op": "remote_write", "path": "notes/a.md", "content": "..." }` (simulates an out-of-band remote edit)
- `remote_delete`: `{ "op": "remote_delete", "path": "notes/a.md" }`
- `sync`: `{ "op": "sync", "device": "mac", "expect_error": null }` (or expected error code from `spec/ERRORS.md`)
- `confirm_pending_deletions`: `{ "op": "confirm_pending_deletions", "device": "mac" }`
- `connect_route`: `{ "op": "connect_route", "device": "mac", "route": "github", "expect_error": "route_mismatch" }`
- `cancel_sync`: `{ "op": "cancel_sync", "device": "mac" }` (requests cancellation before the following `sync`; cancellation during an in-flight sync is injected with a `cancel_token` fault).

The schema defines the required fields for each operation and rejects extra fields. `sync.expect_error` is the error expected from that operation; the final result, when asserted, must match the last sync or route connection for that device. Earlier operation errors can differ from the final status.

---

## 6. Expected outcomes (`expected`)

- `remote_files`: exact map of expected `path -> { "content": "..." }` on the remote.
- `devices.<key>.local_files`: exact map of expected `path -> "<content>"` on that device.
- `devices.<key>.conflicts`: expected conflict copy paths reported by `list_conflicts()`.
- `devices.<key>.last_error`: expected error code (from `spec/ERRORS.md`) or `null`.
- `devices.<key>.last_report`: expected counts/flags in `SyncReport`.
- `devices.<key>.checkpoint`: expected opaque checkpoint value or `null` after the scenario.
- `devices.<key>.base_state`: optional expected common-state map after the scenario.
- `remote_metadata`: optional expected JSON objects by workspace path. Assert exact contents for the named objects only.
- `adapter_action_counts`: optional expected counts for the listed user-content actions across the scenario. Count attempts, including rejected or interrupted calls. Workspace metadata operations are excluded. Omitted actions are not asserted.
- `tombstones_count`: optional expected number of active tombstones.
- `invariants`: optional named invariants, using the names defined by the A8 checker (initial set: `no_data_loss`, `checkpoint_not_advanced_on_error`, `idempotent_duplicate_delivery`, `unknown_metadata_preserved`). The checker must reject an unknown invariant name.

---

## 7. Minimum coverage required in Step A8

The `fixtures/` suite created in Step `A8` must include at least one scenario for:
1. Every row of the three-way comparison table (`ARCHITECTURE.md` §5.1).
2. Conflict copy naming and convergence across two devices (`§5.3`).
3. Conditional write failure (`precondition_failed` / 409/412) triggers re-read and re-classify, never overwrite (`RULES.md` §5.4).
4. Confirmed deletions vs missing file in a `partial_listing` (`§5.4`).
5. Tombstone retention expiry after `90` days and safe full reconcile (`§5.4`).
6. Mass-deletion guard (`> 25%` or `> 50` files) returning `confirmation_required`, then completing after `confirm_pending_deletions` (`§5.4`).
7. Newer `min_reader_format` returning `update_required` and preserving unknown fields (`§5.4`, `RULES.md` §5.7).
8. Same-cycle rename detection using server-side `move` (`§5.5`).
9. Route mismatch returning `route_mismatch` (`§5.6`).
10. Crash/interruption mid-sync (`crash_process`), duplicate delivery, lost cursor, `offline`, `auth_expired`, `rate_limited` (429), `provider_5xx`, `quota_exceeded`, and `cancel_token` (`RULES.md` §10.2).
