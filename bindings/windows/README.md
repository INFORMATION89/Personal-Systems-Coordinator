# PSC for Windows (private alpha)

This directory builds a NuGet package with the C# API, Windows host services and
the native library for x64 and arm64. The package is a private alpha artifact.
Do not publish it.

## Build and check

You need Windows, the workspace's pinned Rust toolchain with the MSVC build
tools, the .NET 8 SDK, Python 3.11 or newer, and Git. For arm64, also install the Visual Studio ARM64
C++ build tools.

```powershell
rustup target add aarch64-pc-windows-msvc
```

```powershell
bindings\windows\build-package.ps1 -OutputDirectory C:\path\to\new\psc-nuget
```

```powershell
dotnet run --project C:\path\to\new\psc-nuget\sample -- --check-credential-store
```

Add `-Architectures x64` to build only x64. The script installs the pinned C#
generator, [uniffi-bindgen-cs](https://github.com/NordSecurity/uniffi-bindgen-cs)
v0.10.0+v0.29.4, into a temporary folder; it matches the workspace's UniFFI
0.29.4. Upgrade both together. Pass `-Generator` to reuse an installed copy of
that revision.

The output holds the `.nupkg`, its `.sha256` checksum, a `nuget.config` that
resolves PSC only from that folder, and copies of the sample and the WinUI 3
compile check. The version is the workspace version plus `-alpha.g<commit>`, with
`.dirty` for uncommitted changes. The script is repeatable from a commit, but two
builds are not byte-identical, so a checksum identifies one built file.

```powershell
Get-FileHash C:\path\to\new\psc-nuget\*.nupkg -Algorithm SHA256
```

## Third-party notices

The `.nupkg` carries `third-party/`: the licence files of every outside Rust
crate that `psc-ffi` depends on for the built architectures, an `index.json`
naming each crate, version and licence, the Rust standard library's notices, and
the licence of the C# binding generator.
The build fails if a crate has no notice file, or if the package gains a NuGet
dependency (it has none today). The build needs Python 3.11 or newer.

## Use the package

Copy the `.nupkg` into a folder your app's NuGet configuration lists as a source,
and map the `PersonalSystemsCoordinator` ID to that folder, as the generated
`nuget.config` does. Then reference the exact version and `using PSC;`.

The library targets `net8.0-windows`, which WinUI 3 apps targeting
`net8.0-windows10.0.x` can consume. Build the app for `win-x64` or `win-arm64`
so the matching `psc_ffi.dll` is copied. The C runtime is linked into the library.

## Credentials

`CredentialManagerServices` keeps one generic credential per connection in
Windows Credential Manager, persisted on this machine only. Give it a service
name unique to your app. Windows protects the entry for the signed-in user, and
other programs running as that user can read it. An entry larger than the
Credential Manager limit (2,560 bytes) is refused.

The generated `GitHubCredential` record prints its tokens from `ToString()`.
Never log or display that object.

## File coordination

`ManagedFileCoordinator` accepts only the existing directories you register,
and refuses overlapping leases. It works within one process. Your app must:

- register only app-private directories that nothing else writes;
- make every write of its own, including background work, through
  `WithAccess`;
- run as a single instance, or supply a coordinator that spans instances;
- keep editors, cloud-drive clients and backup restore tools out of those
  directories, or supply a coordinator that can hold them back.

PSC separately refuses links and reparse points and replaces files atomically.
See [Windows file behaviour](../../docs/APP_INTEGRATION.md#windows-file-behaviour-alpha).

PSC passes resolved paths to a coordinator, which Windows may write with a
`\\?\` prefix. A custom coordinator must compare them without that prefix and
without regard to letter case.

## Not verified

A running WinUI 3 app, arm64 hardware, packaged (MSIX) apps, live GitHub sign-in
from Windows and cloud-drive folders are untested. The package is unsigned and
carries no software bill of materials.
