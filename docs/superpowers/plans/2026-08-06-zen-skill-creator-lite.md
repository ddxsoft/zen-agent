# Zen Skill Creator (Lite) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the Anthropic `skill-creator` profile package with a zen-agent-native lite skill that guides authoring of prompt/context skill packages and validates them via zen authoring CLI + a zen-aligned frontmatter script.

**Architecture:** Archive the existing Claude-oriented tree outside skill discovery roots, then install a new package at `.zen-agent/skills/skill-creator/` with `SKILL.md`, two reference docs, and `scripts/validate_frontmatter.py`. No crate/CLI changes. Generated skills remain lite (no `EXECUTABLES.json`).

**Tech Stack:** Markdown skill packages; Python 3 stdlib (+ PyYAML if already available locally, else pure-regex YAML subset for required fields); Zen Agent `zen skills create|check|dry-run`.

## Global Constraints

- Spec: `docs/superpowers/specs/2026-08-06-zen-skill-creator-lite-design.md` (Approved)
- Skill id/dir: `skill-creator` at `.zen-agent/skills/skill-creator/`
- Old package: move to `.zen-agent/_archive/skill-creator-anthropic/` (must not live under `skills/`)
- Profile path `.zen-agent/` is **gitignored** — skill files are local operator artifacts; plan/spec under `docs/superpowers/` are the tracked artifacts
- No `EXECUTABLES.json`; no Anthropic eval-viewer / agents / run_eval
- No changes to Rust crates, proto, or CLI parsers
- Description authoring limit: **512 bytes** (match `MAX_SKILL_AUTHORING_DESCRIPTION_BYTES`)
- Name: kebab-case `[a-z0-9-]+`, ≤64, no leading/trailing/double hyphens
- Commits: only when the user explicitly asks; otherwise leave working tree as-is after verification

## File map

| File | Responsibility |
| --- | --- |
| `.zen-agent/_archive/skill-creator-anthropic/**` | Archived Anthropic package (moved, not edited) |
| `.zen-agent/skills/skill-creator/SKILL.md` | Attachable workflow for creating zen skills |
| `.zen-agent/skills/skill-creator/references/zen-skill-package.md` | Discovery paths, frontmatter, authoring CLI |
| `.zen-agent/skills/skill-creator/references/writing-guide.md` | Description + budget-friendly body guidance |
| `.zen-agent/skills/skill-creator/scripts/validate_frontmatter.py` | Offline zen-aligned frontmatter check |
| `.zen-agent/skills/skill-creator/scripts/test_validate_frontmatter.py` | Unit tests for the validator |
| `docs/superpowers/specs/2026-08-06-zen-skill-creator-lite-design.md` | Already approved (no change unless gap found) |
| `docs/superpowers/plans/2026-08-06-zen-skill-creator-lite.md` | This plan |

---

### Task 1: Archive Anthropic `skill-creator`

**Files:**
- Move: `.zen-agent/skills/skill-creator/` → `.zen-agent/_archive/skill-creator-anthropic/`

**Interfaces:**
- Produces: empty slot at `.zen-agent/skills/skill-creator/` ready for Task 2–4
- Consumes: existing Anthropic tree must still exist before move

- [ ] **Step 1: Confirm source exists**

```powershell
Test-Path 'E:\taiyi-soft\zen-agent\.zen-agent\skills\skill-creator\SKILL.md'
```

Expected: `True`

- [ ] **Step 2: Create archive parent and move**

```powershell
New-Item -ItemType Directory -Force -Path 'E:\taiyi-soft\zen-agent\.zen-agent\_archive' | Out-Null
if (Test-Path 'E:\taiyi-soft\zen-agent\.zen-agent\_archive\skill-creator-anthropic') {
  throw 'Archive target already exists — abort to avoid overwrite'
}
Move-Item -Path 'E:\taiyi-soft\zen-agent\.zen-agent\skills\skill-creator' `
  -Destination 'E:\taiyi-soft\zen-agent\.zen-agent\_archive\skill-creator-anthropic'
