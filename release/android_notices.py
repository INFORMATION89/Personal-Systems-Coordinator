"""Compare the Gradle-resolved Android components with the recorded evidence."""

import json
from pathlib import Path

INVENTORY = Path(__file__).resolve().parent / "notices/android/inventory.json"


def declared(component):
    names = [
        entry.get("license", {}).get("id") or entry.get("license", {}).get("name")
        for entry in component.get("licenses", [])
    ]
    return sorted(name for name in names if name)


def android_notice_diff(sboms, inventory_path=INVENTORY):
    """Return what differs between the CycloneDX reports and the evidence file.

    The evidence file lists Maven-resolved components. Gradle can resolve other
    versions, so a difference is something for a reviewer to check, not an error.
    """
    recorded = {
        (c["group"], c["artifact"]): c
        for c in json.loads(inventory_path.read_text(encoding="utf-8"))["components"]
    }
    resolved = {}
    for sbom in sboms:
        for component in sbom.get("components", []):
            key = (component.get("group", ""), component["name"])
            resolved[key] = component
    own = {key for key in resolved if key[0].startswith("psc")}
    resolved = {key: value for key, value in resolved.items() if key not in own}
    changed, unlicensed = [], []
    for key, component in sorted(resolved.items()):
        if not declared(component):
            unlicensed.append(f"{key[0]}:{key[1]}:{component.get('version')}")
        if key in recorded and recorded[key]["version"] != component.get("version"):
            changed.append(
                {
                    "component": f"{key[0]}:{key[1]}",
                    "recorded": recorded[key]["version"],
                    "resolved": component.get("version"),
                }
            )
    return {
        "not_in_inventory": [
            f"{g}:{n}:{resolved[(g, n)].get('version')}"
            for g, n in sorted(set(resolved) - set(recorded))
        ],
        "not_resolved": [f"{g}:{n}" for g, n in sorted(set(recorded) - set(resolved))],
        "version_changed": changed,
        "no_declared_license": unlicensed,
    }
