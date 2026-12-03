# Personal Systems Coordinator

A provider-neutral foundation for optional data synchronization and interoperability across a family of personal applications.

**Status: Phase B is underway.**

Licensed under the [Apache License 2.0](LICENSE); third-party code credits are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). PSC is open source so that anyone can see exactly how their data is handled.

The project explores how applications such as Solstice, Commonplace (notes), Clock and Calendar can keep user-controlled data available across the user's devices without requiring us to operate a proprietary cloud or mandatory account system.

The intended model is permanently decentralized, local-first and provider-neutral: applications own their domain data; users choose whether to synchronize it and which existing storage provider or folder to use. PSC itself will never operate a centralized backend, first-party cloud storage, hosted coordinator, content relay, managed storage, or mandatory account system.

## Start here

- [Product overview](docs/PRODUCT_OVERVIEW.md) — purpose, scope and boundaries.
- [Principles](docs/PRINCIPLES.md) — product and privacy constraints.
- [Research plan](docs/RESEARCH_PLAN.md) — goals, research work packages and sequencing before selecting an architecture.
- [Commonplace integration](docs/INTEGRATION_COMMONPLACE.md) — the notes app and lead client: Markdown notes, images and workspace JSON.
- [Solstice integration](docs/INTEGRATION_SOLSTICE.md) — second client: small preference JSON.
- [Decision register](docs/DECISIONS.md) — confirmed direction and unresolved choices.
- [Architecture and design decisions](docs/ARCHITECTURE.md) — the approved design for PSC.
- [Task board](docs/TASK_BOARD.md) — assignments and current task status.
- [Implementation plan](docs/IMPLEMENTATION_PLAN.md) — build steps and prerequisites through the first release.
- [Future integrations](docs/FUTURE_INTEGRATIONS.md) — far-future context: Clock Pomodoro sync, the Solstice menubar app, Calendar ↔ Commonplace mentions.
- [Glossary](docs/GLOSSARY.md) — working vocabulary (PSC, Meridian, adapter, workspace, namespace...).

## Working rules

- [Agent instructions](AGENTS.md) — mandatory reading for any AI agent (loaded by Claude Code through `CLAUDE.md`).
- [Rules](RULES.md), [Clean-room policy](CLEAN_ROOM.md), [AI policy](AI_POLICY.md) and [AI cost policy](AI_COST_POLICY.md).
- Optional tool guides in [docs/agent-guides](docs/agent-guides/), including the owner's [Mac setup guide](docs/agent-guides/MAC_SETUP_FOR_OWNER.md) and [test resources guide (A0b)](docs/agent-guides/TEST_RESOURCES_FOR_OWNER.md).

## Research findings

Initial provider and architecture research is documented:
- [Provider comparison](docs/research/PROVIDER_COMPARISON.md)
- [GitHub sync patterns](docs/research/GITHUB_SYNC_PATTERNS.md) — how Obsidian plugins and Konode sync with GitHub, and what PSC takes from them
- [Provider candidates](docs/research/PROVIDER_CANDIDATES.md) — every service Konode supports, checked against PSC's needs
- [Provider authorization](docs/research/PROVIDER_AUTHORIZATION.md) — Google Drive, Apple, Microsoft, Dropbox; registration recommendation
- [Platform constraints](docs/research/PLATFORM_CONSTRAINTS.md)
- [Sync semantics and architecture options](docs/research/SYNC_SEMANTICS.md)
- [Security, authorization and consent](docs/research/SECURITY_AND_CONSENT.md)
- [Calendar integrations](docs/research/CALENDAR_INTEGRATIONS.md) — boundary notes only; calendar services are the future Calendar app's responsibility
- [Existing synchronization systems and reusable technologies](docs/research/EXISTING_SYSTEMS_AND_TECHNOLOGIES.md)

The [Phase A experiments](docs/IMPLEMENTATION_PLAN.md#2-phase-a--decide-no-product-code) informed the approved design. Drive support is planned for version 1.1 and remains subject to the safety checks in the [decision register](docs/DECISIONS.md).

## Current status

- The owner approved Design Freeze on 2026-11-30 after the design review and its sync safeguards merged.
- Commonplace is the lead client and drives the first research and development; Solstice follows.
- Sync covers one person's own devices only, and the synced content is simple files: Markdown, images and JSON.
- Decided: Rust; macOS first, then Android; GitHub and local-folder routes in the first release; plain files; Apache-2.0. See [Decisions](docs/DECISIONS.md) and [Architecture](docs/ARCHITECTURE.md).
- Verified in stand-alone experiments: [Rust host bindings](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/10), [Nextcloud behavior](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/8), [GitHub sync and uploads](prototypes/a4-github/README.md), and [Google Drive access](prototypes/a5-drive/README.md).
- The Rust workspace, offline scenario runner, file models, device-local state, and local file scanner have merged. All 58 [offline scenarios](fixtures/README.md) pass against in-memory storage and device-local SQLite state. Folder and GitHub adapters also have offline coverage. Live GitHub validation remains open. See the [task board](docs/TASK_BOARD.md) and [session handoff](continue.md).

## Connect and disconnect a developer workspace

On macOS or Linux, select an initialized workspace. Place the SQLite database
in a device-local directory outside the workspace. Supply the app ID, its
workspace folder name, and a device UUID for a new database.

```sh
psc-cli connect device.sqlite sample Sample "$DEVICE_UUID" folder /path/to/workspace
PSC_GITHUB_CLIENT_ID="$PSC_TEST_CLIENT_ID" \
  psc-cli connect device.sqlite sample Sample "$DEVICE_UUID" github test-owner/psc-sync-test
psc-cli status device.sqlite
psc-cli disconnect device.sqlite
```

GitHub connect verifies that the repository is private and writable. The branch
defaults to `main`. Supply a branch name after the repository to choose another.
For an empty test repository, append `--bootstrap <workspace-uuid>` and use a
new database path. This enables the adapter's guarded first commit. If the test
GitHub App client ID is absent, the CLI reads a test access token from standard
input. Credentials are held only for the duration of the command.

Folder connect reads workspace metadata without requiring permission to modify
the shared folder. Folder initialization and guarded sync are separate
operations. Disconnect retains the files, device ID, and conflict records and
clears the old route's checkpoint and comparison state. If recovery is pending,
finish it through the original route before disconnecting.

## Non-goals

This project is not intended to become:
- a mandatory account system for the application family;
- a centralized backend, hosted coordinator, content relay, or managed storage service operated by PSC;
- a first-party cloud storage business;
- a replacement for Google Calendar, Apple Calendar or other external services;
- an opaque database that traps the user's data;
- a reason for each application to surrender ownership of its own domain model;
- a UI framework, design system, or application shell for consuming products. Each app defines its own user interface and architecture.

See the documents above before proposing implementation work.
