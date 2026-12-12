#!/usr/bin/env python3
"""Validate the book-annotation skill package and a Markdown book layout."""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path
from typing import Any

REQUIRED_HEADINGS = [
    "## When to use",
    "## Before drafting",
    "## Evidence",
    "## Draft",
    "## Self-check before showing",
    "## Write back",
    "## Batch",
    "## Do not",
]
REQUIRED_FRONTMATTER = ["name", "description", "version", "category"]
REQUIRED_REFERENCES = {
    "references/note-types.md": ["## 释义", "## 考据", "## 互文"],
    "references/style-template.md": ["## 句式禁令", "## 范文"],
}


def normalize(text: str) -> str:
    return text.replace("\r\n", "\n").replace("\r", "\n")


def parse_frontmatter(text: str) -> tuple[dict[str, Any] | None, str]:
    text = normalize(text)
    if not text.startswith("---\n"):
        return None, text
    end = text.find("\n---\n", 4)
    if end == -1:
        return None, text
    raw = text[4:end]
    body = text[end + 5 :]
    data: dict[str, Any] = {"sources": []}
    current = ""
    item_indent = -1
    for line in raw.splitlines():
        if not line.strip():
            continue
        indent = len(line) - len(line.lstrip(" "))
        stripped = line.strip()
        if indent == 0:
            key, _, value = stripped.partition(":")
            key = key.strip()
            value = value.strip().strip('"')
            item_indent = -1
            if key == "sources":
                current = "sources"
                continue
            data[key] = value
            current = key
        elif current != "sources":
            continue
        elif stripped.startswith("- "):
            item_indent = indent
            key, _, value = stripped[2:].partition(":")
            data["sources"].append({key.strip(): value.strip().strip('"')})
        elif not data["sources"]:
            # A nested line before the first list item (e.g. 4-space indentation
            # or a mapping under "sources:"); there is no current entry to extend.
            continue
        elif indent > item_indent:
            key, _, value = stripped.partition(":")
            data["sources"][-1][key.strip()] = value.strip().strip('"')
    return data, body


def strip_fenced_code(text: str) -> list[str]:
    """Return the lines of *text* that are outside ```/~~~ fenced code blocks."""
    kept: list[str] = []
    fence_char = ""
    fence_len = 0
    for line in normalize(text).splitlines():
        stripped = line.lstrip()
        if fence_char:
            if (
                stripped.startswith(fence_char * fence_len)
                and stripped.strip(fence_char).strip() == ""
            ):
                fence_char = ""
                fence_len = 0
            continue
        match = re.match(r"(`{3,}|~{3,})", stripped)
        if match is None:
            kept.append(line)
            continue
        fence_char = match.group(1)[0]
        fence_len = len(match.group(1))
    return kept


def validate_skill(root: Path) -> list[str]:
    errors: list[str] = []
    skill = root / "SKILL.md"
    if not skill.is_file():
        return [f"missing {skill}"]
    text = normalize(skill.read_text(encoding="utf-8"))
    data, _ = parse_frontmatter(text)
    if data is None:
        errors.append("SKILL.md missing frontmatter")
    else:
        for key in REQUIRED_FRONTMATTER:
            if not data.get(key):
                errors.append(f"frontmatter missing {key}")
        if data.get("name") != "book-annotation":
            errors.append("frontmatter name must be book-annotation")
    body_lines = strip_fenced_code(text)
    for heading in REQUIRED_HEADINGS:
        pattern = rf"{re.escape(heading)}\s*$"
        if not any(re.match(pattern, line) for line in body_lines):
            errors.append(f"missing heading {heading}")
    if "TODO" in text or "TBD" in text:
        errors.append("SKILL.md contains TODO/TBD")
    for rel, headings in REQUIRED_REFERENCES.items():
        path = root / rel
        if not path.is_file():
            errors.append(f"missing reference {rel}")
            continue
        try:
            content = normalize(path.read_text(encoding="utf-8"))
        except (OSError, UnicodeDecodeError):
            errors.append(f"cannot read reference {rel}")
            continue
        visible = strip_fenced_code(content)
        for heading in headings:
            pattern = rf"{re.escape(heading)}\s*$"
            if not any(re.match(pattern, line) for line in visible):
                errors.append(f"missing reference heading {heading} in {rel}")
    return errors


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="command", required=True)
    validate = sub.add_parser("validate-skill")
    validate.add_argument("skill_dir")
    args = parser.parse_args(argv)

    errors = validate_skill(Path(args.skill_dir))
    if errors:
        for error in errors:
            print(error)
        return 1
    print("skill ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
