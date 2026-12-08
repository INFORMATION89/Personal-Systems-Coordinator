"""Collect the third-party notices for the Rust code linked into the Windows library.

Usage: python release/windows_notices.py <new-output-directory> <rust-target>...

The dependency list comes from Cargo itself, so no extra tool is needed. Run
`cargo fetch --locked` first so that every locked crate is available offline.
"""

import json
from pathlib import Path
import shutil
import subprocess
import sys

from rust_notices import collect_rust_notices


REPO = Path(__file__).resolve().parent.parent
LIBRARY = "psc-ffi"


def run(*command):
    return subprocess.check_output(command, cwd=REPO, text=True, encoding="utf-8")


def linked_components(target):
    """List the outside crates reachable from the library through normal dependencies."""
    metadata = json.loads(run(
        "cargo", "metadata", "--format-version", "1", "--locked", "--offline",
        "--filter-platform", target,
    ))
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    pending = [key for key, package in packages.items()
               if package["name"] == LIBRARY and key in metadata["workspace_members"]]
    if not pending:
        raise SystemExit(f"{LIBRARY} was not found in the workspace.")
    reached = set()
    while pending:
        current = pending.pop()
        if current in reached:
            continue
        reached.add(current)
        pending.extend(
            dependency["pkg"] for dependency in nodes[current]["deps"]
            if any(kind["kind"] is None for kind in dependency["dep_kinds"])
        )
    return [
        {"bom-ref": key, "name": packages[key]["name"], "version": packages[key]["version"]}
        for key in sorted(reached - set(metadata["workspace_members"]))
    ]


def copy_standard_library_notices(output):
    documents = Path(run("rustc", "--print", "sysroot").strip()) / "share/doc/rust"
    output.mkdir()
    shutil.copyfile(documents / "COPYRIGHT-library.html", output / "COPYRIGHT-library.html")
    shutil.copytree(documents / "licenses", output / "licenses")


def main():
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    output = Path(sys.argv[1]).resolve()
    output.mkdir()
    revision = run("git", "rev-parse", "HEAD").strip()
    inventories = {target: {"components": linked_components(target)} for target in sys.argv[2:]}
    collect_rust_notices(inventories, revision, REPO, output / "rust")
    index = json.loads((output / "rust/index.json").read_text(encoding="utf-8"))
    if index["packages_without_notice_files"]:
        raise SystemExit(
            "Add a reviewed notice under release/notices/rust for: "
            + ", ".join(index["packages_without_notice_files"])
        )
    copy_standard_library_notices(output / "rust-standard-library")


if __name__ == "__main__":
    main()
