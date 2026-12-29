# Continue PSC: where work stands

Updated 2026-12-29 from this repository, its pull requests and Commonplace's `docs/STATUS.md`. Nothing was retested for this update.

Optional PSC refactoring stays frozen. No stable release or publication is approved.

## State

- **On `main`:** the Windows file layer and package (#90, #91), the second-deletion fix (#93), sync safety across a disconnect (#94), the additions for automatic sync (#97) and the extra synced folder (#98).
- **Commonplace on the Mac** pins `f671658`, which has all of that. Manual and automatic sync are built. Commonplace records real GitHub syncs from the Mac on December 28, with practice notes only.
- **Commonplace on Windows and Android** still pins `1107ca2` (#93). They do not have the reconnect fix from #94 yet.

## Next

1. Move the Windows and Android pin past #94. This is Commonplace work. State migration 004 only runs forward: an older PSC refuses the newer database.
2. The owner's remaining steps before real notes, in Commonplace's sync contract, sections 9.10 and 9.11.
3. Device and live provider checks, then the final independent review ([#87](https://github.com/INFORMATION89/Personal-Systems-Coordinator/issues/87), [acceptance handoff](docs/RELEASE_ACCEPTANCE_HANDOFF.md)).

## Still open

- Final independent review (R2) on the selected candidate.
- A deleted note came back on the phone twice in Commonplace's sync test. One case is still unexplained there.
- Live GitHub from a running Windows app, and ARM hardware.
- Package signing, which is an owner cost decision for later.
- Changing only the capitals of a folder name does not sync.
- An old deletion record outlives a restore ([task board, follow-ups](docs/TASK_BOARD.md#follow-ups)).
- `docs/DECISIONS.md` still says macOS comes after Windows and Android. Commonplace has since put the Mac first (its D-133). The owner has not recorded that change here.

Evidence is in the [task board](docs/TASK_BOARD.md). The owner approves publication and the stable API.
