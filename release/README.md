# PSC release preparation

This procedure prepares a candidate for owner review. Use one committed
revision and keep its package outputs, inventories, license notices and
test evidence together.

## Build and record the candidate

1. Record the revision and intended package version. Build the Swift package
   and Android AAR with the pinned tools in the
   [macOS guide](../bindings/macos/README.md) and
   [Android guide](../bindings/android/README.md). Keep checkout and build outputs
   associated with that revision.
2. Record CI results for the Rust workspace, macOS package, and Android
   emulator. Link the physical Mac and Android phone acceptance and the live
   private GitHub test when they complete. Record the security review and
   remaining release gates from the [implementation plan](../docs/IMPLEMENTATION_PLAN.md).
3. Generate the inventories below. Check them against the exact distributed
   files and retain the license and notice files from bundled dependencies.
4. Stage the versioned archives and their SHA-256 checksums. Include PSC's
   [LICENSE](../LICENSE), [NOTICE](../NOTICE), and
   [third-party source notices](../THIRD_PARTY_NOTICES.md), along with the
   dependency license bundle, SBOMs, and finalized release notes.

## Download a CI review bundle

After the package tests pass, GitHub Actions attaches `psc-macos-review` and
`psc-android-review` to the corresponding workflow runs. Each artifact contains
a versioned tar archive and a `SHA256SUMS` file. Verify the archive after
extracting the artifact from GitHub.

```sh
shasum -a 256 -c SHA256SUMS
```

The archive contains the tested SDK, draft release notes, source revision,
platform inventories and the available Rust license and notice files. The
Android archive includes the debug sample APK used for acceptance. Use the
source revision file to match both platform archives to the same checkout.
Collect the remaining third-party notices and review the release evidence
before publication.

To assemble a review archive locally, use Python 3.11 or newer and run the
staging command from the checkout used for the build. Point it to the built
package or Android Gradle project and its generated inventories.

```sh
python3 release/stage-review.py macos /path/to/psc-swift /path/to/native-sboms /path/to/new/review
python3 release/stage-review.py android bindings/android /path/to/native-sboms /path/to/new/review
```

## Generate the inventories

Install the official Cargo SBOM tool in the release environment, then populate
the pinned workspace dependency cache. Run these commands from the repo root.

```sh
cargo install --locked --version 0.5.10 cargo-cyclonedx
cargo fetch --locked
release/rust-sbom.sh HEAD /path/to/new/psc-native-sboms
```

The script archives the selected commit into a temporary directory. It checks
that the committed Cargo lockfile stays unchanged and writes one CycloneDX 1.6
JSON inventory per macOS and Android architecture. It uses Python 3 to replace
temporary checkout paths with stable source revision references throughout
each inventory. Pass `macos` or `android` as the third argument to generate only
that platform’s inventories. Cargo reports the resolved dependency graph, including package
relationships needed for source builds.

Use the same Gradle toolchain and native output as the Android build, and replace
`0.1.0` with the candidate version.

```sh
gradle -p bindings/android --init-script "$PWD/release/android-sbom.init.gradle" \
  -PpscNativeDir=/path/to/psc-native -PpscReleaseVersion=0.1.0 \
  :library:cyclonedxDirectBom :sample:cyclonedxDirectBom
```

The SDK runtime report is under
`bindings/android/library/build/reports/cyclonedx-direct/bom.json`.
The sample report is under the equivalent `sample` directory. Keep each
dependency report paired with its artifact and include the two Android native
inventories for artifacts that include PSC's native libraries. WorkManager
belongs to the sample runtime. Keep the sample's inventory when distributing
its APK.

## Check the dependency notices

The `licenses/rust/index.json` file maps the reviewed Cargo components to
their declared licenses, target inventories, available upstream revisions and
the notice files included in the archive. Each copied file has a SHA-256
checksum. Review `packages_without_notice_files` for dependencies whose crate
archive lacks a recognized top-level notice or a manifest-declared license
file. Obtain their exact upstream notices before publication. The index
records all components in the native inventory, which may include dependencies
used when building from source. With the current lockfile, six UniFFI crates
and `rusqlite_migration` ship no notice file in their crate archives. Their
license texts are kept in `release/notices/rust`, each copied verbatim from the
upstream repository at the revision recorded in the crate's
`.cargo_vcs_info.json`. `supplements.json` records the source URL, revision,
declared license and SHA-256. The staging script uses a supplement only when
the crate ships no notice file, and refuses it if the revision, license or
checksum differs. Update the supplements whenever the lockfile changes those
crates. Entries marked `supplemented_from` in the index came from there.

The resolver reports describe Cargo and Maven components. Inspect the
archive and upstream notice files for native code embedded inside a resolved
component. Record that extra inventory and license evidence before publication.

- **JNA 5.18.1.** The Android runtime resolves JNA with an Apache-2.0 or
  LGPL-2.1-or-later option. Use the Apache-2.0 option for the candidate.
  The resolved AAR includes `libjnidispatch.so` for both PSC targets. Retain
  its embedded libffi notice and preserve the original JNA license metadata
  in the generated report.
  [JNA 5.18.1 license](https://github.com/java-native-access/jna/blob/5.18.1/LICENSE) ·
  [Vendored libffi license](https://github.com/java-native-access/jna/blob/5.18.1/native/libffi/LICENSE)
- **Android JVM inventory.** `notices/android/inventory.json` lists the 45
  components in the Gradle CycloneDX report of the Android CI job, with POM URL,
  POM SHA-256 and declared license (checked 2026-12-05). The report declares a
  license for every component; the one POM that declares none is
  `listenablefuture` 1.0, whose license text still needs inspection of the real
  artifact. The staging step writes `android-notice-diff.json` into each review
  bundle, listing components absent from or changed against this file; update
  the file when it is not empty. Unresolved: the contents of `libjnidispatch.so`
  need inspection of the real artifact. No license text was copied for these.
  Test the comparison with `python3 -I release/test_android_notices.py`.
  The Android staging step now writes `android-notice-diff.json` into the review
  bundle, listing components absent from or changed against the inventory and any
  with no declared license. Review it with the bundle. Test the comparison with
  `python3 -I release/test_android_notices.py`.
- **SQLite.** The current lockfile resolves `libsqlite3-sys` 0.40.0. Its
  bundled header identifies SQLite 3.54.1, source ID ending in
  `555e07ef33f69a0957d24d8e555b702464a131d6f1607f4c3c1e4551e8e6ca76`.
  Retain the crate license and the SQLite source attribution with the native
  notice bundle and recheck these identifiers against the release lockfile.
- Keep copied-source attribution in
  [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md). Keep resolved dependency
  licenses and embedded-component evidence with the candidate archives.

For the first release, owner sign-off covers the public GitHub App and consent
work, the provider terms decision, reviewed package metadata and publication.
Use the [draft release notes](RELEASE_NOTES.md) to record the approved version
and supported routes once the remaining checks are recorded.

[Cargo CycloneDX](https://github.com/CycloneDX/cyclonedx-rust-cargo) ·
[Gradle CycloneDX](https://github.com/CycloneDX/cyclonedx-gradle-plugin) ·
[CycloneDX JSON reference](https://cyclonedx.org/docs/1.6/json/)
