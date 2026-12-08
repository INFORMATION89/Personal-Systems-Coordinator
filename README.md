# Personal Systems Coordinator

A provider-neutral foundation for optional data synchronization and interoperability across a family of personal applications.

**Status: integrate reviewed baseline; private alpha and first real Windows/Android Commonplace consumer before stable PSC 1.0. The first release targets Windows and Android; macOS follows later.**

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
- [App integration guide](docs/APP_INTEGRATION.md) — package setup, workspace connections, sync and compatibility.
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

Owner-approved 2026-12-07 delivery: [baseline/private alpha #85](https://github.com/INFORMATION89/Personal-Systems-Coordinator/issues/85) → [Windows/Android Commonplace #86](https://github.com/INFORMATION89/Personal-Systems-Coordinator/issues/86) → [private beta/stable acceptance #87](https://github.com/INFORMATION89/Personal-Systems-Coordinator/issues/87). Bring forward minimal Windows SDK and native host for alpha; keep the macOS package building. New providers and stable publication remain separately gated. [Commonplace companion plan](https://github.com/INFORMATION89/Commonplace/pull/7).

- The owner approved Design Freeze on 2026-11-30 after the design review and its sync safeguards merged.
- Commonplace is the lead client and drives the first research and development; Solstice follows.
- Sync covers one person's own devices only, and the synced content is simple files: Markdown, images and JSON.
- Decided: Rust; first release on Windows and Android, macOS later (its SDK already builds); Windows/Android first real consumer alpha; GitHub and local-folder routes in the first stable release; plain files; Apache-2.0. See [Decisions](docs/DECISIONS.md) and [Architecture](docs/ARCHITECTURE.md).
- Verified in stand-alone experiments: [Rust host bindings](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/10), [Nextcloud behavior](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/8), [GitHub sync and uploads](prototypes/a4-github/README.md), and [Google Drive access](prototypes/a5-drive/README.md).
- The Rust synchronization engine, local-folder and GitHub adapters, public UniFFI bindings, macOS Swift package and Android AAR are implemented. All 58 [offline scenarios](fixtures/README.md) pass against in-memory storage and device-local SQLite state; GitHub replay covers 49 applicable shared scenarios with the other nine classified. Local recovery and scale evidence is recorded in [B24](docs/B24_RECOVERY_TESTS.md).
- The [pre-release simplification](docs/SIMPLIFICATION_REVIEW_2026-12-06.md) is closed: the reviewed S0–S6 work is integrated, and no further refactoring is planned before Commonplace integration.
- As of 2026-12-07, the latest main Rust workspace run [passed on Ubuntu and macOS](https://github.com/INFORMATION89/Personal-Systems-Coordinator/actions/runs/47577830402). Native package/emulator tests passed earlier; live GitHub, signed Keychain, physical phone acceptance, independent security review and release clearance remain open. See the [task board](docs/TASK_BOARD.md), [session handoff](continue.md) and [release acceptance handoff](docs/RELEASE_ACCEPTANCE_HANDOFF.md).

See the [developer CLI guide](crates/psc-cli/README.md) for connection and disconnection commands.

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
