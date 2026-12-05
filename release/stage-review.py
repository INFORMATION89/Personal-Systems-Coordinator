#!/usr/bin/env python3
"""Stage a tested PSC SDK and its inventories for release review."""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tarfile
from tempfile import TemporaryDirectory
import tomllib

from android_notices import android_notice_diff
from rust_notices import collect_rust_notices


REPO = Path(__file__).resolve().parent.parent
TARGETS = {
    "macos": ("aarch64-apple-darwin", "x86_64-apple-darwin"),
    "android": ("aarch64-linux-android", "x86_64-linux-android"),
}


def check_inventory(path, name, version, *, revision=None, target=None):
    inventory = json.loads(path.read_text(encoding="utf-8"))
    component = inventory["metadata"]["component"]
    if (inventory["bomFormat"], inventory["specVersion"]) != ("CycloneDX", "1.6"):
        raise ValueError(f"{path.name} is not a CycloneDX 1.6 inventory")
    if (component["name"], component["version"]) != (name, version):
        raise ValueError(f"{path.name} describes an unexpected component or version")
    if target:
        properties = inventory["metadata"]["properties"]
        if {"name": "cdx:rustc:sbom:target:triple", "value": target} not in properties:
            raise ValueError(f"{path.name} describes an unexpected Rust target")
        if not component["bom-ref"].startswith(f"psc-source:{revision}/"):
            raise ValueError(f"{path.name} describes an unexpected source revision")
    return inventory


def stage(args, revision, version, root):
    inventory_dir = root / "sbom"
    inventory_dir.mkdir()
    native_inventories = {}
    for target in TARGETS[args.platform]:
        path = args.sboms / f"psc-ffi_{target}.cdx.json"
        native_inventories[target] = check_inventory(
            path, "psc-ffi", version, revision=revision, target=target
        )
        shutil.copyfile(path, inventory_dir / path.name)
    collect_rust_notices(native_inventories, revision, REPO, root / "licenses/rust")

    if args.platform == "macos":
        package = root / "swift-package"
        package.mkdir()
        for directory in ("Sources", "Tests", "psc_ffiFFI.xcframework"):
            shutil.copytree(args.build / directory, package / directory, symlinks=True)
        for name in ("Package.swift", "LICENSE", "NOTICE"):
            shutil.copyfile(args.build / name, package / name)
    else:
        shutil.copyfile(
            args.build / "library/build/outputs/aar/library-release.aar",
            root / f"psc-android-{version}.aar",
        )
        shutil.copyfile(
            args.build / "sample/build/outputs/apk/debug/sample-debug.apk",
            root / "psc-android-sample-debug.apk",
        )
        resolved = []
        for module in ("library", "sample"):
            path = args.build / module / "build/reports/cyclonedx-direct/bom.json"
            resolved.append(check_inventory(path, f"psc-android-{module}", version))
            shutil.copyfile(path, inventory_dir / f"psc-android-{module}.cdx.json")
        shutil.copytree(REPO / "release/notices/android", root / "licenses/android")
        diff = android_notice_diff(resolved)
        (root / "android-notice-diff.json").write_text(
            json.dumps(diff, indent=2) + "\n", encoding="utf-8"
        )
        print(f"Android notice differences for review: {json.dumps(diff)}")

    for name in ("LICENSE", "NOTICE", "THIRD_PARTY_NOTICES.md"):
        shutil.copyfile(REPO / name, root / name)
    shutil.copyfile(REPO / "release/RELEASE_NOTES.md", root / "RELEASE_NOTES.md")
    (root / "psc-source-revision.txt").write_text(f"{revision}\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("platform", choices=TARGETS)
    parser.add_argument("build", type=Path, help="generated Swift package or Android Gradle project")
    parser.add_argument("sboms", type=Path, help="output from release/rust-sbom.sh")
    parser.add_argument("output", type=Path, help="new output directory")
    args = parser.parse_args()

    try:
        revision = subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=REPO, text=True
        ).strip()
        if (args.sboms / "psc-source-revision.txt").read_text().strip() != revision:
            raise ValueError("the native inventories must come from the checked-out commit")
        with (REPO / "Cargo.toml").open("rb") as manifest:
            version = tomllib.load(manifest)["workspace"]["package"]["version"]
        name = f"psc-{args.platform}-{version}-review"
        if args.output.exists():
            raise FileExistsError(f"{args.output} already exists")
        with TemporaryDirectory(dir=args.output.parent) as temp:
            root = Path(temp) / name
            root.mkdir()
            stage(args, revision, version, root)
            bundle = Path(temp) / "bundle"
            bundle.mkdir()
            path = bundle / f"{name}.tar.gz"
            with tarfile.open(path, "w:gz") as archive:
                archive.add(root, arcname=name)
            with path.open("rb") as archive:
                checksum = hashlib.file_digest(archive, "sha256").hexdigest()
            (bundle / "SHA256SUMS").write_text(
                f"{checksum}  {path.name}\n", encoding="utf-8"
            )
            bundle.rename(args.output)
    except (KeyError, OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Could not stage the review package: {error}\n")


if __name__ == "__main__":
    main()
