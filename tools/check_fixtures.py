"""Validate the Phase A offline scenario files without executing sync behavior."""
import argparse
from datetime import datetime
import hashlib
import json
from pathlib import Path
import re
import sys

from jsonschema import Draft202012Validator, FormatChecker


FORMATS = FormatChecker(formats=["uuid"])
DATE_TIME = re.compile(
    r"[0-9]{4}-[0-9]{2}-[0-9]{2}[Tt][0-9]{2}:[0-9]{2}:[0-9]{2}"
    r"(?:\.[0-9]+)?(?:[Zz]|[+-][0-9]{2}:[0-9]{2})"
)


@FORMATS.checks("date-time", raises=ValueError)
def rfc3339(value):
    if not isinstance(value, str):
        return True
    if not DATE_TIME.fullmatch(value):
        return False
    if value[-1] not in "Zz" and int(value[-2:]) >= 60:
        return False
    return datetime.fromisoformat(value.upper()).tzinfo is not None


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key: {key}")
        result[key] = value
    return result


def reject_constant(value):
    raise ValueError(f"invalid JSON constant: {value}")


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_object,
                      parse_constant=reject_constant)


def scenario_errors(path, fixture):
    if path.stem != fixture["id"]:
        yield "scenario id does not match its filename"

    initial = fixture["initial_state"]
    devices = initial["devices"]
    uuids = [device["device_id"].lower() for device in devices.values()]
    if len(set(uuids)) != len(uuids):
        yield "device IDs must be unique"
    fault_ids = [fault["id"] for fault in fixture.get("faults", [])]
    if len(set(fault_ids)) != len(fault_ids):
        yield "fault IDs must be unique"

    last = {}
    for index, operation in enumerate(fixture["operations"], start=1):
        device = operation.get("device")
        if device is not None and device not in devices:
            yield f"operation {index} references unknown device {device}"
        if operation["op"] in {"sync", "connect_route"}:
            last[device] = operation
    for name, expected in fixture["expected"].get("devices", {}).items():
        if name not in devices:
            yield f"expected state references unknown device {name}"
        op = last.get(name, {})
        if "expect_error" in op and "last_error" in expected and op["expect_error"] != expected["last_error"]:
            yield f"final error does not match the last explicit operation for {name}"

    remote = initial.get("remote_files", {})
    for name, device in devices.items():
        for file, base in device.get("base_state", {}).items():
            current = remote.get(file)
            if current is not None and current["revision"] == base["revision"]:
                digest = hashlib.sha256(current["content"].encode("utf-8")).hexdigest()
                if base["content_hash"] != "sha256:" + digest:
                    yield f"{name} base hash differs from remote bytes at the same revision: {file}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    root = parser.parse_args().root
    schema = read_json(root / "spec/schemas/fixture.schema.json")
    Draft202012Validator.check_schema(schema)
    validator = Draft202012Validator(schema, format_checker=FORMATS)
    files = sorted((root / "fixtures").glob("*.json"))
    if not files:
        print("No fixtures found.", file=sys.stderr)
        return 1
    failures = 0
    for path in files:
        try:
            fixture = read_json(path)
            issues = [
                f"{'/'.join(map(str, error.absolute_path)) or '<root>'}: {error.message}"
                for error in validator.iter_errors(fixture)
            ]
            if not issues:
                issues.extend(scenario_errors(path, fixture))
        except (ValueError, OSError) as error:
            issues = [str(error)]
        for issue in issues:
            failures += 1
            print(f"{path.name}: {issue}", file=sys.stderr)
    if failures:
        print(f"Fixture validation failed with {failures} issue(s).", file=sys.stderr)
        return 1
    print(f"Validated {len(files)} PSC fixtures.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
