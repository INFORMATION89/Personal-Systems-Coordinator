# PSC host bindings

The first B18 implementation exports a draft `Psc` handle for Swift and Kotlin.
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
disconnect. GitHub initialization, guarded sync, and native packages are
follow-up work.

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
