# PSC first-release candidate notes

Draft for owner review. Add the approved version, date and download links
after the release decision.

## What the candidate includes

- Local-first synchronization for app-owned Markdown, images and JSON files.
  PSC uses a user-selected provider or workspace folder and runs inside the
  consuming application.
- Folder and private GitHub routes. The macOS and Android host samples show
  secure credential storage, browser sign-in, coordinated writes and sync
  status. The Android sample also shows a WorkManager folder sync.
- Conflicting edits preserve a second copy for the app to present. Unusually
  large batches of removals require user approval. Interrupted operations can
  be retried from the existing device state.
- A Swift package with a universal macOS XCFramework and an Android AAR with
  arm64 and x86_64 libraries. Integrators should use bindings and native
  binaries built from the same candidate revision.

## Verification and scope

The standalone packages and offline scenarios have CI coverage. Before
publication, record the signed macOS host and physical Android phone results
for the private GitHub route, including offline-edit convergence and conflict
copies. For a local workspace, the host must coordinate every writer in the
directories covered by PSC's lease.

WebDAV, Google Drive and Windows are planned for version 1.1. Use the package
instructions and compatibility notes checked into the released revision.
