# PSC host bindings

B18 exports a `Psc` handle for Swift and Kotlin.
It connects to an existing folder or private GitHub workspace and reads its
identity, registered apps, this app's device status records, and device-local
conflicts. Keep the
returned subscription handle alive to receive connection events. Hosts may query
updated status from a callback.

The host supplies its content directory and a private device-state directory.
Use a separate state directory for each workspace. PSC creates an app-scoped
SQLite database there when the folder handshake succeeds. Put the directory
outside both the workspace and the app's synchronized content.

Disconnect keeps local files and conflict records. It refuses to discard a
binding when an interrupted operation still needs recovery. For GitHub, the
constructor takes platform services backed by the host's secure credential
store. PSC can reuse a saved access token while it is valid. When sign-in is
required, present the device code and open its verification URL in the system
browser before completing the handshake. PSC clears the host-store key on
disconnect. An explicit request to remove local files calls the host's
`remove_app_files` callback **after** the route is cleared and pending recovery
has been checked. The host applies its own app-data retention policy. If cleanup
fails, the route stays disconnected and PSC reports `local_cleanup_failed`.

## Initialize and sync

After `begin_connect`, pass `InitializeFolder` or `InitializeGitHub` to
`open_or_create_workspace` to authorize first-time setup. Existing workspace
markers are preserved. GitHub bootstrap applies to an empty private repository.
Calling `open_or_create_workspace` without a response reads the active workspace.

Folder initialization and both sync routes require a `FileCoordinator` supplied
to the constructor. The host grants a lease only when it can exclude every
writer of the requested directories until release. For a folder sync this covers
device content, private recovery staging, and the shared workspace. For GitHub
it covers the local directories. Device content and recovery staging must be on
the same volume for atomic guarded moves. Hosts that cannot coordinate these
paths get `guard_unavailable` before any sync writes.

`sync_now` returns a structured report with operation counts and any failure.
The optional time budget is in milliseconds. Cancellation stops at a safe
engine boundary. Retain a subscription to receive start and finish events and
read the latest report from `status`. The [app integration guide](../../docs/APP_INTEGRATION.md)
covers native packages, coordinators, secure stores and user-facing sync behavior.

## Generate Swift and Kotlin

From the repository root on macOS or Linux, build the host library and the
generator:

```sh
cargo build --locked -p psc-ffi --features bindgen
```

For macOS use `libpsc_ffi.dylib` and for Linux use `libpsc_ffi.so`. Pass the built
library to the generator:

```sh
cargo run --locked -p psc-ffi --features bindgen --bin psc-bindgen -- \
  generate --library target/debug/libpsc_ffi.dylib --language swift --language kotlin \
  --no-format --out-dir /tmp/psc-bindings
```

Generated files are build artifacts. The Rust API tests run against synthetic
folder metadata and SQLite state:

```sh
cargo test --locked -p psc-ffi
```