```

- [ ] **Step 3: Verify discovery slot is empty and archive intact**

```powershell
Test-Path 'E:\taiyi-soft\zen-agent\.zen-agent\skills\skill-creator'
Test-Path 'E:\taiyi-soft\zen-agent\.zen-agent\_archive\skill-creator-anthropic\SKILL.md'
Test-Path 'E:\taiyi-soft\zen-agent\.zen-agent\_archive\skill-creator-anthropic\eval-viewer'
```

Expected: `False`, `True`, `True`

- [ ] **Step 4: Commit** — skip unless user asked (`.zen-agent/` is gitignored; nothing to commit for this task)

---

### Task 2: `validate_frontmatter.py` (TDD)

**Files:**
- Create: `.zen-agent/skills/skill-creator/scripts/validate_frontmatter.py`
- Create: `.zen-agent/skills/skill-creator/scripts/test_validate_frontmatter.py`

**Interfaces:**
- Consumes: skill directory path containing `SKILL.md`
- Produces: `validate_skill(path: Path) -> tuple[bool, str]`; CLI exit `0` valid / `1` invalid
- Allowed frontmatter keys: `name`, `description`, `version`, `category`, `tags`, `platforms`, `license`, `author` (optional convenience), `compatibility` (optional, ignored for zen but not rejected if string ≤500)
- Rejects Claude-only defaults that conflict with zen guidance only when present as unknown keys **except** keep rejecting truly unknown keys; **do not** reject `version`/`category`/`tags`/`platforms`
- Name/description limits match authoring: name ≤64, description ≤512 bytes (UTF-8), empty description invalid

- [ ] **Step 1: Write failing tests**

Create `.zen-agent/skills/skill-creator/scripts/test_validate_frontmatter.py`:

```python
#!/usr/bin/env python3
"""Tests for validate_frontmatter.py — run: python test_validate_frontmatter.py"""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

from validate_frontmatter import validate_skill


def write_skill(root: Path, body: str) -> Path:
    root.mkdir(parents=True, exist_ok=True)
    (root / "SKILL.md").write_text(body, encoding="utf-8")
    return root


