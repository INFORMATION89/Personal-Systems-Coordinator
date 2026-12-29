# Owner checklist

**Prepared with:** Claude Code (Sonnet) on 2026-12-07, updated by Claude Opus 5.6 on 2026-12-29. Human review pending.

Everything only the owner can do before PSC 1.0. The linked documents have the technical steps, and an agent can prepare each check so you only do the part on your device.

## Rules for every check

- Use practice notes and the existing test account, test app and private test repository. Don't create new ones.
- Run the final checks on one chosen version of PSC. Earlier results show that something can work, but they don't count as final evidence.
- Never write account names, emails, codes, repository names or personal folder paths in a report.
- A check that failed or was skipped stays open.
- An agent records each result in the [evidence table](RELEASE_ACCEPTANCE_HANDOFF.md#evidence-record-copy-for-each-check).

## Before you use real notes in Commonplace

The steps belong to Commonplace: sections 9.10 and 9.11 of its [sync contract](https://github.com/INFORMATION89/Commonplace/blob/main/docs/specs/SYNC_CONTRACT.md).

- [ ] Repeat the delete, restore and disconnect steps on the Mac and the Pixel with practice notes, then use both for a day. Android needs a PSC version that includes [#94](https://github.com/INFORMATION89/Personal-Systems-Coordinator/pull/94) first. On 2026-12-29 it did not have it.
- [ ] Try the cases marked "By hand".

## Before PSC 1.0

Do these in order, after an agent has built the packages from the chosen version.

- [ ] **Secure sign-in on the Mac (B19).** Sign in to GitHub, close and reopen the app, then sign out. You should stay signed in after reopening, and lose access after signing out ([Mac guide](../bindings/macos/README.md)). Commonplace has synced with the real GitHub from your Mac, but that was not on the final version.
- [ ] **Secure sign-in on an Android phone.** The same steps on a real phone ([Android guide](../bindings/android/README.md)). The automatic tests used emulators.
- [ ] **Two devices, no lost edits (B23).** Edit the same note on both devices while offline, then reconnect one at a time. Both versions must survive, and a last sync must change nothing. The [two-device steps](B23_ACCEPTANCE.md) are written for a Mac and an Android phone.
- [ ] **Real GitHub checks (B14).** Five checks in [B14 live validation](B14_LIVE_VALIDATION.md): first setup from two devices at once, a deletion, a conflict, a first sync of 150 or more notes, and removing the app's access. Do the last one at the end, because it signs you out.
- [ ] **Phone measurements (B24).** Sync time, recovery after an interruption, and battery use on a real phone. An agent writes the steps. See [what is already tested](B24_RECOVERY_TESTS.md).
- [ ] **Final independent review (R2).** Ask for an Opus session once the checks above are done. A Sonnet session fixes what it finds, and you decide on any risk that stays.

Windows comes after the Mac and Android. It needs the same sign-in and two-device checks, and its package has never signed in to the real GitHub.

## Your approvals for the release (B26)

- [ ] Making the GitHub App public, and the text people see when they connect it.
- [ ] GitHub's terms, checked for a paid Commonplace.
- [ ] Publishing the packages, their public description and the [compatibility policy](APP_INTEGRATION.md).
- [ ] Whether to pay for package signing.
- [ ] The known gap in the license notices: the Android package doesn't state which revision of libffi is inside its JNA library.
- [ ] The release itself.

## Already decided

These need nothing more from you:

- The Mac comes first, then Android, then Windows (2026-12-29, [decision register](DECISIONS.md)).
- Google's verification moves to version 1.1, together with Google Drive (2026-12-07). It is not waived.

The simplification work is merged.

## Sources

The documents linked above, and Commonplace's `docs/STATUS.md` and sync contract, read on 2026-12-29. Nothing was retested for this update.
