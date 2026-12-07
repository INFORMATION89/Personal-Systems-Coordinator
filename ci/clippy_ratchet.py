"""Compare Clippy diagnostics at corresponding lines in two source trees."""

import json
import re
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


FUNCTION_METRICS = {"clippy::too_many_lines", "clippy::cognitive_complexity"}
FUNCTION_NAME = re.compile(r"\bfn\s+(\w+)\s*[<(]")
METRIC_VALUE = re.compile(r"\((\d+)/(\d+)\)$")


@cache
def functions(path):
    return [FUNCTION_NAME.search(line) for line in path.read_text(encoding="utf-8").splitlines()]


def function_metric(tree, key):
    target, code, message, locations = key
    if code not in FUNCTION_METRICS or len(locations) != 1:
        return None
    (name, line, _), = locations
    relative = Path(name)
    if relative.is_absolute() or ".." in relative.parts or not (tree / relative).is_file():
        return None
    signature = functions(tree / relative)
    metric = METRIC_VALUE.search(message)
    if metric is None or not 0 < line <= len(signature) or signature[line - 1] is None:
        return None
    function = signature[line - 1].group(1)
    # Only use this fallback when the function name identifies one declaration in the file.
    if sum(match is not None and match.group(1) == function for match in signature) != 1:
        return None
    return (target, code, name, function, metric.group(2)), int(metric.group(1))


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
    candidate = Path.cwd()
    previous = comparison(reference, candidate)
    limits = dict(metric for warning in before if (metric := function_metric(reference, warning)))

    def accepted(key):
        if previous(key) in before:
            return True
        if (metric := function_metric(candidate, key)) is None:
            return False
        function, value = metric
        return value <= limits.get(function, -1)

    new = [rendered for key, rendered in after.items() if not accepted(key)]
    print(f"Clippy warnings: {len(before)} in reference, {len(after)} in candidate, {len(new)} new")
    for rendered in new:
        sys.stderr.write(rendered or "New compiler warning with no rendered diagnostic.\n")
    return bool(new)


if __name__ == "__main__":
    sys.exit(main(*map(Path, sys.argv[1:])))
