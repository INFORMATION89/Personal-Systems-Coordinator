# Continue PSC — next is the Commonplace alpha

Updated 2026-12-07. The first release targets Windows and Android; macOS comes later and its CI package keeps building. Optional PSC refactoring stays frozen. No stable release or publication is approved.

## State

The baseline is on main: the R2 preliminary fixes (#89), the Windows file layer with case-only file renames (#90) and the Windows C# package with third-party notices (#91).

## Next

[#86](https://github.com/INFORMATION89/Personal-Systems-Coordinator/issues/86): a minimal Commonplace Windows alpha, Android immediately after. Pin one verified source revision for the SDK, use synthetic notes and existing test resources, never real personal data. [Commonplace PR #7](https://github.com/INFORMATION89/Commonplace/pull/7) defines AL-1–AL-5. Integration steps: [app integration guide](docs/APP_INTEGRATION.md).

## Still open

- Final independent review (R2) on the selected candidate.
- Live and device acceptance (B23, [#87](https://github.com/INFORMATION89/Personal-Systems-Coordinator/issues/87)): a running WinUI app, physical ARM hardware, live GitHub from Windows. See the [acceptance handoff](docs/RELEASE_ACCEPTANCE_HANDOFF.md).
- Package signing: an owner cost decision, for later.
- Changing only the capitals of a folder name does not sync.

Status and evidence: [task board](docs/TASK_BOARD.md). Owner approves publication and the stable API.
