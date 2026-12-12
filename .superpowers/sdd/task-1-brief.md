## Task 1: Skill 骨架与离线校验器

**Files:**
- Create: `scripts/check-book-annotation.py`
- Create: `scripts/tests/test_check_book_annotation.py`
- Create: `examples/skills/book-annotation/SKILL.md`

**Interfaces:**
- Produces: CLI `python scripts/check-book-annotation.py validate-skill <skill-dir>`，退出码 0 表示通过、1 表示失败，错误打印到 stdout。
- Produces: Python 函数 `validate_skill(root: Path) -> list[str]`，供后续任务扩展。
- Consumes: 无。

- [ ] **Step 1: 写失败的校验器测试**

创建 `scripts/tests/test_check_book_annotation.py`：

```python
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "check-book-annotation.py"
SKILL = ROOT / "examples" / "skills" / "book-annotation"


def run(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(SCRIPT), *args],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )


class ValidateSkillTests(unittest.TestCase):
    def test_valid_skill_package_passes(self) -> None:
        result = run("validate-skill", str(SKILL))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("skill ok", result.stdout)

    def test_missing_heading_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            skill_md = copy / "SKILL.md"
            text = skill_md.read_text(encoding="utf-8")
            skill_md.write_text(text.replace("## Evidence", "## Sources"), encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("missing heading", result.stdout)

    def test_missing_frontmatter_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            (copy / "SKILL.md").write_text("# no frontmatter\n", encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("frontmatter", result.stdout)


if __name__ == "__main__":
    unittest.main()
```

- [ ] **Step 2: 运行测试，确认失败**

Run: `python scripts/tests/test_check_book_annotation.py -v`
Expected: FAIL，`can't open file ... check-book-annotation.py` 或 `FileNotFoundError`。

- [ ] **Step 3: 写最小校验器**

创建 `scripts/check-book-annotation.py`：

```python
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
```

- [ ] **Step 4: 再运行测试，确认因缺 SKILL.md 失败**

Run: `python scripts/tests/test_check_book_annotation.py -v`
Expected: FAIL，`missing .../SKILL.md`。

- [ ] **Step 5: 写 SKILL.md**

创建 `examples/skills/book-annotation/SKILL.md`：

````markdown
---
name: book-annotation
description: 社科书稿的注释写作助手。为 Markdown 正文中的 [[注:标签]] 生成释义、考据、互文三类注文；先检索本地证据，再给 2-3 稿，选定后写入 40_notes/ 并替换为脚注引用。
version: 0.1.0
category: writing
tags:
  - annotation
  - book
  - citations
---

# Book Annotation

## When to use

- 用户要求为某段正文“写注”“补注”“改注”。
- 正文中有 `[[注:标签]]`。
- 用户明确说“释义注”“考据注”“互文注”。

## Before drafting

1. 读 `00_meta/style.md`、`00_meta/note-types.md`。
2. 读 `00_meta/notes-examples/` 里 3–5 条旧注。
3. 在 `30_draft/` 定位 `[[注:标签]]`，读前后各 1–2 段。
4. 占位符缺失或不唯一：停下来问，不猜位置。

## Evidence

1. 优先 `knowledge.search`；用 `knowledge.fetch` 取回 3–6 个片段。
2. 没有知识库时，用 `native.fs.grep` 搜 `10_sources/txt/`，再 `native.fs.read`。
3. 不编 source_id、locator、引文、页码、书名。
4. 不默认联网；用户明确要求才用 web，并标注待核。

## Draft

- 单条注：先给证据表，再给 A/B/C 三稿。
- 批量：一次 5–10 个锚点，每条一版推荐稿。
- 模板与长度见 `references/note-types.md`。
- 无证据的句子写 `[待核]`，不要删掉后假装完整。

## Self-check before showing

- `direct` 引文是取回片段中的精确子串。
- 每个 source 有 locator。
- 没有无主句（“众所周知”“学界一般认为”）。
- 注文长度在类型范围内。

## Write back

只有用户选定后才写：

1. 重读正文，确认占位符仍存在且唯一。
2. 分配下一个 `chNN-NNN`。
3. 写 `40_notes/<id>.md`（frontmatter + 注文）。
4. 把 `[[注:标签]]` 替换为 `[^id]`。
5. 报告注文件、正文位置、证据数、未决项。

## Batch

- 5–10 个锚点一轮；每条一稿。
- 用户说“展开第 N 条”时，只为该条出三稿。

## Do not

- 不写 PDF/Word 批注。
- 不维护中央 CSV。
- 不在未确认时插入正文。
- 不把推断写成事实。
- 不用“众所周知”“学界一般认为”代替来源。
````

- [ ] **Step 6: 运行校验器与测试**

Run: `python scripts/check-book-annotation.py validate-skill examples/skills/book-annotation`
Expected: `skill ok`

Run: `python scripts/tests/test_check_book_annotation.py -v`
Expected: 3 tests PASS.

- [ ] **Step 7: 提交**

```bash
git add -- scripts/check-book-annotation.py scripts/tests/test_check_book_annotation.py examples/skills/book-annotation/SKILL.md
git commit -m "feat(skill): add book annotation skill skeleton and validator"
```

---


