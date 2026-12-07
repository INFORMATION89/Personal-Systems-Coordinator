"""Compare Clippy diagnostics at corresponding lines in two source trees."""

import json
import sys
from difflib import SequenceMatcher
from functools import cache
from pathlib import Path


def warnings(log):
    """Deduplicate warnings repeated by Cargo for different targets."""
    result = {}
    with log.open(encoding="utf-8") as messages:
        for line in messages:
            item = json.loads(line)
            if item.get("reason") != "compiler-message":
                continue
            message = item["message"]
            if message["level"] != "warning":
                continue
            code = (message["code"] or {}).get("code", "")
            locations = tuple(
                (span["file_name"], span["line_start"], span["column_start"])
                for span in message["spans"]
                if span["is_primary"]
            )
            key = (item["target"]["name"], code, message["message"], locations)
            result[key] = message["rendered"]
    return result


def comparison(reference, candidate):
    """Map candidate lines that have an unchanged counterpart in the reference."""

    @cache
    def matching_lines(name):
        path = Path(name)
        if path.is_absolute() or ".." in path.parts:
            return None
        before, after = reference / path, candidate / path
        if not before.is_file() or not after.is_file():
            return None
        old = before.read_text(encoding="utf-8").splitlines()
        new = after.read_text(encoding="utf-8").splitlines()
        if old == new:
            return None
        matcher = SequenceMatcher(None, old, new, autojunk=False)
        return {
            current + offset + 1: original + offset + 1
            for original, current, count in matcher.get_matching_blocks()
            for offset in range(count)
        }

    def previous(key):
        target, code, message, locations = key
        original = []
        for name, line, column in locations:
            matches = matching_lines(name)
            original.append((name, line if matches is None else matches.get(line), column))
        return target, code, message, tuple(original)

    return previous


def main(reference, reference_log, candidate_log):
    before = warnings(reference_log)
    after = warnings(candidate_log)
    previous = comparison(reference, Path.cwd())
    new = [rendered for key, rendered in after.items() if previous(key) not in before]
    print(f"Clippy warnings: {len(before)} in reference, {len(after)} in candidate, {len(new)} new")
    for rendered in new:
        sys.stderr.write(rendered or "New compiler warning with no rendered diagnostic.\n")
    return bool(new)


if __name__ == "__main__":
    sys.exit(main(*map(Path, sys.argv[1:])))
