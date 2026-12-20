# Personal Systems Coordinator

PSC is a sync engine for a family of personal apps. It keeps the files an app owns identical across a person's devices and stores them in whatever place that person already has, such as a folder on disk or a private GitHub repository. WebDAV and Google Drive are planned. It is written in Rust and runs inside the apps. There is no PSC server or account to set up.

Commonplace is the first app using it. Solstice comes next.

## Sync

Each app gets its own folder inside a workspace. PSC scans that folder, compares it with the remote copy, and applies the differences in both directions. What it has already seen is stored in a small SQLite database on each device, so a restart picks up where the last run stopped.

Content stays as plain Markdown, images and JSON. PSC doesn't read inside them.

## Data Retention

The person using the app chooses where the data goes. A folder they control and a private GitHub repository work today; WebDAV and Google Drive are planned for a later version. PSC has no backend, relay or hosted coordinator in between, and nothing to sign up for. If PSC is removed, the notes remain ordinary files in the place that was picked.

The device database keeps file records, checkpoints and unresolved conflicts. The synced content never goes there, so deleting the database resets sync state on that device while the files stay as they are.

## Conflicts and recovery

Two devices can edit the same note before either has synced. PSC keeps both versions and records the conflict, so the app can ask which one to keep instead of silently choosing. A transfer interrupted by a lost connection or a closed laptop is staged first and resumed from a journal, so the workspace doesn't end up half-written.

## Platforms

The Rust core is wrapped for Windows, macOS and Android. The first release targets Windows and Android. The macOS package keeps building in CI and follows later.

## Try it

The demo needs only the Rust toolchain. It creates two simulated devices and a shared folder, syncs a note between them, then edits the same note on both to show that neither version is lost.

```sh
cargo run --locked -p psc-cli -- demo
```

A real device database can also be inspected:

```sh
cargo run --locked -p psc-cli -- status /path/to/state.sqlite
cargo run --locked -p psc-cli -- conflicts /path/to/state.sqlite
```

## Adding PSC to an app

Apps reach PSC through the public `Psc` handle. They configure the app identity and directories, connect a route, and then run sync. Each app keeps its own domain model, UI and local database.

Start with the [app integration guide](docs/APP_INTEGRATION.md). The host packages have their own instructions for [Windows](bindings/windows/README.md), [macOS](bindings/macos/README.md) and [Android](bindings/android/README.md). Configuration and errors are described in [spec/CONFIG.md](spec/CONFIG.md) and [spec/ERRORS.md](spec/ERRORS.md).

## Development

```sh
cargo fmt --all --check
ci/clippy_ratchet.sh
cargo test --workspace --all-features --locked
```

The [architecture document](docs/ARCHITECTURE.md) explains how the crates fit together. [AGENTS.md](AGENTS.md), [RULES.md](RULES.md) and [CLEAN_ROOM.md](CLEAN_ROOM.md) cover the working rules for contributors and AI agents.

Other documents cover the [product overview](docs/PRODUCT_OVERVIEW.md), [principles](docs/PRINCIPLES.md), [decisions](docs/DECISIONS.md), [glossary](docs/GLOSSARY.md), [implementation plan](docs/IMPLEMENTATION_PLAN.md) and [task board](docs/TASK_BOARD.md).

## License

Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE). Third-party credits are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
