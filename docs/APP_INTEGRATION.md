# Integrate PSC into an app

PSC synchronizes app-owned files across one person's devices. The app owns its
content, storage choices, settings and user interface. Use PSC's public `Psc`
handle to connect and sync. The first-release routes are a local workspace
folder and a private GitHub repository.

## Build the host package

- **macOS.** Build the [Swift package](../bindings/macos/README.md) and add it as
  a local Swift package dependency. Import `PSC`. Start with the included sample
  and its app-private folder. A signed host with Keychain access is needed to
  verify GitHub authorization end to end.
- **Android.** Build the AAR and Android sample using the instructions in
  [B20](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/52).
  The AAR contains the Kotlin API and native libraries for arm64 and x86_64.
  Declare the companion dependencies in the Android package README when
  consuming the AAR directly. The sample includes Keystore, a Custom Tabs
  hand-off and a WorkManager folder sync.
- **Windows (private alpha).** Build the NuGet package using the
  [Windows instructions](../bindings/windows/README.md). It holds the C# API,
  a Credential Manager credential store, a single-process file coordinator and
  native libraries for x64 and arm64. The
  [C# sample](../bindings/windows/sample/Program.cs) connects a folder, syncs and
  reads status.

Keep the generated bindings and native libraries from the same build. The
[Swift sample](../bindings/macos/Sources/PSCSample/PSCSample.swift) shows the
generated calls, including `beginConnect`, `completeConnect` and `syncNow`.

## Configure the app and its storage

1. Keep `appId` and `appFolderName` consistent across devices. Set
   `appDisplayName`, `appFormat`, `appVersion` and a user-facing
   `deviceLabel` before constructing `Config`.
2. Create the local content and private state directories. Supply their paths
   as `localFolder` and `dataDir`. Give each app and workspace its own state
   directory, outside both app content and shared workspace storage. Keep
   content and private recovery staging on the same volume for atomic moves.
3. Supply a `FileCoordinator` for folder initialization and sync on either
   route. Its lease must cover every writer to the directories PSC requests,
   including app saves and background jobs, until PSC releases it. Folder sync
   also leases the shared workspace. The lease may cross worker threads.
   Refuse a lease when you cannot coordinate all writers. The samples'
   process-local coordinators suit app-private paths with cooperating writers.
4. For GitHub, supply the app's client ID in `providerClientIds["github"]` and
   provide `PlatformServices`. Store credentials in the OS-backed secure
   store by the key PSC supplies. Keep access tokens, refresh tokens and
   sign-in data out of workspace files, UI diagnostics and logs. Treat the
   platform network hint as advisory.

PSC has defaults for file types and size limits. If the app overrides the
extension allowlist or ignore patterns, its supplied list replaces the defaults
for that field. See the [configuration reference](../spec/CONFIG.md) and the
[public binding](../crates/psc-ffi/src/api/config.rs).

### Sync one more file

`ConfigOverrides.extraFilePath` names one file, relative to the app folder, such
as `.app/roles.json`. PSC syncs it together with its conflict copies, even when
`allowedExtensions` leaves out its extension. No other file of that kind travels.

- The match is exact, including capital letters.
- `ignoredNames` still applies, to the file and to the folders above it.
- A device without the setting, or with an older PSC, leaves the file alone. It
  does not record it as deleted.
- When two devices change the file, PSC keeps both versions as it does for notes.
  The app decides what to do with the copy.
- If the setting is taken away while a conflict copy is unfinished, the copy
  waits in private staging and notes keep syncing. It is written once the
  setting is back.

### Sync one more folder

`ConfigOverrides.extraFolderPath` names one folder, relative to the app folder,
such as `.app/dates`. PSC syncs the `.json` files directly inside it, with their
conflict copies. Deeper folders and other types stay behind unless
`allowedExtensions` already covers them.

- The folder match is exact, including capital letters. `ignoredNames` still applies.
- Removing these files never asks for deletion approval, and they are not offered
  in the removed notes list.
- A device without the setting leaves the files alone and does not record them as
  deleted.

## Connect or disconnect

| User action | Calls and expected result |
| --- | --- |
| Join a folder workspace | Call `beginConnect` for the folder route and show the picker on `RequestFolder`. Send the selected path in the folder response to `completeConnect`. |
| Create a folder workspace | After the user confirms first-time setup, send the initialize-folder response with the selected path to `openOrCreateWorkspace`. PSC preserves any existing workspace identity. |
| Join a GitHub workspace | Call `beginConnect` with the private repository owner, name and optional branch. On `DeviceCode`, display the user code and open the supplied verification page in the system browser. On `Ready`, proceed with the saved authorization. Send the GitHub response to `completeConnect`. |
| Create a GitHub workspace | After explicit confirmation and the same sign-in hand-off, send the initialize-GitHub response. GitHub bootstrap requires an empty private repository. |
| Stop syncing | Call `disconnect` with local-file retention enabled. PSC clears the route binding and the corresponding GitHub credentials, when applicable. If recovery is pending, reconnect through the existing route and finish recovery first. |

Persist the selected target in the app's settings so a new app process can
repeat the connection handshake. A stored route in `status` can outlive an
active handle. Each device should use the same kind of route to a workspace.
If the user explicitly asks to remove local files on disconnect, the
coordinator's cleanup callback removes only files owned by the app and leaves
the directory in place. A cleanup failure leaves the route disconnected.

## Run sync and present status

Call `syncNow` with a time budget in milliseconds appropriate for the OS
background window and use a fresh `SyncCancellation` for each operation.
Cancellation stops at the next safe engine boundary. Handle both a thrown
binding error and a returned report's `error`. Counts and retained conflict
paths can accompany an interrupted report.

Keep the handle returned by `subscribe` alive for connection and sync events.
Query `status` from the listener and dispatch UI changes to the UI thread.
`status` exposes the active connection, bound route, running state, last
completed sync time and latest report on that handle. Use `workspaceInfo`,
`listApps` and `listDevices` for shared workspace details. Use
`nextSuggestedSyncAt` or the rate-limit delay when scheduling a retry. For
offline devices, keep local editing available and defer sync.

To sync by itself while open, an app calls `checkForChanges` on a timer and
runs `syncNow` when the answer is `Changed`. The check sends one request, takes
no file lease and writes nothing. It never renews the sign-in: with an expired
or rejected token it answers `Changed`, and `syncNow` renews it. It only looks at the shared side, so the app
still syncs after its own edits. On `RateLimited`, wait until
`nextSuggestedSyncAt` before checking or syncing again. A folder route always
answers `Changed`.

| Result | Host response |
| --- | --- |
| A conflict is reported | Use `listConflicts` to show the original and retained copy. A pending copy is still staged. Show both current versions before applying a choice under the same file coordination as an ordinary edit. Save the chosen content before removing its copy. |
| `confirmation_required` | Show the proposed removal count and total files. Moved and renamed notes are not in either number. Keep the error's `batchId`. After explicit user approval of what you showed, call `confirmPendingDeletions(batchId)`, then run sync again. If another sync proposed a different batch in the meantime, the call fails with `stale_deletion_batch`; show the new batch and ask again. |
| `stale_deletion_batch` | The batch the user approved was replaced by a later sync, so nothing was approved. Run sync, and if `confirmation_required` returns, present that batch to the user. |
| `auth_expired`, `credential_storage` | Offer sign-in again for expired authorization. When a GitHub refresh token is saved, PSC renews the access token itself: during `beginConnect`, before a sync when the token has expired or is about to, and once after GitHub rejects it while connecting or syncing. It saves the new pair through your credential store before using it, so `loadGithubCredential` must return what `saveGithubCredential` last stored, also across app processes. If another process renewed first, PSC uses the pair that process saved. A sync that cannot renew fails with `auth_expired`; one that cannot reach GitHub fails with `offline` and leaves the saved credential unchanged. Renewing early is optional: while the saved token is still valid, a failed early renewal does not fail the sync. For secure-store failure, help the user restore OS credential-store access. |
| `guard_unavailable`, `sync_in_progress` | Obtain coordinated access or wait for the running sync. Keep the files and private state intact. |
| `update_required`, `route_mismatch`, `wrong_scope` | Prompt for an app update, the existing route, or the matching workspace and state directory, respectively. |
| A file you did not change vanished from the workspace without a deletion record | PSC keeps your copy and lists it in `unavailableFiles`; a file you did edit is uploaded again. Tell the user the shared copy disappeared. |
| Incomplete listing, unavailable files or pending deletions | Surface the affected operation and keep the recoverable state. Retry through the same route after the cause is resolved. |

Use the typed variants and structured fields at the host boundary for
localized messages. See the [error specification](../spec/ERRORS.md) and
[exported errors](../crates/psc-ffi/src/api/error.rs).

## Notes a sync removed from this device

When a sync deletes a note because another device deleted it, PSC keeps the
bytes. `listRemovedNotes` returns each one, newest first, with an `id`, the
original `path`, the time and the device that deleted it. `readRemovedNote(id)`
returns the bytes. `forgetRemovedNote(id)` deletes them for good, and fails with
`sync_in_progress` while a sync still has to finish that removal.

- To restore a note, write the bytes back to its path. The next sync treats it
  as a new note and sends it to every device.
- An entry is hidden while the same bytes are at its path again. A note removed
  twice can have two entries.
- PSC never deletes kept bytes by itself, so they grow until the app forgets
  them. Clearing the app's data directory deletes them. An entry whose bytes are
  gone is not listed. A list that cannot be read is an error, not an empty list.
- Moved notes are not listed on the GitHub route. A folder workspace lists a
  renamed note under its old name.
- Deletions that happened before this version of PSC are not listed.

## Known problem: renames that change only capitals or accents

Some disks, including a Mac's default, treat `one.md` and `One.md`, or two
encodings of the same accent, as one name. There, such a rename made on another
device arrives as a conflict copy, even after the user approves the removal. No
text is lost, and the file does not take its new name. For Windows, see also
below.

## Windows file behaviour (alpha)

PSC refuses symbolic links, junctions and other reparse points inside the app and
workspace folders, replaces files atomically and keeps removed files in private
staging until the removal is settled. Known limitations of this alpha:

- **Changing only the letter case of a file name syncs** (`note.md` to
  `Note.md`). Two files whose names differ only by case cannot both exist in a
  Windows folder, so a second spelling arriving from another platform is saved
  as a conflict copy.
- **A case-only rename on one device while another edits the same note** is
  reported as a conflict on the editing device. It keeps its edit under the old
  spelling and gets the other version as a conflict copy; the edit does not
  reach other devices. PSC has no call yet to mark such a conflict resolved, so
  those two names stay unsynced on that device. To share the edit, the person
  saves it under a different name. Other files keep syncing.
- **Changing only the letter case of a folder name does not sync.**
- **A shared name that Windows cannot hold stops the sync.** Names such as
  `a?b.md` or `con.md`, created on another platform, fail the sync with
  `permission_denied` until the file is renamed there. Apps that sync to Windows
  should refuse these names on every platform.

PSC's guarantees above do not stop other writers. The packaged
`ManagedFileCoordinator` holds back only code in your app that goes through it,
in one process. Your app must run as a single instance and keep other programs
out of the registered folders. See
[file coordination and credentials](../bindings/windows/README.md#file-coordination).

## Version and compatibility

- **Package version.** The workspace currently declares version 0.1.0 in
  [Cargo.toml](../Cargo.toml). During development, pin a repository commit and
  rebuild the native package and generated API together when updating.
- **Shared PSC metadata.** Format 1 carries separate `format` and
  `min_reader_format` values. PSC preserves unknown fields when rewriting
  supported metadata. A reader below the required minimum must stop and
  surface `update_required` without changing the workspace. Package version
  numbers do not decide which metadata a device can read.
- **App content.** The host owns the schema for its Markdown, JSON and other
  allowed files. `appFormat` records the host's format in the app registry.
  The host must check that its readers can handle the app content it opens
  and carry out its own content migrations.
- **Private device state.** PSC owns the SQLite schema and its migrations.
  Test upgrades with existing device state and pending work. Keep that state
  out of shared storage and avoid opening newer state with an older build.

For the first stable release, the proposed package policy is patch versions
for compatible fixes, minor versions for compatible API additions, and major
versions for breaking changes to the documented host API. Ship paired source
and native artifacts for each package version, with release notes for schema,
migration or platform requirements. Review that public commitment and any
breaking change with the owner before publishing. The workspace format rules
apply independently of the package policy.
[Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html) ·
[Workspace format rules](ARCHITECTURE.md#json-formats-v1)
