# Research Plan

**Status:** open research agenda · refreshed 2026-11-28 · independent Opus review planned before any architecture decision

This plan starts from what Personal Systems Coordinator (PSC) is trying to achieve, derives the questions that must be answered before implementation, and organizes them into work packages with deliverables, dependencies and exit criteria. Research must distinguish documented provider capabilities, test results and assumptions. Nothing in this plan selects a provider, protocol, language or license.

## 1. What PSC is trying to achieve

Derived from the [Product overview](PRODUCT_OVERVIEW.md), [Principles](PRINCIPLES.md) and [Decision register](DECISIONS.md):

| Goal | Meaning | Hard constraint attached |
|---|---|---|
| **G1 Cross-device continuity** | One person's user-approved app data follows them between their own devices (for example phone → their cloud provider → PC). Commonplace first (notes, images, workspace JSON), then Solstice (preference JSON). Synced content is limited to Markdown, images and JSON. | Through storage the user already controls; PSC never operates a backend, relay, managed storage or account system. |
| **G2 Cross-app interoperability** *(secondary)* | Independent apps (Solstice, Commonplace, Clock, Calendar) can reference and display each other's data through explicit contracts. | Each app keeps ownership of its domain model; no app silently rewrites another's records. |
| **G3 Local-first** | Every app is fully useful offline, without a connected provider and during provider failures. | Sync is eventual and opportunistic; status must be honest. |
| **G4 Trust and control** | The person can see, choose, pause, export and disconnect what syncs, where and why. | Per-purpose consent; least privilege; no silent sync of location, raw weather data or credentials. |
| **G5 Provider neutrality** | Apps depend on PSC contracts, not on Drive/iCloud/OneDrive APIs; a plain folder is first-class. | Capability differences are declared and disclosed, not hidden. |
| **G6 Sustainable shared infrastructure** | Every app the owner builds can plug into PSC. PSC is maintained over time, distributed lawfully, and good enough for apps that other people (for example friends) will use, including devices and apps updated at different times. | PSC prescribes no UI or app architecture; no implementation language is preferred in advance. |

A research question belongs in this plan only if answering it advances one of these goals or tests one of these constraints.

**Scope limits (agreed 2026-11-28):**
- Sync is for one person's own devices. Sharing with other people or collaboration is not a PSC feature.
- PSC syncs simple files: Markdown, images and JSON. It is not a database, and no CRDT or general merge engine is needed for this content unless a later decision says otherwise.
- Commonplace leads; research questions are answered first for Commonplace's needs.

## 2. Where the current research stands

| Report | Goals served | Covers well | Known gaps |
|---|---|---|---|
| [Provider comparison](research/PROVIDER_COMPARISON.md) | G1, G5 | Categories of storage, change feeds, OAuth flows, Drive multi-app risk | Per-provider quotas, pricing, deletion semantics, revocation, account migration; who owns the OAuth app registration; native `drive.file` folder selection; iCloud Drive container sharing |
| [Platform constraints](research/PLATFORM_CONSTRAINTS.md) | G3, G5 | Folder access and background limits on Android/iOS/macOS/Windows | Whether cloud DocumentsProviders/File Providers support directory selection; dot-folder visibility; Linux feasibility criteria |
| [Sync semantics](research/SYNC_SEMANTICS.md) | G1, G3 | Layering, conflict policy by data class, tombstones, lifecycle | No portable data contract or workspace format yet; no fixtures |
| [Security and consent](research/SECURITY_AND_CONSENT.md) | G4 | OAuth for native apps, consent purposes, encryption trade-offs | Shared-folder files as untrusted input; record authenticity; cross-ecosystem key transfer |
| [Calendar integrations](research/CALENDAR_INTEGRATIONS.md) | — | Boundary between calendar services and PSC sync | Out of PSC scope: belongs to the future Calendar app (see WP9) |
| [Existing systems](research/EXISTING_SYSTEMS_AND_TECHNOLOGIES.md) | G1, G6 | Patterns from Joplin, Obsidian, any-sync, CRDT libraries | Licenses and maintenance activity; evaluation against a concrete PSC data flow |
| *(none yet)* | G2 | — | Cross-app references, namespaces, ownership enforcement |
| *(none yet)* | G6 | — | Shared-core technology and bindings; licensing and monetization |

