"""Validate the inputs for the Rust metadata round-trip tests."""
from pathlib import Path

from jsonschema import Draft202012Validator

from check_fixtures import FORMATS, read_json


def main():
    root = Path(__file__).resolve().parents[1]
    schemas = root / "spec/schemas"
    samples = root / "crates/psc-core/tests/data"
    names = ("workspace", "app-registry", "device-status", "tombstone")
    for name in names:
        schema = read_json(schemas / f"{name}.schema.json")
        Draft202012Validator.check_schema(schema)
        sample = read_json(samples / f"{name}.json")
        Draft202012Validator(schema, format_checker=FORMATS).validate(sample)
        print(f"Validated metadata sample: {name}")


if __name__ == "__main__":
    main()