class ValidateFrontmatterTests(unittest.TestCase):
    def test_accepts_zen_frontmatter(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = write_skill(
                Path(tmp) / "demo-lite",
                """---
name: demo-lite
description: Demo skill for local zen authoring checks and dry-runs.
version: 0.1.0
category: examples
tags:
  - local
  - lite
platforms:
  - windows
  - linux
  - macos
---

# Demo
""",
            )
            ok, msg = validate_skill(path)
            self.assertTrue(ok, msg)

    def test_rejects_missing_description(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = write_skill(
                Path(tmp) / "no-desc",
                """---
name: no-desc
version: 0.1.0
---

# X
""",
            )
            ok, msg = validate_skill(path)
            self.assertFalse(ok)
            self.assertIn("description", msg.lower())

    def test_rejects_invalid_name(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = write_skill(
                Path(tmp) / "Bad_Name",
                """---
name: Bad_Name
description: Has invalid name characters for zen stable names.
---

# X
""",
            )
            ok, msg = validate_skill(path)
            self.assertFalse(ok)
            self.assertIn("name", msg.lower())

    def test_rejects_description_over_512_bytes(self) -> None:
        huge = "x" * 513
        with tempfile.TemporaryDirectory() as tmp:
            path = write_skill(
                Path(tmp) / "too-long",
                f"""---
name: too-long
description: {huge}
---

# X
""",
            )
            ok, msg = validate_skill(path)
            self.assertFalse(ok)
            self.assertIn("512", msg)

    def test_rejects_unknown_keys(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = write_skill(
                Path(tmp) / "weird",
                """---
name: weird
description: Has an unknown frontmatter key that should fail validation.
allowed-tools: Bash
---

# X
""",
            )
            ok, msg = validate_skill(path)
            self.assertFalse(ok)
            self.assertIn("allowed-tools", msg)


if __name__ == "__main__":
    unittest.main()
```

- [ ] **Step 2: Run tests — expect FAIL** (module missing)

```powershell
cd E:\taiyi-soft\zen-agent\.zen-agent\skills\skill-creator\scripts
# directory may not exist yet — create scripts dir first if Task 1 left skills/skill-creator absent
New-Item -ItemType Directory -Force -Path 'E:\taiyi-soft\zen-agent\.zen-agent\skills\skill-creator\scripts' | Out-Null
# write test file first, then:
python test_validate_frontmatter.py
```

Expected: import error or FAIL (`validate_frontmatter` missing)

- [ ] **Step 3: Implement `validate_frontmatter.py`**

```python
#!/usr/bin/env python3
"""Zen-aligned offline frontmatter check for lite skill packages."""

from __future__ import annotations

import re
import sys
from pathlib import Path

ALLOWED_KEYS = {
    "name",
    "description",
    "version",
    "category",
    "tags",
    "platforms",
    "license",
    "author",
    "compatibility",
}

MAX_NAME = 64
MAX_DESCRIPTION_BYTES = 512
MAX_CATEGORY = 64
MAX_TAG = 32
MAX_TAGS = 16
MAX_COMPATIBILITY = 500

NAME_RE = re.compile(r"^[a-z0-9]+(?:-[a-z0-9]+)*$")


def _load_frontmatter(text: str) -> tuple[dict | None, str]:
    if not text.startswith("---"):
        return None, "No YAML frontmatter found"
    match = re.match(r"^---\r?\n(.*?)\r?\n---", text, re.DOTALL)
    if not match:
        return None, "Invalid frontmatter format"
    try:
        import yaml  # type: ignore
    except ImportError:
        return None, "PyYAML is required: pip install pyyaml (offline validator only)"
    try:
        data = yaml.safe_load(match.group(1))
    except Exception as exc:  # noqa: BLE001 — surface parse errors to CLI
        return None, f"Invalid YAML in frontmatter: {exc}"
    if not isinstance(data, dict):
        return None, "Frontmatter must be a YAML dictionary"
    return data, ""


def _valid_name(name: str) -> bool:
    return (
        bool(name)
        and len(name) <= MAX_NAME
        and name == name.lower()
        and NAME_RE.fullmatch(name) is not None
        and name not in {".", "..", "con", "prn", "aux", "nul"}
    )


def validate_skill(skill_path: Path) -> tuple[bool, str]:
    skill_path = Path(skill_path)
    skill_md = skill_path / "SKILL.md"
    if not skill_md.is_file():
        return False, "SKILL.md not found"

    text = skill_md.read_text(encoding="utf-8")
    frontmatter, err = _load_frontmatter(text)
    if frontmatter is None:
        return False, err

    unexpected = set(frontmatter.keys()) - ALLOWED_KEYS
    if unexpected:
        return False, (
            "Unexpected key(s) in SKILL.md frontmatter: "
            + ", ".join(sorted(str(k) for k in unexpected))
            + f". Allowed: {', '.join(sorted(ALLOWED_KEYS))}"
        )

    if "name" not in frontmatter:
        return False, "Missing 'name' in frontmatter"
    if "description" not in frontmatter:
        return False, "Missing 'description' in frontmatter"

    name = frontmatter.get("name")
    if not isinstance(name, str):
        return False, f"Name must be a string, got {type(name).__name__}"
    name = name.strip()
    if not _valid_name(name):
        return False, (
            f"Name '{name}' must be kebab-case (lowercase letters, digits, single hyphens), "
            f"≤{MAX_NAME} chars, and a valid zen stable name"
        )
    if skill_path.name != name:
        return False, f"Directory name '{skill_path.name}' must match frontmatter name '{name}'"

    description = frontmatter.get("description")
    if not isinstance(description, str):
        return False, f"Description must be a string, got {type(description).__name__}"
    description = description.strip()
    if not description:
        return False, "Description must be non-empty"
    desc_bytes = len(description.encode("utf-8"))
    if desc_bytes > MAX_DESCRIPTION_BYTES:
        return False, (
            f"Description is too long ({desc_bytes} bytes). "
            f"Maximum is {MAX_DESCRIPTION_BYTES} bytes."
        )
    if "<" in description or ">" in description:
        return False, "Description cannot contain angle brackets (< or >)"

    if "category" in frontmatter and frontmatter["category"] is not None:
        category = frontmatter["category"]
        if not isinstance(category, str):
            return False, "Category must be a string"
        category = category.strip().lower()
        if not category or len(category) > MAX_CATEGORY:
            return False, f"Category must be 1..{MAX_CATEGORY} characters"

    if "tags" in frontmatter and frontmatter["tags"] is not None:
        tags = frontmatter["tags"]
        if not isinstance(tags, list):
            return False, "Tags must be a list"
        if len(tags) > MAX_TAGS:
            return False, f"Too many tags ({len(tags)}); maximum is {MAX_TAGS}"
        for tag in tags:
            if not isinstance(tag, str) or not tag.strip() or len(tag.strip()) > MAX_TAG:
                return False, f"Each tag must be a non-empty string ≤{MAX_TAG} characters"

    if "platforms" in frontmatter and frontmatter["platforms"] is not None:
        platforms = frontmatter["platforms"]
        if not isinstance(platforms, list):
            return False, "Platforms must be a list"
        allowed_platforms = {"windows", "linux", "macos"}
        for p in platforms:
            if p not in allowed_platforms:
                return False, f"Unsupported platform '{p}'; allowed: {sorted(allowed_platforms)}"

    if "compatibility" in frontmatter and frontmatter["compatibility"]:
        compatibility = frontmatter["compatibility"]
        if not isinstance(compatibility, str):
            return False, "Compatibility must be a string"
        if len(compatibility) > MAX_COMPATIBILITY:
            return False, f"Compatibility is too long (max {MAX_COMPATIBILITY})"

    return True, "Skill frontmatter is valid (zen-aligned)"


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print("Usage: python validate_frontmatter.py <skill_directory>")
        return 1
    ok, message = validate_skill(Path(argv[1]))
    print(message)
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
```

Notes for implementer:

- Implementation note (executed): environment had no PyYAML; validator uses a **stdlib-only** restricted YAML mapping parser instead of requiring pip.
- Directory/name match: tests use matching dir names; keep that check (spec requires name matches directory).

- [ ] **Step 4: Run tests — expect PASS**

```powershell
cd E:\taiyi-soft\zen-agent\.zen-agent\skills\skill-creator\scripts
python test_validate_frontmatter.py
```

Expected: `OK` (all tests pass)

- [ ] **Step 5: Commit** — skip unless user asked

---

### Task 3: Reference docs

**Files:**
- Create: `.zen-agent/skills/skill-creator/references/zen-skill-package.md`
- Create: `.zen-agent/skills/skill-creator/references/writing-guide.md`

**Interfaces:**
- Consumes: contracts from spec §§5–8
- Produces: progressive-disclosure docs linked from `SKILL.md`

- [ ] **Step 1: Write `zen-skill-package.md`** with exactly these sections (full content):

```markdown
# Zen skill package contract (lite)

## Discovery roots

1. Profile: `.zen-agent/skills/<name>/`
2. Workspace: `<workspace>/skills/<name>/`

Same name → workspace overrides profile. Do not place packages under `.zen-agent/_archive/` if they should be discoverable.

## Required layout

- `SKILL.md` required
- Optional: `scripts/`, `references/`, `assets/`, `output/`
- v1 lite: **no** `EXECUTABLES.json`

## Frontmatter

Required: `name`, `description`  
Optional: `version` (default `0.1.0`), `category`, `tags`, `platforms`, `license`, `author`

Limits (authoring):

- `name` ≤ 64, kebab-case, matches directory name
- `description` ≤ 512 **bytes** UTF-8
- `category` ≤ 64; `tags` ≤ 16 × ≤ 32 chars
- `platforms`: `windows` | `linux` | `macos`

## Authoring CLI (source of truth)

```text
zen skills create <name> --description "..." [--category ...] [--tag ...]
zen skills check <name> [--json]
zen skills dry-run <name> --prompt "..." [--json]
```

Do not invent flags such as `--force`, `--overwrite`, `--execute`.

`check` reason codes of interest: missing/invalid `SKILL.md`, invalid stable name, missing description, unsafe/oversized linked files, `script_present` warnings.

## Offline helper

```text
python .zen-agent/skills/skill-creator/scripts/validate_frontmatter.py .zen-agent/skills/<name>
```

Authoritative gate remains `zen skills check`.
```

- [ ] **Step 2: Write `writing-guide.md`** with exactly these sections:

```markdown
# Writing guide for zen lite skills

## Description (trigger surface)

- State **what** the skill does and **when** to use it in the same field.
- Be slightly pushy so attach/discovery fires when useful; stay within 512 bytes.
- Put all “when to use” cues in `description`, not only in the body.

## Body structure

Align with authoring template, then extend as needed:

1. Purpose
2. When to use
3. Instructions (verifiable steps)
4. Examples
5. Failure handling (when tools/scripts exist)
6. STOP / allowed commands (when shell or fs tools are expected)

## Budget-friendly patterns (zen chat)

When the skill uses shell/scripts:

- Prefer **one** fixed workspace-relative command (see `tech-briefing-lite`)
- Forbid package tree discovery (`fs.list` / `dir` / recursive walks) “to find the skill”
- No `pip install` / package-manager loops
- Prefer filesystem write tools over shell redirects for saving outputs

## Progressive disclosure

Keep `SKILL.md` lean. Put long references under `references/` and tell the model when to open them.

## Out of scope for lite creator

- `EXECUTABLES.json` and executable trust/sandbox metadata
- Anthropic `allowed-tools`, eval-viewer, Claude grader loops
```

- [ ] **Step 3: Smoke-read files exist**

```powershell
Get-Item 'E:\taiyi-soft\zen-agent\.zen-agent\skills\skill-creator\references\zen-skill-package.md'
Get-Item 'E:\taiyi-soft\zen-agent\.zen-agent\skills\skill-creator\references\writing-guide.md'
```

- [ ] **Step 4: Commit** — skip unless user asked

---

### Task 4: `SKILL.md` for zen `skill-creator`

**Files:**
- Create: `.zen-agent/skills/skill-creator/SKILL.md`

**Interfaces:**
- Consumes: Task 2 validator path; Task 3 references
- Produces: attachable skill `name: skill-creator`

- [ ] **Step 1: Write `SKILL.md`**

Use this frontmatter and body structure (implementer may tighten Chinese/English mix but must keep CLI identifiers exact):

```markdown
---
name: skill-creator
description: >-
  Create or improve zen-agent lite filesystem skills (SKILL.md packages under
  .zen-agent/skills or workspace/skills). Use when the user wants a new skill,
  rewrite skill-creator, tune skill descriptions/triggers, or validate packages
  with zen skills create/check/dry-run. Prefer this over Anthropic skill-creator
  flows. Do not author EXECUTABLES.json with this skill.
version: 0.1.0
category: development
tags:
  - authoring
  - skills
  - zen-agent
platforms:
  - windows
  - linux
  - macos
---

# Zen Skill Creator (Lite)

Help the operator author **prompt/context** skill packages for zen-agent.

Anthropic eval-viewer / Claude grader pipelines are **out of scope**. The previous package is archived at `.zen-agent/_archive/skill-creator-anthropic/` (not discoverable).

Read `references/zen-skill-package.md` before scaffolding. Read `references/writing-guide.md` before finalizing `description` or tool-budget rules.

## Entry routing

1. Intent only → interview
2. Existing draft/dir → complete + validate
3. Description/trigger only → optimize description
4. User declines formal eval → interview → write → at least one `check`

## Interview (one question at a time)

Cover: kebab-case name, install root (profile vs workspace), outcome, triggers, output shape, scripts vs prompt-only, budget constraints.

## Scaffold

Prefer:

```text
zen skills create <name> --description "..." [--category ...] [--tag ...]
```

If CLI unavailable, write `SKILL.md` manually to the agreed directory using Purpose / When to use / Instructions / Examples. Never invent create flags like `--force` or `--overwrite`.

Default root: `.zen-agent/skills/<name>/`. Workspace root: `skills/<name>/` (overrides profile on name clash).

## Author body

Follow `references/writing-guide.md`. If scripts exist, document the **only** allowed workspace-relative shell commands and a STOP list (no directory discovery, no pip loops).

Do **not** generate `EXECUTABLES.json` in v1.

## Validate

1. `zen skills check <name> [--json]` (authoritative)
2. Optional: `python .zen-agent/skills/skill-creator/scripts/validate_frontmatter.py .zen-agent/skills/<name>`
3. Optional: `zen skills dry-run <name> --prompt "..." [--json]`

Fix errors before handoff. Warnings such as `script_present` are acceptable when scripts are intentional.

## Human acceptance

Provide 2–3 fixture prompts. Guide: `/skill <name>` then trial. Tune `description` and STOP/allow lists from misfires or excess tool use.

## Failure handling

- Create fails (duplicate name, invalid description length) → report and rename or shorten; do not hard-overwrite
- Missing PyYAML for offline script → fall back to `zen skills check` only
- Tight tool budget → edit files + one `check`; avoid exploratory shell
```

- [ ] **Step 2: Self-validate this package**

```powershell
python E:\taiyi-soft\zen-agent\.zen-agent\skills\skill-creator\scripts\validate_frontmatter.py `
  E:\taiyi-soft\zen-agent\.zen-agent\skills\skill-creator
```

Expected: `Skill frontmatter is valid (zen-aligned)`

If `zen` CLI + service available:

```powershell
zen skills check skill-creator --json
```

Expected: no authoring errors (warnings OK for scripts)

- [ ] **Step 3: Commit** — skip unless user asked

---

### Task 5: End-to-end manual verification

**Files:**
- Create (temporary sample): `.zen-agent/skills/demo-lite/SKILL.md` (delete after verify if operator prefers a clean profile)

**Interfaces:**
- Consumes: completed `skill-creator` package
- Produces: evidence that create → check → dry-run path works

- [ ] **Step 1: Confirm single discoverable `skill-creator`**

```powershell
# Archive must not be under skills/
Test-Path 'E:\taiyi-soft\zen-agent\.zen-agent\skills\skill-creator-anthropic'
Test-Path 'E:\taiyi-soft\zen-agent\.zen-agent\_archive\skill-creator-anthropic\SKILL.md'
```

Expected: `False`, `True`

If service up: `zen skills list` shows one `skill-creator`.

- [ ] **Step 2: Create sample lite skill via CLI**

```powershell
zen skills create demo-lite --description "Minimal lite demo skill for skill-creator verification." --category examples --tag demo --json
```

If create only scaffolds minimal template, ensure body exists (create already writes template). Then:

```powershell
zen skills check demo-lite --json
zen skills dry-run demo-lite --prompt "Say what this skill is for in one sentence." --json
python E:\taiyi-soft\zen-agent\.zen-agent\skills\skill-creator\scripts\validate_frontmatter.py `
  E:\taiyi-soft\zen-agent\.zen-agent\skills\demo-lite
```

Expected: check without errors; dry-run returns posture without side effects; frontmatter valid; **no** `EXECUTABLES.json` under `demo-lite`.

- [ ] **Step 3: Optional chat attach**

```text
zen chat
/skill skill-creator
```

Expect attach succeeds. (Full conversational create optional if CLI path already green.)

- [ ] **Step 4: Cleanup** — remove `demo-lite` only if the operator does not want it kept:

```powershell
Remove-Item -Recurse -Force 'E:\taiyi-soft\zen-agent\.zen-agent\skills\demo-lite' -ErrorAction SilentlyContinue
```

- [ ] **Step 5: Commit tracked docs only if user asked**

```text
docs: add zen skill-creator lite spec and plan
```

(Include `docs/superpowers/specs/2026-08-06-zen-skill-creator-lite-design.md` and this plan file.)

---

## Spec coverage

| Spec section | Task |
| --- | --- |
| §3 same-name replace + archive path | 1 |
| §5 package layout | 2–4 |
| §6 generated skill shape / frontmatter | 2, 4, 5 |
| §7 model workflow | 4 (+ refs in 3) |
| §8 validation priority | 2, 4, 5 |
| §9 migration | 1 |
| §10 manual verification | 5 |
| §4 / §11 no EXECUTABLES / no Anthropic eval | 1, 4, 5 |
| §12 no crate changes | all tasks |

## Placeholder / consistency self-check

- No TBD/TODO left in steps
- Validator description limit is **512 bytes** everywhere (not Anthropic 1024)
- Archive path consistently `.zen-agent/_archive/skill-creator-anthropic/`
- CLI examples match `zen skills create|check|dry-run` only

## Execution handoff

Plan complete and saved to `docs/superpowers/plans/2026-08-06-zen-skill-creator-lite.md`.

**Two execution options:**

1. **Subagent-Driven (recommended)** — fresh subagent per task, review between tasks  
2. **Inline Execution** — execute tasks in this session with checkpoints  

Which approach?