## 3. Work packages

Each work package (WP) lists the question, the goals it serves, the deliverable and what "done" means. Proposed deliverable paths are under `docs/research/`.

### WP1 — Provider registration and authorization ownership *(blocking)*

**Goals:** G1, G2, G5 · **Deliverable:** `research/PROVIDER_AUTHORIZATION.md` plus a proof-of-concept report

**Progress (2026-11-28):** desk research done for all six questions; see [Provider authorization](research/PROVIDER_AUTHORIZATION.md). Recommendation for owner review: one family-level registration per provider (§12). Blocked on owner approval for a Google test project, then experiments E1–E9 (tier S; tier O does no code for now).

PSC is a library, not an app. Someone must own each provider registration (Google Cloud project and OAuth clients, Microsoft Entra app, Dropbox app). That choice decides verification burden, quota sharing, user caps for unverified apps, consent-screen branding and whether separate apps can share one workspace.

Questions:
1. Who owns provider registrations: PSC's maintainers, each consuming app, or a family-level registration? What are the operational and legal implications of each, given that a registration is not a PSC-operated backend but does carry obligations?
2. How does a native Android, iOS or desktop app obtain `drive.file` access to an existing folder? Which picker flows are officially supported outside the web?
3. Under `drive.file`, does granting a parent folder grant access to its existing and future children? Does it work across separate OAuth clients in the same project, and across separate projects?
4. Are Drive quotas per project, per user or both, and what do they mean for a family of apps sharing one registration?
5. Apple: how do iCloud Drive ubiquity containers and CloudKit containers behave across apps from the same team? Can separate apps share one iCloud Drive folder?
6. Microsoft Graph and Dropbox: what scopes give least-privilege access to one app folder or user-selected folder, and can several apps share it?
7. GitHub: a PSC GitHub App on one private repository versus a fine-grained token (Konode's route); see §13 of the report.

Done when: the multi-app Drive experiment (steps in [Provider comparison §2](research/PROVIDER_COMPARISON.md#2-google-drive)) has run on at least Android plus one desktop OS, and the report recommends one or more registration models with their trade-offs for owner review.

### WP2 — User-selected folder baseline

**Goals:** G1, G3, G5 · **Deliverable:** prototype report appended to `research/PLATFORM_CONSTRAINTS.md`

Questions:
1. Do Google Drive, OneDrive, Dropbox and iCloud expose directory (tree) selection through Android's Storage Access Framework and iOS document pickers, or only single files?
2. How do persisted permissions survive restart, reinstall, folder rename/move and revocation?
3. How do placeholder/unhydrated files behave on Windows, macOS and iOS File Providers?
4. Are dot-folders such as `.psc/` hidden, filtered or rejected by any picker or provider?
5. Which atomic-replace, modification-time and file-identity guarantees does each platform/provider pair actually give?

Done when: the "Required prototype checks" in [Platform constraints](research/PLATFORM_CONSTRAINTS.md#required-prototype-checks) have been run on Android and iOS with at least one cloud-backed provider, and the results are recorded as a capability table.

### WP3 — Workspace format and file contract

**Goals:** G1, G4, G5 (and G2) · **Deliverable:** `research/DATA_CONTRACTS_AND_INTEROP.md`

PSC syncs Markdown, image and JSON files. The contract therefore describes files plus the minimum metadata PSC needs about them, not a general record database.

Questions:
1. Per-file metadata: stable file identity independent of path, owning app/namespace, revision or content hash, tombstone form. Where this lives (Markdown frontmatter, JSON fields, a sidecar or a PSC journal) so that the files stay clean for external editors.
2. Schema description language and compatibility rules (additive changes, unknown-field preservation, migrations, forward/backward reading).
3. Workspace layout and identity: workspace marker, format version, per-app namespaces, file granularity (avoid hot monolithic manifests).
4. Cross-app references: a stable reference format (for example a URI form `psc://<app>/<type>/<id>`), how a reference resolves, what happens when the target is missing or deleted, and how a reference opens the owning app on each platform (deep links, intents, URL schemes).
5. Read and write permissions between apps: which app may read which namespace. In a plaintext shared folder ownership cannot be enforced by the storage itself. Evaluate convention plus validation, per-app signing of records, per-namespace encryption or other models, and say honestly what each can and cannot guarantee.
6. Human inspectability: which records stay readable (Markdown, JSON) and which may be opaque.

7. External edits: how PSC detects and handles changes made to Markdown and image files by other editors or tools.
8. Mixed versions: how a device running an older app or PSC version reads, preserves and never corrupts files written by a newer one.

Questions 4–5 (cross-app references and permissions) are secondary and may be deferred, but the design must keep the far-future integrations in [Future integrations](FUTURE_INTEGRATIONS.md#what-todays-design-must-keep-possible) possible: the Solstice menubar app reading Solstice data, Calendar ↔ Commonplace mentions, and Clock's append-only sessions.

Done when: a draft contract exists with worked examples for one Commonplace note with an image, one Commonplace workspace-metadata JSON file and one Solstice preference JSON file.

### WP4 — Synchronization protocol semantics and test fixtures

**Goals:** G1, G3 · **Depends on:** WP3 draft · **Deliverable:** update `research/SYNC_SEMANTICS.md` plus a fixture set

Questions: change journal versus state scanning; per-adapter cursors and safe rescans; conditional writes; tombstone retention; conflict policy per content type (Markdown: keep both versions as a conflict copy; images: keep both; JSON: app-defined field rules or conflict copy); restartable lifecycle; device identity.

Done when: the [proof-of-concept test matrix](research/SYNC_SEMANTICS.md#11-proof-of-concept-test-matrix) is expressed as repeatable, language-neutral fixtures (input workspace states, operations, expected outcomes) that any implementation can be tested against.

### WP5 — Provider capability model and second provider

**Goals:** G5 · **Depends on:** WP1, WP2 · **Deliverable:** capability matrix in `research/PROVIDER_COMPARISON.md`

Questions:
1. The minimum common adapter contract and a capability list (conditional write, change feed, resumable upload, deletion feed, file identity, version history).
2. Whether one second API provider (OneDrive or Dropbox) fits the contract without leaking provider concepts.
3. WebDAV capability probing (RFC 6578 sync-collection, ETags, locking) against at least two independent server implementations.

For every provider, record: supported platforms; required account and consent; least-privilege scopes; whether the user can see and edit stored data; change detection model; concurrency and conflict behavior; deletion semantics; limits, quotas, pricing and policy constraints; revocation and account migration behavior; official documentation URLs and date checked.

Done when: every provider candidate has a complete record, and the second-provider spike confirms or revises the contract.

**Progress (2026-11-28):** first-pass sufficiency assessment of every service Konode supports or plans, in [Provider candidates](research/PROVIDER_CANDIDATES.md). Google Drive and GitHub are the agreed minimum; Dropbox and OneDrive are the suggested next providers; a WebDAV capability probe is the next research step.

### WP6 — Security, encryption and consent

**Goals:** G4 · **Deliverable:** update `research/SECURITY_AND_CONSENT.md`

Questions:
1. Shared-folder content as untrusted input: malformed or hostile files, path traversal, Unicode and case collisions, size limits, schema validation before parsing.
2. Record authenticity: can an app or device tell that a record came from its claimed owner?
3. Encryption decision inputs: plaintext versus end-to-end versus per-category; metadata leakage.
4. Key enrollment and recovery across ecosystems (Apple, Google, Windows, Linux) without a PSC server; recovery-key UX; loss scenarios.
5. Consent inventory and UX requirements per app, keeping these separate: (1) cross-device sync, (2) cross-app interoperability, (3) Meridian weather-data contribution, (4) telemetry/analytics, (5) external AI integrations.

Done when: the threat model covers these cases and the encryption options are written up as a decision memo for the owner.

### WP7 — Shared-core technology and host-language bindings

**Goals:** G6 · **Depends on:** WP3 and WP4 drafts (the contract must exist before the technology is chosen) · **Deliverable:** `research/CORE_TECHNOLOGY.md`

The owner has selected Rust as PSC's core language (D1, recorded in `DECISIONS.md`). WP7 no longer reopens the core-language decision. The remaining question is how Rust should expose the portable core to Swift, Kotlin/JVM, and C#/.NET hosts, including generated bindings and a narrow C ABI. Treat these binding approaches as candidates until A2 produces evidence and the owner records Design Freeze.

Criteria: binding quality and cost for the app family's planned host languages, namely Swift (SwiftUI on macOS and iOS), C#/.NET (WinUI 3 on Windows) and Kotlin/JVM (Jetpack Compose on Android), plus any others the family adopts; ABI/API stability; binary size; debugging and crash diagnostics; secure-storage and file-coordination interop; testability against the WP4 fixtures; build and distribution; maintenance and contributor pool; license of the toolchain and runtime.

Family context: Meridian, Solstice's weather engine, has an owner-approved baseline of Kotlin Multiplatform with a JVM-first desktop and a Swift-friendly iOS facade; Rust/UniFFI was deferred there (Meridian-Engine `PLAN.md` §5, ADR-0003). That is evidence about tooling the family already maintains, and a reason to include Kotlin Multiplatform in the comparison. It is not a decision for PSC, whose host languages include C#/WinUI 3 on Windows.

Done when: A2 exercises a minimal Rust library from Swift, Kotlin/JVM, and C#/.NET, compares the planned binding path with its bounded fallback, and records build/runtime evidence and limitations. A2 does not change D1; any binding strategy becomes binding only at Design Freeze.

### WP8 — Host-platform matrix and Linux feasibility

**Goals:** G3, G6 · **Deliverable:** platform matrix in `research/PLATFORM_CONSTRAINTS.md`

Linux synchronization is a conditional target. Before the Linux spike, write measurable go/no-go criteria for owner approval, for example: which WP2/WP4 fixtures must pass on which distributions and providers; an acceptable ongoing maintenance budget; and whether any Linux-only workaround would weaken the portable protocol (which disqualifies it). If Linux sync fails these criteria, drop it from the supported sync matrix; whether a local-only Linux app is still worthwhile is a separate product decision.

### WP9 — Calendar service integrations *(out of PSC scope)*

Connecting Google Calendar, Apple EventKit, Microsoft Graph or CalDAV is the responsibility of the future Calendar app, not PSC. PSC does no calendar-service research now. The only PSC concern is the boundary: PSC synchronizes app-owned records (for example Clock sessions or Notes tasks) that Calendar may later read, and PSC storage authorization stays separate from any calendar-service authorization. The earlier boundary notes remain in [Calendar integrations](research/CALENDAR_INTEGRATIONS.md) for the Calendar app to pick up.

### WP10 — Sync inventories for the first consuming apps

**Goals:** G1, G4 · **Start in phase 1, alongside WP3; Commonplace first** · **Deliverables:** updates to `INTEGRATION_COMMONPLACE.md`, then `INTEGRATION_SOLSTICE.md`

What PSC synchronizes is not yet defined. Every other work package depends on this, so it starts early. For each candidate category in [Commonplace](INTEGRATION_COMMONPLACE.md) and [Solstice](INTEGRATION_SOLSTICE.md), record: owner; file type (Markdown, image or JSON); typical size and change frequency; whether external tools edit it; conflict policy; deletion semantics; privacy classification; whether it is eligible, needs a separate opt-in, or stays local. Each app decides its own eligibility; PSC records the requirements this places on the contract.

- **Solstice:** explicit preferences separated from derived personalization and Meridian learning state. Algorithm and app code versions ship through app releases and are never sync data.
- **Commonplace (first):** Markdown notes, images and attachments, workspace metadata as JSON, tasks and reminders, shopping lists, origin metadata. Location is opt-in only.
- Every category must map to a Markdown, image or JSON file; anything that does not is flagged for an explicit decision.

### WP11 — Licensing, provenance and monetization

**Goals:** G6 · **Deliverable:** `research/LICENSING_AND_DISTRIBUTION.md`

Commonplace, the lead client, may be a paid app; PSC's license must allow embedding in it, and this work package also decides whether PSC needs a formal clean-room process (see `CLEAN_ROOM.md`, currently undecided). Compare license options for PSC's own code (permissive, copyleft, dual, proprietary SDK) and distribution or support models, without adding any PSC-operated service. Estimate one-time and recurring costs. Start a provenance inventory and classify dependencies, SDKs, sample code, datasets, fonts, icons and media as allowed, allowed with conditions, or prohibited/unresolved, using current primary-source terms. Check the licenses of any project whose code or protocol PSC might reuse (see [Existing systems](research/EXISTING_SYSTEMS_AND_TECHNOLOGIES.md)) before borrowing anything.

### WP12 — Independent review

**Goals:** all · **Depends on:** WP1–WP6 at least in draft · **Deliverable:** review brief and recorded review outcome

See §6.

## 4. Sequencing

The path from here to a first release is in [Implementation plan](IMPLEMENTATION_PLAN.md), building the design in [Architecture](ARCHITECTURE.md). Research questions that the architecture now answers (WP3 contract, WP4 semantics, WP7 technology, much of WP6) are closed there; the phases below are kept as history.

| Phase | Work | Why this order |
|---|---|---|
| **1. Unblock** | WP10 inventories, WP1 desk research, WP2 prototype, WP3 draft | WP10 defines what syncs; WP1 can invalidate the shared-workspace model; WP3 defines how it moves; WP2 establishes the universal baseline. |
| **2. Prove** | WP1 multi-app experiment, WP4 fixtures, WP5 second provider, WP6 | Test the contract against real providers and failure cases. |
| **3. Choose how to build** | WP7, WP8, WP11 | Technology, platform matrix and license are chosen for a contract that already exists, not the other way round. |
| **4. Review and decide** | WP12, then owner decisions recorded in [DECISIONS.md](DECISIONS.md) | Findings become decisions only through explicit owner approval. |

WP9 (calendar services) is handled by the future Calendar app and is not scheduled here.

## 5. Rules for all research

- Cite current official documentation with the date checked; label forum posts and blog posts as such.
- Separate facts, test results and assumptions.
- Do not select a CRDT or "last write wins" as a default without showing that the data type needs it.
- Do not request broad provider scopes to avoid an experiment.
- Do not propose any PSC-operated server, relay or account as a shortcut (see [Principles §8](PRINCIPLES.md#8-permanent-decentralization-no-psc-operated-backend)).
- Prototypes are throwaway research code, not approved implementation.

## 6. Independent review brief (Opus)

Ask for an independent architecture and security review of:
- the product boundary and local-first model;
- whether PSC should build a thin coordinator, adopt something like any-sync (only with user-operated nodes), or compose existing storage and merge components;
- the provider registration and authorization model from WP1, including whether Google Drive can serve one shared workspace across separate apps under least privilege;
- whether the folder model should be the universal baseline with direct APIs as optional enhancements;
- the data contract, cross-app references and ownership enforcement from WP3;
- sync protocol and per-data-class conflict semantics, and which categories (if any) need a merge engine;
- consent, encryption, key recovery and token handling;
- platform limitations and the Linux criteria;
- shared-core technology options from WP7;
- licensing, provenance and monetization options that preserve permanent decentralization;
- API quotas, costs and long-term maintenance;
- the smallest experiment that could falsify the proposed layered architecture.

Request cited official documentation, separation of facts from assumptions, identified risks and recommended experiments. Do not ask the reviewer to implement the system, and do not turn its recommendations into decisions without owner review.

## 7. Task routing

Implementation steps from deciding to first release are listed in [Implementation plan](IMPLEMENTATION_PLAN.md) §2–§3, and supersede the tiers below where they overlap. This section covers remaining research tasks.

Tiers follow `AI_COST_POLICY.md` §5: **O** Opus-class, **S** Sonnet or a balanced coding model, **H** Haiku-class, **F** ChatGPT Free. An agent whose tool does not match the tier stops and tells the owner (`AGENTS.md`). Owner decisions are never delegated, whatever the tier.

**Current assignment (2026-11-28):** tier O does research only (reports, analysis, recommendations). It writes no code or prototypes for now; code tasks wait for an S-tier session.

| Task | Tier | Notes |
|---|---|---|
| WP1 Drive desk research | S | First pass done 2026-11-28 |
| WP1 experiment code (E1–E9) | S | Test project and accounts need owner approval first |
| WP1 registration-model recommendation | O | Drafted 2026-11-28; owner decides |
| WP1 Apple, Microsoft, Dropbox desk research | S | Done 2026-11-28 (by tier O, research only) |
| WP2 folder prototype | S | |
| WP3 workspace format and file contract | O | Public contract; "Opus review pending" if drafted by S |
| WP4 sync fixtures | S | From the O-reviewed WP3 draft |
| WP5 capability model and second provider | S | |
| WP6 security, encryption and consent | O | |
| WP7 Rust host-language binding strategy | C (A2 in implementation plan) | Owner confirms at Design Freeze |
| WP8 platform matrix and Linux criteria | S | Go/no-go is the owner's |
| WP10 sync inventories | S | Needs owner and app input |
| WP11 licensing and distribution analysis | O | Owner decides |
| WP12 independent review | O | |
| Link checks, formatting, PR descriptions, doc tidy-ups | H or F | |

## Appendix: initial findings (2026-11-27)

1. **A provider-neutral folder option is possible, but not equivalent across platforms.** Android SAF and iOS document pickers provide user-granted directory access; mobile background execution is opportunistic, not continuous.
2. **Cloud APIs provide better incremental-change metadata than a plain folder**, but each has distinct cursors, revisions, limits and conflict semantics. The provider interface must expose capabilities rather than flatten these differences.
3. **Google Drive is a promising single-app prototype, not yet proven as one shared multi-app workspace.** The least-privilege `drive.file` scope is per-file and per-app.
4. **iCloud Drive is not a universal Android-compatible API.** CloudKit is a separate Apple-specific structured-data service.
5. **OneDrive delta and Dropbox cursors are suitable incremental-sync primitives**; they do not replace PSC conflict, deletion and recovery semantics.
6. **WebDAV is valuable for self-hosted users**, but sync-collection and conditional-write support must be probed per server.
7. **GitHub should remain an advanced version-control option**, not the default sync engine.
8. **Calendar integrations are separate from app-data storage synchronization.**
9. **CRDTs are not a universal solution.** Evaluate Automerge only for genuinely concurrent rich-text or structured editing.
10. **Sync consent, Meridian data contribution and telemetry remain separate purposes.**

The current owner preference is to investigate Google Drive first as the leading managed-provider candidate. This is a research priority only, not a launch-provider decision.
