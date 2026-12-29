# Decision Register

**Last updated:** 2026-12-29

This register separates the direction already agreed in product discussions from technical questions that remain open. A research finding is not automatically a decision.

## Confirmed direction

| Topic | Current position | Status |
|---|---|---|
| Project | Independent shared foundation for the application family | Agreed direction |
| Lead client | Commonplace is the app that needs PSC most; first research and development are oriented towards it. Solstice follows as a simpler second client. | Agreed (2026-11-28) |
| Sync scope | One person's own devices only (for example phone → user's cloud provider → PC). Multi-person sharing and collaboration are not PSC features. | Agreed (2026-11-28) |
| Synced content | Simple files only: Markdown, images and JSON. Any other content type needs an explicit decision. | Agreed (2026-11-28) |
| Role of PSC | The shared foundation that all of the owner's apps plug into for sync. Its code runs on the user's devices; it is never a hosted service. | Agreed (2026-11-28) |
| Workspace layout | A root folder holding PSC's own folder plus one folder per app; each app owns its folder; PSC gives apps shared information (apps, devices, status). Details in ARCHITECTURE.md §3–§4. | Owner direction (2026-11-28) |
| Core language (D1) | Rust | Agreed (2026-11-28); binding/generator strategy remains under test in A2 and is not yet binding before Design Freeze |
| First desktop OS (D2) | macOS, for PSC and for Commonplace. Android is next, then Windows. The Windows package keeps building in CI. | Owner decided 2026-12-29 (replaces the 2026-12-07 Windows-first choice) |
| First phone (D3) | Android; iOS after the first release | Agreed (2026-11-28) |
| Encryption (D4) | None in v1: plain files, stated clearly in onboarding | Agreed (2026-11-28) |
| First online route (D5) | GitHub first; Google Drive follows if experiment E1 passes | Agreed (2026-11-28) |
| License (D6) | Apache-2.0 for PSC. Clean-room policy option B: code may be copied from permissively licensed projects (MIT, Apache-2.0, BSD and similar) with notices kept in THIRD_PARTY_NOTICES.md; never from copyleft, MPL or unclear sources. No formal two-step clean-room process | Agreed (2026-11-28) |
| Repository (D7) | Public, open source, so users can see how their data is processed | Agreed (2026-11-28); the owner changes the visibility on GitHub |
| File conflicts in v1 | PSC syncs both versions. The consuming app lets the user keep the workspace version, use the conflict copy, keep both, or decide later. Automatic merging is deferred. See ARCHITECTURE.md §5.3. | Agreed (2026-11-30) |
| Device labels in conflict filenames | Apply uppercase percent escapes to filename-reserved characters in the device-label segment. Safe characters stay readable and device status displays the original label. See ARCHITECTURE.md §5.3. | Owner approved (2026-12-01) |
| GitHub file size | 30,000,000 bytes (30 MB) per file on the GitHub route. | Owner approved (2026-11-30) |
| Sync write and deletion recovery | Preserve both versions if replacement cannot be guarded. Commit GitHub removals with their records. On folders, journal and stage verified removals before publishing tombstones. Leave unverifiable removals pending. | Owner approved during R1 |
| Design Freeze | The owner accepted the Phase A design, experiment evidence, specifications and offline scenarios after the R1 safeguards merged in PR #19. Phase B begins with B0. | Owner approved (2026-11-30) |
| AI usage | Claude Code with Sonnet does the coding, documentation and tier C steps, and the work that needs the owner's devices, credentials, test accounts or live providers. A separate Sonnet session reviews risky pull requests. Opus is reserved for security/design review or owner request. No AI-generated art (icons, mockups and suggestions allowed); structural choices are presented with pros and cons. | Owner decided 2026-12-29 (replaces the 2026-11-29 ChatGPT month) |
| Provider registrations | One family-level registration per provider (Google Cloud project, Apple team, Entra app, Dropbox app, GitHub App), owned by the owner and registered as **Personal Systems Coordinator**. Google's shared workspace still depends on experiments E1/E2. | Agreed (2026-11-28) |
| First release scope | GitHub and local-folder routes, on macOS and Android. Windows follows after 1.0. WebDAV and Google Drive follow in version 1.1. At launch, self-hosting is the folder route (desktop); WebDAV restores self-hosting from phones in 1.1. | Agreed (2026-11-28); platforms changed by the owner 2026-12-07, order changed 2026-12-29 |
| Product delivery | Private alpha SDK, minimal real Commonplace integration before PSC 1.0, private beta, then stable release. Publication still needs explicit owner approval. | Owner approved 2026-12-07 |
| Consumer platform order | Commonplace on the Mac first, then Android, then Windows, as in Commonplace D-133. Keep the Windows package that is already built. Public Windows support is not claimed or authorized by the alpha alone. | Owner decided 2026-12-29 (replaces the 2026-12-07 order) |
| Refactoring and acceptance | Observable product behavior, safety, compatibility and maintainability determine acceptance; no mandatory line-count target or cosmetic function splitting. Preserve safety tests and original denied lints. | Owner approved 2026-12-07 |
| Integration and tracking | Integrate reviewed changes frequently; one active PSC implementation PR plus at most one truly independent task. Issues are the actionable backlog; PRs record changes/evidence, task board is historical milestone index, handoff is short. | Owner approved 2026-12-07 |
| Google verification timing | Google consent screen verification moves from the 1.0 release gate (B26) to the Drive 1.1 release gate; submit early in 1.1 planning. All GitHub 1.0 consent, provider-terms and approval requirements stay. Not waived. | Owner approved 2026-12-07 |
| Simplification closure | S0–S6 integrated (#88); S7 closed without changing the mandatory gate: the Clippy ratchet (no new warnings) and safety lint denials stay; existing warnings are recorded quality debt. Any change to mandatory quality gates needs owner approval. | Owner approved 2026-12-07 |
| Deletion approval token (R2-P-2) | Deletion confirmation must approve exactly the batch shown to the user; the SDK confirmation call may change its signature to carry a batch identifier (fixed in B25). | Owner approved 2026-12-07 |
| Windows file library licence | `winx` 0.36.5, a Windows-only dependency of `cap-std`, may be used under Apache-2.0 WITH LLVM-exception. The exception covers that crate only; the allowed licence list is unchanged. | Owner approved 2026-12-07 |
| Later providers | WebDAV and Google Drive are planned for v1.1. Drive remains subject to its safety checks. Dropbox, OneDrive, iCloud and other providers are deferred. | Agreed (2026-11-28) |
| Minimum providers | Google Drive and GitHub are the accepted minimum, alongside the always-available user-selected folder. Further providers are ordered in research/PROVIDER_CANDIDATES.md for owner review. | Agreed minimum (2026-11-28) |
| Self-hosting | Self-hosted storage (user-selected folder, WebDAV, later self-hosted Git) always remains available; no managed provider is ever the only option. | Agreed (2026-11-28) |
| GitHub | Considered as an optional provider for Commonplace, following Konode's single-private-repository model; a PSC GitHub App is the preferred route to evaluate. | Research direction (2026-11-28) |
| Model attribution | AI-assisted commits, PRs and reports name the tool and model tier (AI_POLICY.md §5). | Agreed (2026-11-28) |
| Working rules | Agent instructions, rules, interim clean-room rules, AI and AI-cost policies, agent guides, PR template and PR hygiene check adopted from Meridian-Engine and adapted to PSC. | Adopted at owner request (2026-11-28) |
| Far-future integrations | Clock Pomodoro sync, a Solstice menubar app reading Solstice personalization data, and Calendar ↔ Commonplace mentions are recorded as context in FUTURE_INTEGRATIONS.md. Today's design must not rule them out, but none is scheduled. | Context only (2026-11-28) |
| Quality bar | The apps are expected to be distributed to other people (for example friends), so PSC must meet a public-release standard for data safety and must cope with apps and devices being updated at different times. | Agreed (2026-11-28) |
| Primary purpose | Optional cross-device synchronization of one person's app data; cross-app interoperability is secondary | Agreed direction |
| Storage model | User chooses an existing provider or a folder they control | Agreed direction |
| First-party cloud | PSC will never operate a centralized backend, first-party cloud storage, hosted coordinator, content relay, managed storage or mandatory account | Permanent product constraint |
| Consuming-app UI | Each application chooses its own UI framework and architecture; PSC does not prescribe or provide a UI | Outside PSC scope |
| Host-platform integration | OS-specific APIs/adapters are used where necessary; background execution limits must be respected | Research requirement |
| Linux synchronization | Linux is a conditional sync target. If reliable, maintainable sync proves disproportionately difficult or costly, drop Linux from the supported sync matrix rather than compromising other platforms. A local-only Linux app remains a separate product decision. | Agreed scope constraint |
| Calendar service integrations | Connecting Google Calendar, EventKit, Microsoft Graph or CalDAV belongs to the future Calendar app, not PSC. PSC focuses on synchronization of app-owned data. | Agreed scope (2026-11-28) |
| Application ownership | Each app retains its domain model and local functionality | Agreed constraint |
| User consent | Sync is explicit and separate from telemetry or weather-data contribution | Agreed constraint |
| Current phase | Phase B: Build, beginning with the Rust project setup and automated checks | Owner approved (2026-11-30) |
| Code simplification target | Reduce Rust code and branching about 2x (not 4x) without removing safety tests or shipped features ([review](SIMPLIFICATION_REVIEW_2026-12-06.md)) | Owner approved (2026-12-06) |
| Placeholder adapter crates | Delete the empty `psc-gdrive` and `psc-webdav` crates now; recreate them when B15/B16 start in version 1.1 | Owner approved (2026-12-06) |
| Storage interface simplification | Replace the six delete/move adapter operations with one `apply(Change)` operation (task S5); crash-safe folder staging keeps its replay tests; Opus review before merge | Owner approved (2026-12-06) |

## Current research preference (not an approved technical decision)

- Google Drive is currently the leading managed-provider candidate to investigate first. This reflects the project owner's present preference and comparative research, not a commitment to ship it as the first or only provider. A multi-app, least-privilege shared-folder proof of concept and independent Opus review are required before deciding.

## Not decided

- Final public product/feature name. Provider registrations and consent screens use "Personal Systems Coordinator"; whether that is also the consumer-facing brand is open.
- Provider order beyond the agreed minimum (Google Drive, GitHub, user-selected folder).
- Whether Google Drive, iCloud Drive, OneDrive, Dropbox, WebDAV, GitHub or local folders can share one abstraction without unacceptable limitations.
- For Google Drive: whether one family project can share a workspace across apps and platforms (experiments E1/E2).
- Shared folder layout, file formats and manifest format.
- Sync transport and change journal. Content-aware merge strategies beyond the v1 whole-file conflict decision are open.
- Whether a later version adds optional end-to-end encryption (none in v1).
- Data categories eligible for synchronization in each application (within the Markdown/image/JSON limit).
- Background-sync expectations on each platform.
- Minimum platform versions (language and libraries: see ARCHITECTURE.md).
- Final host-platform matrix, including whether any Linux-only local application remains worthwhile if Linux synchronization is dropped.
- Rust host-language binding/generator strategy and SDK packaging for consuming applications; Rust is the agreed core language (D1), while A2 and Design Freeze settle whether the proposed binding approach is workable.
- Whether and how PSC should be monetized or commercially distributed, including cost, legal and operational implications while preserving permanent decentralization.
- Distribution and packaging details beyond ARCHITECTURE.md §8.4 (license decided: Apache-2.0).
- The permitted-resource policy and inventory process for dependencies, SDKs, APIs, datasets, models, fonts, icons, media, sample code and other third-party materials.

## Constraints on future decisions

- Verify current official provider documentation before selecting a provider.
- Record the date and sources for provider capability claims.
- Do not treat a successful upload as proof that all devices have synchronized.
- Do not silently sync sensitive or location-derived data.
- Do not turn an Opus review into an accepted decision without reviewing it with the project owner.
- Update this register when a decision is explicitly approved.

- **2026-12-07 — Simplification continuation:** owner approved completing the existing S0–S7 simplification track before final release acceptance. The ~2x reduction is aspirational; preserve functionality, safety tests and guards. S5 retains the previously required independent Opus review before merge. No new public API or persisted-format breaking change, provider scope, or release is approved by this decision. See [simplification review](SIMPLIFICATION_REVIEW_2026-12-06.md).
- **2026-12-07 — Developer commands live in `psc-cli` (S6):** the owner approved moving the demo, connection and state-inspection code out of `psc-ffi`, so `psc-cli` now depends on the internal crates those commands use. Command behavior and the exported SDK are unchanged. See ARCHITECTURE.md §6. Owner reconfirmed 2026-12-07 in the coordination session.
- **2026-12-13 — Disconnect keeps the shared base (AL-5 sync safety):** a disconnect no longer erases the local index and common base. They stay tagged with their route (migration 004) and are discarded only when a different route is bound. Cause of the Commonplace "returning note": a deletion not yet sent was indistinguishable from a new remote file after the base was erased. Also: an HTTP transport failure (`HttpError::Failed`) reports as a network/provider error rather than a storage error, and an idle sync no longer commits a device-status record. Cancellation is already checked before every upload and before the status write (tested). No dependency or public API change. Awaits Opus independent review and owner merge.
- **2026-12-14 — Site backfill and mismatch refusal (AL-5 review follow-up):** a device connected before places were recorded learns its place on its next bind (`site` is filled only while it is empty), so a later disconnect keeps its base for that place instead of discarding it. While connected, binding the same route at a *different* place is refused with the existing `RouteMismatch` error; nothing changes and the place text is left out of the message. Binding with no place stays allowed. Downgrade: state migration 004 raises the schema version, so an older client refuses to open the state (it fails safe; no data is changed). No dependency or public API change.
- **2026-12-29: Mac first.** Asked which app PSC's plan should put first, with matching Commonplace's order (Mac, Android, Windows) as the recommendation.
  Owner: "Mac first"
  The signed Mac checks are needed again for the first release. Finished Windows work stays. No gate is dropped and no release is approved.
- **2026-12-29: Sonnet takes ChatGPT's tasks.** Asked whether Claude Sonnet should take over the tasks marked C when the month with ChatGPT ended.
  Owner: "Yes, use Sonnet"
- **2026-12-29: 1.0 doesn't wait for Windows.** Asked whether PSC 1.0 waits for Windows or can ship for the Mac and Android first.
  Owner: "ship 1.0 for Mac and Android first"
  This sets what 1.0 covers. The checks, the final review and the owner's release approval still come before publishing.
