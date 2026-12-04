# PSC for macOS

This directory contains the Swift package template, host services and a SwiftUI
sample. Generate the Swift bindings and native artifacts with the workspace's
pinned Rust toolchain. Xcode and both Rust macOS targets are required for the
universal XCFramework.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
bindings/macos/build-package.sh /path/to/new/psc-swift
swift test --package-path /path/to/new/psc-swift
swift run --package-path /path/to/new/psc-swift PSCSample
```

The generated package includes a static library for Apple Silicon and Intel
macOS. The PSC target exposes the generated public API plus the macOS host
helpers. The sample's folder mode creates a dedicated workspace under
Application Support. Connect the sample folder, write a sample note, and sync to
exercise that route. Keep other writers out of the sample directories.

For the GitHub route, use an initialized private test workspace and the
dedicated test GitHub App. Set up Keychain access for the signed host target and
use a unique service name in `KeychainServices`. The Data Protection Keychain
may reject unsigned or incorrectly entitled builds. The sample opens the
GitHub verification page in the system browser after receiving the device code.
`BrowserHandoff.start` uses `ASWebAuthenticationSession` for routes that return an
app redirect.

The file coordinator accepts only explicitly registered directories. A host
must know that every writer cooperates with coordination on those directories,
including its own content writes. The coordinator refuses access if the host
cannot establish its lease. PSC synchronizes the local content and private
recovery directories on the same volume. The sample never claims coordination
for arbitrary locations or uncontrolled editors.
