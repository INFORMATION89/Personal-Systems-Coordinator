# PSC for Android

B20 builds a PSC Android AAR and a small sample. The AAR contains the generated
Kotlin API and the native library for `arm64-v8a` and `x86_64`. It targets
Android API 26 and later. The sample uses a dedicated workspace under the app's
private, non-backed-up storage.

## Build and verify

Use JDK 17 or higher, Gradle 9.4.1, Android SDK 37.0, build tools 36.0.0,
NDK 28.2.13676358 and the Rust toolchain pinned by this repository.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
cargo install --locked --version 4.1.2 cargo-ndk
bindings/android/build-native.sh /path/to/new/psc-native
gradle -p bindings/android -PpscNativeDir=/path/to/new/psc-native \
  :library:assembleRelease :sample:assembleDebug :sample:connectedDebugAndroidTest
```

The release AAR is `library/build/outputs/aar/library-release.aar` relative
to this Gradle project. Builds from this source resolve the Android JNA AAR,
Kotlin coroutines, and AndroidX Browser through Gradle. If consuming the file
directly, declare the same dependencies from `library/build.gradle.kts` in the
host. Generated Kotlin and native libraries are build output.

CI tests an x86_64 API 36 emulator with real Android Keystore and WorkManager
and attaches the AAR as the `psc-android-aar` artifact after the tests pass.
It initializes an app-private folder, verifies cancellation, and syncs a note
through the public Kotlin API. An arm64 phone check remains a separate
acceptance step.

## Host boundaries

- The host encrypts its device-specific credentials with an Android Keystore
  AES-GCM key and stores only ciphertext in the non-backed-up app directory.
  Expiry and refresh data remain attached to the connection. Use a distinct
  credential namespace for each consuming app connection scope.
- The app displays the GitHub device code and opens the verified device page
  in a Custom Tab. Use the dedicated GitHub test app and repository for live
  checks. The emulator test requires no GitHub account or network authorization.
- The file coordinator is for private directories with cooperating writers in
  one app process. The sample's WorkManager worker stays in that process.
  Registering a directory means every app writer uses the same lease. It
  cannot coordinate arbitrary Storage Access Framework locations, other apps
  or multiprocess workers.
- For folder mode, select **Connect sample folder**, write a note, then sync now
  or queue a WorkManager run. The sample's GitHub route can connect to an
  initialized private repository after device approval. Both platform samples
  register the same app ID and content folder. Select the same repository and
  branch in each to sync the sample files across macOS and Android.
