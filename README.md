# Personal Systems Coordinator

PSC is a sync engine for a family of personal apps. It keeps the files an app owns identical across a person's devices and stores them in a place that person already has, such as a folder on disk or a private GitHub repository.

**Status:** in development. Commonplace uses it in its private alpha, and Solstice comes next. The first release targets Windows and Android.

## What it does

- **Syncs each app's folder.** Each app gets its own folder inside a workspace. PSC scans it, compares it with the remote copy and applies the differences in both directions. A small SQLite database on each device remembers what it has seen, so a restart picks up where the last run stopped.
- **Leaves content alone.** Notes stay as plain Markdown, images and JSON, and PSC doesn't read inside them.
- **Stores data where the person chooses.** A folder they control and a private GitHub repository work today. WebDAV and Google Drive are planned. There is no PSC server, relay or account. If PSC is removed, the files stay where they were.
- **Keeps both sides of a conflict.** When two devices edit the same note before syncing, PSC keeps both versions and records the conflict so the app can ask which to keep.
- **Recovers from interrupted transfers.** A transfer cut off by a lost connection or a closed laptop is staged first and resumed from a journal, so the workspace doesn't end up half-written.

The device database holds file records, checkpoints and unresolved conflicts, never the synced content. Deleting it resets sync state on that device and leaves the files as they are.

## Try it

The demo needs only the Rust toolchain. It creates two simulated devices and a shared folder, syncs a note between them, then edits the same note on both to show that neither version is lost.

```sh
cargo run --locked -p psc-cli -- demo
```

To inspect a real device database:

```sh
cargo run --locked -p psc-cli -- status /path/to/state.sqlite
cargo run --locked -p psc-cli -- conflicts /path/to/state.sqlite
```

## Use

Apps reach PSC through the public `Psc` handle. They configure the app identity and directories, connect a route, then run sync. Each app keeps its own domain model, UI and local database.

Start with the [app integration guide](docs/APP_INTEGRATION.md). The host packages have their own instructions for [Windows](bindings/windows/README.md), [macOS](bindings/macos/README.md) and [Android](bindings/android/README.md). Configuration and errors are in [spec/CONFIG.md](spec/CONFIG.md) and [spec/ERRORS.md](spec/ERRORS.md).

## Platforms

The Rust core runs inside the apps and is wrapped for Windows, macOS and Android. The first release targets Windows and Android. The macOS package keeps building in CI and follows later.

## Documentation

| If you want to… | Read |
| --- | --- |
| Understand the product | [Product overview](docs/PRODUCT_OVERVIEW.md) · [Principles](docs/PRINCIPLES.md) · [Glossary](docs/GLOSSARY.md) |
| See what has been decided | [Decisions](docs/DECISIONS.md) |
| See what is being built | [Implementation plan](docs/IMPLEMENTATION_PLAN.md) · [Task board](docs/TASK_BOARD.md) |
| Understand the code | [Architecture](docs/ARCHITECTURE.md) |
| Change the code | [AGENTS.md](AGENTS.md) · [RULES.md](RULES.md) · [CLEAN_ROOM.md](CLEAN_ROOM.md) |

## Development

```sh
cargo fmt --all --check
ci/clippy_ratchet.sh
cargo test --workspace --all-features --locked
```

## License

Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE). Third-party credits are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
