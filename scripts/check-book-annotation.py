#!/usr/bin/env python3
"""Validate the book-annotation skill package and a Markdown book layout."""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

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


def normalize(text: str) -> str:
    return text.replace("\r\n", "\n").replace("\r", "\n")


def parse_frontmatter(text: str) -> tuple[dict[str, object] | None, str]:
    text = normalize(text)
    if not text.startswith("---\n"):
        return None, text
    end = text.find("\n---\n", 4)
    if end == -1:
        return None, text
    raw = text[4:end]
    body = text[end + 5 :]
    data: dict[str, object] = {"sources": []}
    current = ""
    for line in raw.splitlines():
        if not line.strip():
            continue
        if line.startswith("  - "):
            if current != "sources":
                continue
            key, _, value = line[4:].partition(":")
            data["sources"].append({key.strip(): value.strip().strip('"')})
        elif line.startswith("    ") and current == "sources":
            key, _, value = line.strip().partition(":")
            data["sources"][-1][key.strip()] = value.strip().strip('"')
        else:
            key, _, value = line.partition(":")
            key = key.strip()
            value = value.strip().strip('"')
            if key == "sources":
                current = "sources"
                continue
            data[key] = value
            current = key
    return data, body


def validate_skill(root: Path) -> list[str]:
    errors: list[str] = []
    skill = root / "SKILL.md"
    if not skill.exists():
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
    for heading in REQUIRED_HEADINGS:
        if heading not in text:
            errors.append(f"missing heading {heading}")
    if "TODO" in text or "TBD" in text:
        errors.append("SKILL.md contains TODO/TBD")
    return errors


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="command", required=True)
    validate = sub.add_parser("validate-skill")
    validate.add_argument("skill_dir")
    args = parser.parse_args(argv)

    if args.command == "validate-skill":
        errors = validate_skill(Path(args.skill_dir))
        if errors:
            for error in errors:
                print(error)
            return 1
        print("skill ok")
        return 0
    return 2


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
