# Build the private-alpha NuGet package for Windows from the pinned Rust workspace.
# Nothing is published. Run from any directory:
#   bindings\windows\build-package.ps1 -OutputDirectory C:\path\to\new\psc-nuget
param(
    [Parameter(Mandatory)] [string] $OutputDirectory,
    [ValidateSet('x64', 'arm64')] [string[]] $Architectures = @('x64', 'arm64'),
    # An already installed uniffi-bindgen-cs of the pinned revision; installed if omitted.
    [string] $Generator
)
$ErrorActionPreference = 'Stop'
# Building a library needs no web development certificate from the .NET first-run setup.
$env:DOTNET_GENERATE_ASPNET_CERTIFICATE = 'false'

# uniffi-bindgen-cs v0.10.0+v0.29.4, matching the workspace's UniFFI version.
$generatorRevision = 'e4f18be96ca812571fd85fc39555646158b06b9c'
$targets = @{ x64 = 'x86_64-pc-windows-msvc'; arm64 = 'aarch64-pc-windows-msvc' }

# A simple function on purpose: declared parameters would capture tool flags such as -o and -c.
function Invoke-Tool {
    $tool = $args[0]
    $rest = @($args | Select-Object -Skip 1)
    & $tool @rest
    if ($LASTEXITCODE -ne 0) { throw "$tool failed with exit code $LASTEXITCODE." }
}

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
if (Test-Path $OutputDirectory) { throw "The output directory already exists: $OutputDirectory" }
$output = (New-Item -ItemType Directory -Path $OutputDirectory).FullName
$scratch = (New-Item -ItemType Directory -Path (
        Join-Path ([IO.Path]::GetTempPath()) "psc-windows-$([Guid]::NewGuid().ToString('N'))")).FullName
$previousFlags = $env:RUSTFLAGS
Push-Location $repo
try {
    if (-not $Generator) {
        Invoke-Tool cargo install uniffi-bindgen-cs --locked `
            --git https://github.com/NordSecurity/uniffi-bindgen-cs --rev $generatorRevision `
            --root "$scratch\generator" --target-dir "$scratch\generator-build"
        $Generator = "$scratch\generator\bin\uniffi-bindgen-cs.exe"
    }

    $project = (New-Item -ItemType Directory -Path "$scratch\PSC").FullName
    Copy-Item bindings\windows\PSC\*.cs, bindings\windows\PSC\PSC.csproj, LICENSE, NOTICE,
        THIRD_PARTY_NOTICES.md $project

    # Link the C runtime statically so apps need no Visual C++ redistributable.
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    foreach ($architecture in $Architectures) {
        $target = $targets[$architecture]
        Invoke-Tool cargo build --locked --release -p psc-ffi --lib --target $target `
            --target-dir "$scratch\build"
        $native = (New-Item -ItemType Directory -Path "$project\runtimes\win-$architecture\native").FullName
        Copy-Item "$scratch\build\$target\release\psc_ffi.dll" $native
    }

    # Notices for the Rust crates and standard library linked into psc_ffi.dll.
    Invoke-Tool cargo fetch --locked
    Invoke-Tool python -B release\windows_notices.py "$project\third-party" `
        @($Architectures | ForEach-Object { $targets[$_] })

    # The compiled C# binding comes from the generator's templates (MPL-2.0, the same
    # licence text as UniFFI).
    $generatorNotice = (New-Item -ItemType Directory -Path "$project\third-party\uniffi-bindgen-cs").FullName
    Copy-Item release\notices\rust\uniffi-0.29.4\LICENSE $generatorNotice
    "https://github.com/NordSecurity/uniffi-bindgen-cs revision $generatorRevision (MPL-2.0)" |
        Set-Content "$generatorNotice\SOURCE.txt" -Encoding utf8

    $library = "$scratch\build\$($targets[$Architectures[0]])\release\psc_ffi.dll"
    Invoke-Tool $Generator --library $library --config bindings\windows\uniffi.toml `
        --no-format --out-dir $project

    $workspaceVersion = [regex]::Match(
        (Get-Content Cargo.toml -Raw), '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"').Groups[1].Value
    if (-not $workspaceVersion) { throw 'The workspace version was not found in Cargo.toml.' }
    $commit = (Invoke-Tool git rev-parse --short=8 HEAD)
    # The commit keeps builds of different sources from sharing a NuGet cache entry.
    $version = "$workspaceVersion-alpha.g$commit"
    if (Invoke-Tool git status --porcelain) { $version += '.dirty' }

    Invoke-Tool dotnet pack "$project\PSC.csproj" -c Release "-p:Version=$version" -o $output

    $package = Get-Item "$output\PersonalSystemsCoordinator.$version.nupkg"
    # The notices cover Rust only, so stop if the package ever gains a NuGet dependency.
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::OpenRead($package.FullName)
    try {
        $entry = $archive.Entries | Where-Object { $_.FullName -like '*.nuspec' }
        $reader = [IO.StreamReader]::new($entry.Open())
        $nuspec = $reader.ReadToEnd()
        $reader.Dispose()
    }
    finally { $archive.Dispose() }
    if ($nuspec -match '<dependency\s') {
        throw 'The package has NuGet dependencies; add their notices before shipping it.'
    }
    $hash = (Get-FileHash $package -Algorithm SHA256).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText("$($package.FullName).sha256", "$hash  $($package.Name)`n")

    # Resolve PSC only from this folder, so a public package of the same name is never used.
    @'
<?xml version="1.0" encoding="utf-8"?>
<configuration>
  <packageSources>
    <clear />
    <add key="psc-alpha" value="." />
    <add key="nuget.org" value="https://api.nuget.org/v3/index.json" />
  </packageSources>
  <packageSourceMapping>
    <packageSource key="psc-alpha">
      <package pattern="PersonalSystemsCoordinator" />
    </packageSource>
    <packageSource key="nuget.org">
      <package pattern="*" />
    </packageSource>
  </packageSourceMapping>
</configuration>
'@ | Set-Content "$output\nuget.config" -Encoding utf8

    foreach ($consumer in 'sample', 'winui-check') {
        New-Item -ItemType Directory -Path "$output\$consumer" | Out-Null
        Copy-Item "bindings\windows\$consumer\*.cs", "bindings\windows\$consumer\*.csproj" "$output\$consumer"
    }
    "<Project><PropertyGroup><PscPackageVersion>$version</PscPackageVersion></PropertyGroup></Project>" |
        Set-Content "$output\Directory.Build.props" -Encoding utf8

    "Built $($package.FullName)"
    "SHA-256 $hash"
}
finally {
    $env:RUSTFLAGS = $previousFlags
    Pop-Location
    Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue
}
