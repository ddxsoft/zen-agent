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
TYPE_LIMITS = {"释义": (60, 120), "考据": (120, 250), "互文": (80, 150)}
SOURCE_MODES = {"direct", "paraphrase"}
NOTE_STATUSES = {"draft", "checked", "needs-check"}
ID_RE = re.compile(r"^ch\d{2}-\d{3}$")


def normalize(text: str) -> str:
    return text.replace("\r\n", "\n").replace("\r", "\n")


def read_utf8(path: Path, errors: list[str]) -> str | None:
    """Read *path* as UTF-8, recording a clean error instead of raising."""
    try:
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        errors.append(f"{path}: not valid UTF-8")
        return None


def clean_scalar(value: str) -> str:
    """Unwrap a quoted YAML scalar or strip a trailing ``# comment``."""
    value = value.strip()
    if value[:1] in ("'", '"'):
        quote = value[0]
        end = value.find(quote, 1)
        if end != -1:
            return value[1:end]
    marker = value.find(" #")
    if marker != -1:
        value = value[:marker]
    return value.strip()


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
            value = clean_scalar(value)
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
            data["sources"].append({key.strip(): clean_scalar(value)})
        elif not data["sources"]:
            # A nested line before the first list item (e.g. 4-space indentation
            # or a mapping under "sources:"); there is no current entry to extend.
            continue
        elif indent > item_indent:
            key, _, value = stripped.partition(":")
            data["sources"][-1][key.strip()] = clean_scalar(value)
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
    raw = read_utf8(skill, errors)
    if raw is None:
        return errors
    text = normalize(raw)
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


def check_book(root: Path) -> list[str]:
    if not root.is_dir():
        return [f"missing book root {root}"]
    errors: list[str] = []
    notes_dir = root / "40_notes"
    draft_dir = root / "30_draft"
    source_dir = root / "10_sources" / "txt"

    if not notes_dir.is_dir():
        errors.append(f"missing notes directory {notes_dir}")
    if not draft_dir.is_dir():
        errors.append(f"missing draft directory {draft_dir}")
    if not source_dir.is_dir():
        errors.append(f"missing sources directory {source_dir}")

    notes: dict[str, tuple[dict[str, object], str, Path]] = {}
    for path in sorted(notes_dir.glob("*.md")):
        raw = read_utf8(path, errors)
        if raw is None:
            continue
        try:
            data, body = parse_frontmatter(raw)
        except ValueError as exc:
            errors.append(f"{path.name}: frontmatter parse error: {exc}")
            continue
        if data is None:
            errors.append(f"{path.name}: missing frontmatter")
            continue
        note_id = str(data.get("id", ""))
        if not ID_RE.match(note_id):
            errors.append(f"{path.name}: bad id {note_id}")
            continue
        if note_id in notes:
            errors.append(f"duplicate id {note_id}")
            continue
        if path.stem != note_id:
            errors.append(f"{path.name}: filename does not match id {note_id}")
        notes[note_id] = (data, body, path)

    manuscript = ""
    refs: set[str] = set()
    for path in sorted(draft_dir.rglob("*.md")):
        raw = read_utf8(path, errors)
        if raw is None:
            continue
        text = normalize(raw)
        manuscript += text + "\n"
        refs.update(re.findall(r"\[\^([^\]]+)\]", text))

    for note_id in sorted(set(notes) - refs):
        errors.append(f"orphan note {note_id}")
    for note_id in sorted(refs - set(notes)):
        errors.append(f"missing note {note_id}")

    for note_id, (data, body, path) in notes.items():
        note_type = str(data.get("type", ""))
        status = str(data.get("status", ""))
        if status not in NOTE_STATUSES:
            errors.append(f"{note_id}: unknown status {status}")
        if note_type not in TYPE_LIMITS:
            errors.append(f"{note_id}: unknown type {note_type}")
        elif status != "needs-check":
            length = len(re.sub(r"\s+", "", body))
            low, high = TYPE_LIMITS[note_type]
            if not (low <= length <= high):
                errors.append(f"{note_id}: length {length} outside {low}-{high}")

        anchor = str(data.get("anchor", ""))
        if not anchor:
            errors.append(f"{note_id}: missing anchor")
        elif anchor not in manuscript:
            errors.append(f"{note_id}: anchor not found in manuscript")

        sources = data.get("sources", [])
        if not isinstance(sources, list):
            errors.append(f"{note_id}: sources must be a list")
            continue
        if status == "needs-check":
            if "待核" not in body:
                errors.append(f"{note_id}: needs-check without 待核")
        elif not sources:
            errors.append(f"{note_id}: no sources and not needs-check")

        for source in sources:
            if not isinstance(source, dict):
                errors.append(f"{note_id}: source must be an object")
                continue
            for key in ("source_id", "locator", "quote", "mode"):
                if not source.get(key):
                    errors.append(f"{note_id}: source missing {key}")
            mode = str(source.get("mode", ""))
            if mode and mode not in SOURCE_MODES:
                errors.append(f"{note_id}: unknown source mode {mode}")
            if mode == "direct":
                source_id = str(source.get("source_id", ""))
                source_path = source_dir / f"{source_id}.txt"
                if not source_path.exists():
                    errors.append(f"{note_id}: missing source file {source_id}.txt")
                    continue
                source_text = read_utf8(source_path, errors)
                if source_text is None:
                    continue
                if str(source.get("quote", "")) not in normalize(source_text):
                    errors.append(f"{note_id}: direct quote not found")
    return errors


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="command", required=True)
    validate = sub.add_parser("validate-skill")
    validate.add_argument("skill_dir")
    book = sub.add_parser("check-book")
    book.add_argument("book_root")
    args = parser.parse_args(argv)

    if args.command == "check-book":
        errors = check_book(Path(args.book_root))
        if errors:
            for error in errors:
                print(error)
            return 1
        print("book ok")
        return 0

    errors = validate_skill(Path(args.skill_dir))
    if errors:
        for error in errors:
            print(error)
        return 1
    print("skill ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
