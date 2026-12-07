"""Compare UniFFI code and ABI declarations without generated comments or layout."""

import difflib
import re
import sys
from pathlib import Path


SOURCE_TOKEN = re.compile(
    r"(?P<comment>//[^\n]*|/\*.*?\*/)"
    r'|"""(?:.|\n)*?"""|"(?:\\.|[^"\\])*"'
    r"|'(?:\\.|[^'\\])*'"
    r"|\w+|[=<>!&|?+*/%-]+|[^\s]",
    re.DOTALL,
)


def tokens(path):
    return [
        match.group() + "\n"
        for match in SOURCE_TOKEN.finditer(path.read_text(encoding="utf-8"))
        if match.lastgroup != "comment"
    ]


def main(before, after, paths):
    mismatch = False
    for path in paths:
        diff = difflib.unified_diff(
            tokens(before / path), tokens(after / path), f"original/{path}", f"candidate/{path}"
        )
        for line in diff:
            mismatch = True
            sys.stdout.write(line)
        if not mismatch:
            print(f"Generated contract equivalent: {path}")
    return mismatch


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3:]))
