# B23 two-device acceptance

The automated folder test uses two independent device databases and content
directories with one shared workspace. Both devices start with the same
Markdown note, PNG image and JSON layout. The desktop and phone then edit the
same note independently while the phone also adds a note and moves the layout.
Sync must preserve both edits, carry over the new note and layout, leave the
image byte-identical, and return zero file changes once both devices converge.

Run the test from the checkout root.

```sh
cargo test --locked -p psc-ffi --test public_api two_offline_editors_converge_with_notes_images_and_layout
```

## Mac and Android phone check

Use the Mac and Android samples from the same review revision, a signed Mac
host with Keychain access, a debuggable Android sample on an arm64 phone, and
the dedicated GitHub test app and private repository. Use the same initialized
workspace and branch on both devices. Keep this repository separate from
personal notes. See the [GitHub test setup](B14_LIVE_VALIDATION.md).

1. Seed the test branch with `Sample/sample.md`, `Sample/boards/layout.json`
   and `Sample/assets/swatch.png`. Use a generated note and a simple layout
   such as `{"sample":{"x":40,"y":80}}`. Use the
   [synthetic PNG](../crates/psc-ffi/tests/fixtures/commonplace-swatch.png).
2. In both apps, select **Connect GitHub** and run sync. Confirm the original
   note, JSON and PNG are present locally. On the Mac the sample stores them
   under `~/Library/Application Support/PSC Binding Sample/github/Content`.
   On the phone, inspect the debug sample's private directory with the command
   below. Use the phone's serial if more than one device is attached.
3. Disconnect both devices from the network. Use **Write sample note** on each
   device to edit the same note. The Mac and Android buttons write different
   text. Bring the Mac back online and sync. Bring the phone back online and
   sync. Sync the Mac again.
4. In the private repository and in both devices' local copies, confirm that
   the Mac edit remains at `sample.md` and the Android edit is in one conflict
   copy. Compare the layout and PNG with the seed files. Sync both devices
   again and confirm that no content files are uploaded, downloaded or
   deleted. Record the app revision, device OS versions and result in the
   review without including account details.

```sh
adb -s PHONE_SERIAL shell run-as org.psc.sample find \
  no_backup/psc-sample/default/github/content -type f
```

The automated check exercises the public Rust binding and the folder adapter.
The phone check verifies the native hosts, live authorization and convergence
through GitHub. Record those results separately.
