"""Collect the notice files shipped with the Rust crates listed in a review SBOM."""

import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess


NOTICE_NAME = re.compile(
    r"^(?:unlicense|licen[cs]e|licensing|notice|copying|copyright)(?:[._-]|$)",
    re.IGNORECASE,
)


def license_files(package):
    crate = Path(package["manifest_path"]).parent.resolve()
    candidates = {entry for entry in crate.iterdir() if NOTICE_NAME.match(entry.name)}
    if package["license_file"]:
        declared = crate / package["license_file"]
        if not declared.is_file():
            raise ValueError(f"{package['name']} has a missing manifest license-file")
        candidates.add(declared)
    files = set()
    for candidate in candidates:
        if candidate.is_file():
            resolved = candidate.resolve()
            if not resolved.is_relative_to(crate):
                raise ValueError(f"{package['name']} has a license outside its crate source")
            files.add(resolved.relative_to(crate))
    return crate, sorted(files)


SUPPLEMENTS = Path(__file__).resolve().parent / "notices/rust"


def supplement_for(package, provenance):
    """Return a reviewed upstream notice for a crate that ships none, after verifying it."""
    entries = json.loads((SUPPLEMENTS / "supplements.json").read_text(encoding="utf-8"))["crates"]
    entry = entries.get(f"{package['name']} {package['version']}")
    if entry is None:
        return None
    revision = provenance.get("git", {}).get("sha1")
    if entry["upstream_revision"] != revision or entry["declared_license"] != package["license"]:
        raise ValueError(f"{package['name']} supplement does not match the locked crate")
    path = SUPPLEMENTS / entry["file"]
    if hashlib.sha256(path.read_bytes()).hexdigest() != entry["sha256"]:
        raise ValueError(f"{package['name']} supplement does not match its recorded checksum")
    return path, entry


def collect_rust_notices(inventories, revision, repo, output):
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--offline"],
        cwd=repo,
        text=True,
    )
    packages = {package["id"]: package for package in json.loads(metadata)["packages"]}
    targets_by_package = {}
    for target, inventory in inventories.items():
        for component in inventory["components"]:
            reference = component["bom-ref"]
            if reference.startswith(f"psc-source:{revision}/"):
                continue
            package = packages.get(reference)
            if package is None:
                raise ValueError(f"Rust inventory entry is absent from locked Cargo metadata: {reference}")
            if (package["name"], package["version"]) != (component["name"], component["version"]):
                raise ValueError(f"Rust inventory entry has mismatched metadata: {reference}")
            targets_by_package.setdefault(reference, set()).add(target)

    entries = []
    for reference, targets in sorted(targets_by_package.items()):
        package = packages[reference]
        crate, files = license_files(package)
        destination = output / f"{package['name']}-{package['version']}"
        vcs_info = crate / ".cargo_vcs_info.json"
        provenance = json.loads(vcs_info.read_text(encoding="utf-8")) if vcs_info.is_file() else {}
        supplement = None if files else supplement_for(package, provenance)
        if files or supplement:
            destination.mkdir(parents=True)
        records = []
        for relative_path in files:
            dest = destination / relative_path
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(crate / relative_path, dest)
            with dest.open("rb") as stream:
                checksum = hashlib.file_digest(stream, "sha256").hexdigest()
            records.append({"path": dest.relative_to(output).as_posix(), "sha256": checksum})
        supplemented_from = None
        if supplement:
            path, entry = supplement
            dest = destination / path.name
            shutil.copyfile(path, dest)
            records.append({"path": dest.relative_to(output).as_posix(), "sha256": entry["sha256"]})
            supplemented_from = entry["source_url"]
        entries.append({
            "name": package["name"],
            "version": package["version"],
            "cargo_id": reference,
            "declared_license": package["license"],
            "upstream_repository": package["repository"],
            "upstream_revision": provenance.get("git", {}).get("sha1"),
            "upstream_crate_path": provenance.get("path_in_vcs"),
            "targets": sorted(targets),
            "files": records,
            "supplemented_from": supplemented_from,
        })

    report = {
        "source_revision": revision,
        "packages": entries,
        "packages_without_notice_files": [
            f"{entry['name']} {entry['version']}" for entry in entries if not entry["files"]
        ],
    }
    output.mkdir(parents=True, exist_ok=True)
    (output / "index.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"Indexed {len(entries)} Rust dependencies, "
          f"{len(report['packages_without_notice_files'])} without a packaged notice file")
