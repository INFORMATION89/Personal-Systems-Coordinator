#!/usr/bin/env python3
"""Stops two things from getting in: typed-in design values, and decisions the owner didn't make.

Looks only at added lines. Runs before each commit, and in CI with a base:  check_rules.py origin/main
A value that has to stay in place keeps a reason on its line:  // fixed: matches the system's check mark
"""
import re
import subprocess
import sys

TOKEN_FILES = re.compile(r"(^|/)(theme|tokens?|design)/|(Theme|Tokens?|Color|Type|Shape|Dimens?|Motion)\.\w+$|tokens?[\w.-]*\.css$", re.I)
SKIP = re.compile(r"(^|/)(tests?|androidTest|\w*Tests|build|dist|node_modules)/|Preview")
NUMBER = r"-?(?:[1-9]\d*(?:\.\d+)?|0?\.\d*[1-9]\d*|0\.\d*[1-9]\d*)"
VALUES = {
    "kt": re.compile(rf"\b{NUMBER}\.(dp|sp|em)\b|\bColor\(0x|\b(tween|durationMillis\s*=)\s*\(?\s*\d{{2,}}|\balpha\s*=\s*{NUMBER}f?"),
    "swift": re.compile(
        rf"\.(padding|cornerRadius|offset|opacity|blur|shadow|frame|lineSpacing|tracking)\([^)]*?(?<![\w.]){NUMBER}(?![\w.])"
        rf"|\b(spacing|cornerRadius|lineWidth|duration):\s*{NUMBER}|\.system\(size:\s*\d|\bColor\((red|white|hue):|#colorLiteral"),
    "css": re.compile(r":[^{]*#[0-9a-fA-F]{3,8}\b|(?<![\w.-])(?!0)\d*\.?\d+(px|rem|em|ms)\b"),
    "xaml": re.compile(r"\b(Margin|Padding|FontSize|CornerRadius|Spacing)=\"[\d,. ]*[1-9][\d,. ]*\"|=\"#[0-9a-fA-F]{6,8}\""),
}
# Fully visible, a multiple of a token, and screen widths in a media query aren't design values.
FINE = re.compile(
    r"\s[*/]\s*[\d.]+|(?<=opacity\()1(\.0)?(?=\))|\? *[\d.]+ *: *0(?=\))|\? *0 *: *1(?=\))|\balpha\s*=\s*1f?\b(?!\.)|@(media|container).*?\{"
)


def added(base):
    """Yields (file, line number, text) for each added line."""
    args = ["git", "diff", "--unified=0", "--no-color", "--no-ext-diff"] + ([f"{base}...HEAD"] if base else ["--cached"])
    name, number = "", 0
    for line in subprocess.run(args, capture_output=True, text=True, encoding="utf-8", errors="replace", check=True).stdout.splitlines():
        if line.startswith("+++ "):
            name = line[6:] if line.startswith("+++ b/") else ""
        elif line.startswith("@@"):
            number = int(re.search(r"\+(\d+)", line).group(1)) - 1
        elif line.startswith("+"):
            number += 1
            yield name, number, line[1:]


def main():
    lines = list(added(sys.argv[1] if len(sys.argv) > 1 else ""))
    problems = []
    for name, number, text in lines:
        kind = VALUES.get(name.rsplit(".", 1)[-1])
        code = re.split(r"\s//|^\s*//|/\*", text)[0]
        code = FINE.sub("", code)
        if kind and not TOKEN_FILES.search(name) and not SKIP.search(name) and "fixed:" not in text and kind.search(code):
            problems.append(f"{name}:{number}: use a token instead of a typed-in value: {text.strip()[:90]}")

    new = [n for name, n, text in lines if name == "docs/DECISIONS.md" and text.startswith("## ")]
    if new:
        ref = "HEAD" if len(sys.argv) > 1 else ""
        page = subprocess.run(["git", "show", f"{ref}:docs/DECISIONS.md"], capture_output=True, text=True, encoding="utf-8", check=True).stdout.splitlines()
        for start in new:
            entry = []
            for text in page[start:]:
                if text.startswith("## "):
                    break
                entry.append(text)
            if not any(re.match(r'\W*Owner\W*(\([^)]{6,}\))?\W*[“"].{2,}[”"]', text) for text in entry):
                problems.append(f'docs/DECISIONS.md:{start}: add the owner\'s own words as a line like  Owner: "..."  '
                                "If they didn't decide it, ask them first or leave it out.")
    if problems:
        print("\n".join(problems))
        sys.exit(1)


if __name__ == "__main__":
    main()
