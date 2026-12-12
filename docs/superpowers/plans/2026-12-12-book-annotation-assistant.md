# 书稿注释写作助手 v0.28.1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 交付一个聊天优先的 `book-annotation` skill，让作者在 Markdown 书稿里为 `[[注:标签]]` 生成带证据的释义/考据/互文注文，并在选定后写入 `40_notes/`、替换为 `[^id]`。

**Architecture:** 不改 Rust。一个 skill 包（`SKILL.md` + 两类 reference）定义工作流与模板；一个 Python 标准库检查器验证 skill 结构、书稿夹具与真实注文件；一个验收夹具覆盖正负例；最后用第一章 10 条注做 dogfooding。

**Tech Stack:** Markdown skill 包、Python 3 标准库、现有 `native.fs.*` / `knowledge.*` 工具、`zen skill catalog check/dry-run`。

**设计依据:** [2026-12-12-book-annotation-assistant-design.md](../specs/2026-12-12-book-annotation-assistant-design.md)

**功能版本:** `v0.28.1`。不改 Cargo 版本、不改协议、不改审批、不改 Rust 源码。

## Global Constraints

- 只提交本任务涉及的文件：`git add -- <paths>`；禁止 `git add -A`。
- 工作区可能残留 v0.28.0 的未提交 spec/plan/探针文件；不要动它们，不要混入本计划提交。
- 所有面向用户的文档与 skill 正文用中文；skill frontmatter 的 `name` 固定 `book-annotation`。
- 一条注一个 Markdown 文件；不维护中央 `notes.csv`。
- 不默认联网；不编造 source_id、locator、引文、页码、书名。
- 单条注给 3 稿，批量给 1 稿；未确认不写正文。
- Python 只用标准库；不新增依赖。
- Dogfooding 没有真实书稿/服务时记 `BLOCKED`，不得伪造 PASS。
- 每个任务结束前运行该任务的验证命令，并只提交该任务文件。

---

## 文件结构

| 路径 | 职责 |
| --- | --- |
| `examples/skills/book-annotation/SKILL.md` | skill 触发、流程、输出模板、写回规则 |
| `examples/skills/book-annotation/references/note-types.md` | 释义/考据/互文的定义、长度、模板、反例 |
| `examples/skills/book-annotation/references/style-template.md` | 作者复制到 `00_meta/style.md` 的文风模板 |
| `scripts/check-book-annotation.py` | 离线校验 skill 包与书稿注文件 |
| `scripts/tests/test_check_book_annotation.py` | 校验器的单元测试 |
| `tests/fixtures/book-annotation/` | 正例书稿夹具 |
| `docs/plans/v0.28.1/dogfooding.md` | 第一章 10 条注的记录模板与结果 |
| `docs/plans/v0.28.1/validation.md` | 本版验收命令、结果、PASS/BLOCKED |
| `docs/operations/2026-12-12-book-annotation-guide.md` | 安装、使用、失败处理、指标说明 |

---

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
                raise ValueError("unexpected list item")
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

## Task 2: 三类注模板与文风模板

**Files:**
- Create: `examples/skills/book-annotation/references/note-types.md`
- Create: `examples/skills/book-annotation/references/style-template.md`
- Modify: `scripts/check-book-annotation.py`
- Modify: `scripts/tests/test_check_book_annotation.py`

**Interfaces:**
- Consumes: `validate_skill(root)` from Task 1.
- Produces: `validate_skill` 额外检查两个 reference 文件与关键标题；错误文本包含 `missing reference` 或 `missing reference heading`。

- [ ] **Step 1: 加失败测试**

在 `ValidateSkillTests` 中追加：

```python
    def test_missing_reference_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            reference = copy / "references" / "note-types.md"
            if reference.exists():
                reference.unlink()
            result = run("validate-skill", str(copy))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("missing reference", result.stdout)

    def test_missing_reference_heading_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            copy = Path(tmp) / "book-annotation"
            shutil.copytree(SKILL, copy)
            path = copy / "references" / "note-types.md"
            text = path.read_text(encoding="utf-8").replace("## 考据", "## 考证")
            path.write_text(text, encoding="utf-8")
            result = run("validate-skill", str(copy))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("missing reference heading", result.stdout)
```

- [ ] **Step 2: 运行，确认失败**

Run: `python scripts/tests/test_check_book_annotation.py -v`
Expected: 新增 2 项 FAIL，原因是 reference 文件不存在。

- [ ] **Step 3: 扩展校验器**

在 `scripts/check-book-annotation.py` 顶部常量后加入：

```python
REQUIRED_REFERENCES = {
    "references/note-types.md": ["## 释义", "## 考据", "## 互文"],
    "references/style-template.md": ["## 句式禁令", "## 范文"],
}
```

在 `validate_skill` 的 `return errors` 前加入：

```python
    for rel, headings in REQUIRED_REFERENCES.items():
        path = root / rel
        if not path.exists():
            errors.append(f"missing reference {rel}")
            continue
        content = normalize(path.read_text(encoding="utf-8"))
        for heading in headings:
            if heading not in content:
                errors.append(f"missing reference heading {heading} in {rel}")
```

- [ ] **Step 4: 写 note-types.md**

创建 `examples/skills/book-annotation/references/note-types.md`：

```markdown
# 三类注释模板

长度按“去掉空白字符后的字符数”计算，包含标点。

## 释义

**用途**：解释词、概念、术语在文中的意思，并把它与相邻概念区分开。

**长度**：60–120 字。

**结构**：词在文中的意思 → 与相邻概念的区别 → 文本依据。

**合格例**：

> 此处“理性化”尚未成为韦伯的固定术语，指的是行动朝向可计算性与手段—目的秩序的过程；它与日常语言中宽泛的“合理化”不同。参见《经济与社会》开篇对行为类型的界定。

**反例**：

> 理性化是一个非常重要的概念，值得我们深入思考。

问题：没有释义、没有区分、没有依据，属于空转。

**检查**：

- 是否给出“在本文中是什么意思”，而不是词典义。
- 是否指出至少一个相邻概念的区别。
- 是否落到具体文本或页码。

## 考据

**用途**：考订人物、事件、文本、年代、版本等事实。

**长度**：120–250 字。

**结构**：结论 → 依据 → 异说或未定处。

**合格例**：

> 韦伯于1920年去世，因此《经济与社会》的最终形态由玛丽安妮·韦伯整理出版，并非作者生前定稿。此处引文若涉及全书结构，应区分手稿写作年代与编订版本；早期手稿与后期编订的章节次序并不完全一致，引用时应标明版次与页码，避免把编订者的安排当成韦伯本人的最终意图。参见S001第1页。

**反例**：

> 众所周知，韦伯是社会学大师，他的著作影响深远。

问题：没有结论、没有依据、没有异说，且“众所周知”不是来源。

**检查**：

- 结论是否可被证伪或核对。
- 依据是否给出 locator。
- 是否存在异说、编订差异或未定处；有则写出。

## 互文

**用途**：指出此段与另一段文本的呼应、对照、承袭或反讽关系。

**长度**：80–150 字。

**结构**：与哪段文本相呼应 → 关系类型 → 对理解的作用。

**合格例**：

> 此处与黑格尔“理性的狡计”形成对照：黑格尔让历史通过激情实现理性，韦伯则把理性化理解为手段—目的计算对行动领域的渗透。两者的共同点是理性并非个体意图的直接产物，差异在于前者是形而上学目的论，后者是制度化过程。参见S001第2页。

**反例**：

> 这和黑格尔的思想有很大关系，体现了深刻的理论张力。

问题：没有指出具体文本、没有说明关系类型、没有解释作用。

**检查**：

- 是否点名具体文本或段落。
- 是否说明关系类型（承袭/对照/反讽/发展）。
- 是否说明这一关系对理解本段的作用。

## 通用禁令

- 不用“众所周知”“学界一般认为”“不难发现”代替来源。
- 不把推断写成事实；不确定就写“待核”。
- 不替作者下“作者其实想说”的定性结论。
- 一条注只解决一个疑问；不把三条注塞进一条。
```

- [ ] **Step 5: 写 style-template.md**

创建 `examples/skills/book-annotation/references/style-template.md`：

```markdown
# 文风宪章模板

把本文件复制到书稿的 `00_meta/style.md`，按你的实际写法改写。写“禁令”比写“要学术”有效。

## 声音

- 人称：除“按”之外不用第一人称。
- 语气：陈述，不推销；不下“深刻”“伟大”这类评价。
- 注文与正文分工：正文负责论证，注文负责证据、限定、异说、出处。

## 句式禁令

- 禁“值得注意的是”“不难发现”“综上所述”“深刻揭示”“内在张力”“建构了……体系”。
- 禁无主语的判断句，例如“由此可见，理性化是必然的。”
- 禁三段排比凑气势。
- 一段只做一件事；超过 3 个分句就拆。

## 引注格式

- 直引：中文引号，页码用 `p.`；转述标“参见”。
- 同一文献第二次出现用简称，首次给全称。
- 版本、编订者、卷次写在首次引用处。

## 范文

### 范文一（释义）

> 此处“理性化”尚未成为韦伯的固定术语，指的是行动朝向可计算性与手段—目的秩序的过程；它与日常语言中宽泛的“合理化”不同。参见《经济与社会》开篇对行为类型的界定。

### 范文二（考据）

> 韦伯于1920年去世，因此《经济与社会》的最终形态由玛丽安妮·韦伯整理出版，并非作者生前定稿。此处引文若涉及全书结构，应区分手稿写作年代与编订版本。参见S001第1页。

### 范文三（互文）

> 此处与黑格尔“理性的狡计”形成对照：黑格尔让历史通过激情实现理性，韦伯则把理性化理解为手段—目的计算对行动领域的渗透。参见S001第2页。

## 修改记录

- 2026-12-12：初版。
```

- [ ] **Step 6: 运行校验器与测试**

Run: `python scripts/check-book-annotation.py validate-skill examples/skills/book-annotation`
Expected: `skill ok`

Run: `python scripts/tests/test_check_book_annotation.py -v`
Expected: 5 tests PASS.

- [ ] **Step 7: 提交**

```bash
git add -- scripts/check-book-annotation.py scripts/tests/test_check_book_annotation.py examples/skills/book-annotation/references/note-types.md examples/skills/book-annotation/references/style-template.md
git commit -m "docs(skill): add annotation note templates and style guide"
```

---

## Task 3: 书稿夹具与注释检查器

**Files:**
- Create: `tests/fixtures/book-annotation/00_meta/style.md`
- Create: `tests/fixtures/book-annotation/00_meta/note-types.md`
- Create: `tests/fixtures/book-annotation/00_meta/notes-examples/01.md`
- Create: `tests/fixtures/book-annotation/10_sources/txt/S001.txt`
- Create: `tests/fixtures/book-annotation/30_draft/ch01/01-1.md`
- Create: `tests/fixtures/book-annotation/40_notes/ch01-001.md`
- Create: `tests/fixtures/book-annotation/40_notes/ch01-002.md`
- Create: `tests/fixtures/book-annotation/40_notes/ch01-003.md`
- Modify: `scripts/check-book-annotation.py`
- Modify: `scripts/tests/test_check_book_annotation.py`

**Interfaces:**
- Produces: CLI `python scripts/check-book-annotation.py check-book <book-root>`，退出码 0/1。
- Produces: `check_book(root: Path) -> list[str]`。
- Consumes: `parse_frontmatter` from Task 1.

- [ ] **Step 1: 写夹具文件**

`tests/fixtures/book-annotation/00_meta/style.md`：

```markdown
# 文风

- 禁“值得注意的是”“综上所述”。
- 注文先结论后依据。
```

`tests/fixtures/book-annotation/00_meta/note-types.md`：

```markdown
# 类型

释义 60–120 字；考据 120–250 字；互文 80–150 字。
```

`tests/fixtures/book-annotation/00_meta/notes-examples/01.md`：

```markdown
# 示例

> 此处“理性化”尚未成为韦伯的固定术语。参见S001第1页。
```

`tests/fixtures/book-annotation/10_sources/txt/S001.txt`：

```text
[[p.1]]
理性化在这里还不是一个完成的概念。韦伯在《经济与社会》中开始使用这一术语。
[[p.2]]
黑格尔所谓“理性的狡计”指的是历史通过个体的激情实现自身。
```

`tests/fixtures/book-annotation/30_draft/ch01/01-1.md`：

```markdown
# 第一章

理性化在这里还不是一个完成的概念[^ch01-001]。

韦伯在《经济与社会》中开始使用这一术语[^ch01-003]。

黑格尔所谓“理性的狡计”提示我们，历史并非由意图直接推动[^ch01-002]。
```

`tests/fixtures/book-annotation/40_notes/ch01-001.md`：

```markdown
---
id: ch01-001
type: 释义
anchor: "理性化在这里还不是一个完成的概念"
status: draft
created: 2026-12-12
sources:
  - source_id: S001
    locator: p.1
    quote: "理性化在这里还不是一个完成的概念"
    mode: direct
---

此处“理性化”尚未成为韦伯的固定术语，指的是行动朝向可计算性与手段—目的秩序的过程；它与日常语言中宽泛的“合理化”不同。参见《经济与社会》开篇对行为类型的界定。
```

`tests/fixtures/book-annotation/40_notes/ch01-002.md`：

```markdown
---
id: ch01-002
type: 互文
anchor: "黑格尔所谓“理性的狡计”"
status: draft
created: 2026-12-12
sources:
  - source_id: S001
    locator: p.2
    quote: "黑格尔所谓“理性的狡计”"
    mode: direct
---

此处与黑格尔“理性的狡计”形成对照：黑格尔让历史通过激情实现理性，韦伯则把理性化理解为手段—目的计算对行动领域的渗透。两者的共同点是理性并非个体意图的直接产物，差异在于前者是形而上学目的论，后者是制度化过程。参见S001第2页。
```

`tests/fixtures/book-annotation/40_notes/ch01-003.md`：

```markdown
---
id: ch01-003
type: 考据
anchor: "韦伯在《经济与社会》中开始使用这一术语"
status: draft
created: 2026-12-12
sources:
  - source_id: S001
    locator: p.1
    quote: "韦伯在《经济与社会》中开始使用这一术语"
    mode: direct
---

韦伯于1920年去世，因此《经济与社会》的最终形态由玛丽安妮·韦伯整理出版，并非作者生前定稿。此处引文若涉及全书结构，应区分手稿写作年代与编订版本；早期手稿与后期编订的章节次序并不完全一致，引用时应标明版次与页码，避免把编订者的安排当成韦伯本人的最终意图。参见S001第1页。
```

- [ ] **Step 2: 加失败测试**

在测试文件中追加：

```python
FIXTURE = ROOT / "tests" / "fixtures" / "book-annotation"


class CheckBookTests(unittest.TestCase):
    def copy_fixture(self, tmp: str) -> Path:
        target = Path(tmp) / "book"
        shutil.copytree(FIXTURE, target)
        return target

    def test_valid_fixture_passes(self) -> None:
        result = run("check-book", str(FIXTURE))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("book ok", result.stdout)

    def test_missing_note_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            book = self.copy_fixture(tmp)
            (book / "40_notes" / "ch01-002.md").unlink()
            result = run("check-book", str(book))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("missing note", result.stdout)

    def test_orphan_note_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            book = self.copy_fixture(tmp)
            source = (book / "40_notes" / "ch01-001.md").read_text(encoding="utf-8")
            (book / "40_notes" / "ch01-099.md").write_text(
                source.replace("ch01-001", "ch01-099"), encoding="utf-8"
            )
            result = run("check-book", str(book))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("orphan note", result.stdout)

    def test_direct_quote_mismatch_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            book = self.copy_fixture(tmp)
            path = book / "40_notes" / "ch01-001.md"
            text = path.read_text(encoding="utf-8").replace(
                '    quote: "理性化在这里还不是一个完成的概念"',
                '    quote: "不存在的引文"',
            )
            path.write_text(text, encoding="utf-8")
            result = run("check-book", str(book))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("direct quote not found", result.stdout)

    def test_too_long_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            book = self.copy_fixture(tmp)
            path = book / "40_notes" / "ch01-001.md"
            path.write_text(
                path.read_text(encoding="utf-8") + "延伸" * 80,
                encoding="utf-8",
            )
            result = run("check-book", str(book))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("length", result.stdout)

    def test_duplicate_id_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            book = self.copy_fixture(tmp)
            source = (book / "40_notes" / "ch01-001.md").read_text(encoding="utf-8")
            (book / "40_notes" / "ch01-001-copy.md").write_text(source, encoding="utf-8")
            result = run("check-book", str(book))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("duplicate id", result.stdout)
```

- [ ] **Step 3: 运行，确认失败**

Run: `python scripts/tests/test_check_book_annotation.py -v`
Expected: 新增 6 项 FAIL，`invalid choice: 'check-book'`。

- [ ] **Step 4: 实现 `check-book`**

在 `scripts/check-book-annotation.py` 中加入常量：

```python
TYPE_LIMITS = {"释义": (60, 120), "考据": (120, 250), "互文": (80, 150)}
ID_RE = re.compile(r"^ch\d{2}-\d{3}$")
```

在 `validate_skill` 之后加入：

```python
def check_book(root: Path) -> list[str]:
    errors: list[str] = []
    notes_dir = root / "40_notes"
    draft_dir = root / "30_draft"
    source_dir = root / "10_sources" / "txt"

    notes: dict[str, tuple[dict[str, object], str, Path]] = {}
    for path in sorted(notes_dir.glob("*.md")):
        try:
            data, body = parse_frontmatter(path.read_text(encoding="utf-8"))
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
        notes[note_id] = (data, body, path)

    manuscript = ""
    refs: set[str] = set()
    for path in sorted(draft_dir.rglob("*.md")):
        text = normalize(path.read_text(encoding="utf-8"))
        manuscript += text + "\n"
        refs.update(re.findall(r"\[\^([^\]]+)\]", text))

    for note_id in sorted(set(notes) - refs):
        errors.append(f"orphan note {note_id}")
    for note_id in sorted(refs - set(notes)):
        errors.append(f"missing note {note_id}")

    for note_id, (data, body, path) in notes.items():
        note_type = str(data.get("type", ""))
        if note_type not in TYPE_LIMITS:
            errors.append(f"{note_id}: unknown type {note_type}")
        else:
            length = len(re.sub(r"\s+", "", body))
            low, high = TYPE_LIMITS[note_type]
            if not (low <= length <= high):
                errors.append(f"{note_id}: length {length} outside {low}-{high}")

        anchor = str(data.get("anchor", ""))
        if not anchor:
            errors.append(f"{note_id}: missing anchor")
        elif anchor not in manuscript:
            errors.append(f"{note_id}: anchor not found in manuscript")

        status = str(data.get("status", ""))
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
            if source.get("mode") == "direct":
                source_id = str(source.get("source_id", ""))
                source_path = source_dir / f"{source_id}.txt"
                if not source_path.exists():
                    errors.append(f"{note_id}: missing source file {source_id}.txt")
                elif str(source.get("quote", "")) not in normalize(
                    source_path.read_text(encoding="utf-8")
                ):
                    errors.append(f"{note_id}: direct quote not found")
    return errors
```

在 `main` 中注册子命令：

```python
    book = sub.add_parser("check-book")
    book.add_argument("book_root")
```

并加入分支：

```python
    if args.command == "check-book":
        errors = check_book(Path(args.book_root))
        if errors:
            for error in errors:
                print(error)
            return 1
        print("book ok")
        return 0
```

- [ ] **Step 5: 运行测试，确认通过**

Run: `python scripts/tests/test_check_book_annotation.py -v`
Expected: 11 tests PASS。

Run: `python scripts/check-book-annotation.py check-book tests/fixtures/book-annotation`
Expected: `book ok`

- [ ] **Step 6: 提交**

```bash
git add -- scripts/check-book-annotation.py scripts/tests/test_check_book_annotation.py tests/fixtures/book-annotation
git commit -m "test(skill): add book annotation fixture and layout checker"
```

---

## Task 4: 第一章 Dogfooding

**Files:**
- Create: `docs/plans/v0.28.1/dogfooding.md`

**Interfaces:**
- Consumes: `book-annotation` skill、`check-book-annotation.py`。
- Produces: 10 条真实注文与指标记录；无书稿/服务时记录 `BLOCKED`。

- [ ] **Step 1: 写记录模板**

创建 `docs/plans/v0.28.1/dogfooding.md`：

```markdown
# v0.28.1 注释助手 Dogfooding

## 环境

- 日期：
- 书稿目录：
- 服务/模型：
- 知识库 backend：
- skill 安装位置：

## 第一章 10 条注

| # | 锚点 | 类型 | 注文件 | 证据数 | 直引匹配 | 采用情况 | 耗时 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | | | | | | | |
| 2 | | | | | | | |
| 3 | | | | | | | |
| 4 | | | | | | | |
| 5 | | | | | | | |
| 6 | | | | | | | |
| 7 | | | | | | | |
| 8 | | | | | | | |
| 9 | | | | | | | |
| 10 | | | | | | | |

## 汇总

| 指标 | 目标 | 实际 |
| --- | --- | --- |
| 落盘注至少有 source 或显式 needs-check | 100% | |
| 直引逐字匹配 | 100% | |
| needs-check 比例 | 记录 | |
| 平均耗时 | 记录 | |
| 直接采用或小改后采用 | ≥60% | |
| 重复/错位/孤儿注 | 0 | |

## 结论

- [ ] PASS
- [ ] BLOCKED（原因：）
- [ ] FAIL（原因：）
```

- [ ] **Step 2: 准备真实书稿工作区**

在用户提供的书稿目录（没有就用临时目录并记 `BLOCKED`）执行：

```text
book/
├─ 00_meta/style.md
├─ 00_meta/note-types.md
├─ 00_meta/notes-examples/
├─ 10_sources/txt/
├─ 30_draft/ch01/
├─ 40_notes/
└─ skills/book-annotation/
```

复制 skill：

```powershell
Copy-Item -Recurse examples\skills\book-annotation <book>\skills\book-annotation
```

配置知识库（若使用）：

```toml
backend_id = "book-sources"
display_name = "书稿文献"
adapter_kind = "filesystem"
root = "10_sources/txt"
enabled = true
required = false
prompt_retrieval = "automatic"
allow_network = false
allow_local_process = false
credential_refs = []
```

保存为 `<book>/.zen-agent/knowledge/book-sources.toml`，重启服务。

- [ ] **Step 3: 生成 10 条注**

在书稿目录启动 `zen`，执行：

```text
/skill book-annotation
为 [[注:<标签>]] 写一条 <释义|考据|互文> 注
```

每条：核对证据表 → 选稿或要求改写 → 确认落盘。首次 `fs.write`/`fs.edit` 各选一次 `Session`。

- [ ] **Step 4: 运行检查并记录**

```powershell
python scripts\check-book-annotation.py check-book <book>
```

Expected: `book ok`；若有错误，修复后重跑，并把错误与修复写进记录。

把 10 条注的指标填入 `docs/plans/v0.28.1/dogfooding.md`。没有真实书稿或服务时：

- 在“结论”勾选 `BLOCKED`；
- 写明缺什么（书稿目录/服务/知识库/模型）；
- 不填造指标。

- [ ] **Step 5: 提交**

```bash
git add -- docs/plans/v0.28.1/dogfooding.md
git commit -m "docs: record v0.28.1 book annotation dogfooding"
```

---

## Task 5: 操作指南与验收记录

**Files:**
- Create: `docs/operations/2026-12-12-book-annotation-guide.md`
- Create: `docs/plans/v0.28.1/validation.md`

**Interfaces:**
- Consumes: Task 1–4 的 skill、检查器、夹具、dogfooding 记录。
- Produces: 安装/使用/失败处理/验收结论。

- [ ] **Step 1: 写操作指南**

创建 `docs/operations/2026-12-12-book-annotation-guide.md`：

````markdown
# 书稿注释助手操作指南（v0.28.1）

## 安装

1. 复制 `examples/skills/book-annotation/` 到书稿的 `skills/book-annotation/`。
2. 或运行 `zen skill catalog create book-annotation --description "社科书稿注释写作助手" --category writing` 后再补内容。
3. 用 `zen skill catalog check book-annotation --json` 校验。

## 书稿目录

```text
00_meta/{style.md,note-types.md,notes-examples/}
10_sources/txt/
30_draft/
40_notes/
skills/book-annotation/
```

## 使用

1. 正文写 `[[注:短标签]]`。
2. `/skill book-annotation`。
3. 说“为 [[注:标签]] 写一条考据注”。
4. 先看证据表，再选 A/B/C 稿。
5. 确认后 skill 写 `40_notes/<id>.md` 并把占位符替换为 `[^id]`。

## 首次审批

`fs.write`、`fs.edit` 各自首次会弹一次审批；选 `Session` 后该工具本会话复用。不要用 `approval.enabled=false` 当免审开关。

## 失败处理

| 情况 | 行为 |
| --- | --- |
| 无证据 | 输出 needs-check 骨架，不写正文 |
| 直引不匹配 | 降级或标待核，不改引文 |
| 占位符缺失/不唯一 | 停止落盘，列出候选 |
| 重复注 | 提示已有 id |
| 知识库不可用 | 退回 fs.grep/fs.read |

## 检查

```powershell
python scripts/check-book-annotation.py check-book <book>
python scripts/check-book-annotation.py validate-skill <book>/skills/book-annotation
```

## 版本边界

v0.28.1 只交付 skill 与检查器，不改 Rust、不做导出、不做 PDF/Word 批注。
````

- [ ] **Step 2: 写验收记录**

创建 `docs/plans/v0.28.1/validation.md`：

```markdown
# v0.28.1 注释助手验收

## 产物

- skill：`examples/skills/book-annotation/`
- 检查器：`scripts/check-book-annotation.py`
- 夹具：`tests/fixtures/book-annotation/`
- 指南：`docs/operations/2026-12-12-book-annotation-guide.md`
- Dogfooding：`docs/plans/v0.28.1/dogfooding.md`

## 命令与结果

| 命令 | 退出码 | 结果 |
| --- | --- | --- |
| `python scripts/check-book-annotation.py validate-skill examples/skills/book-annotation` | | |
| `python scripts/check-book-annotation.py check-book tests/fixtures/book-annotation` | | |
| `python scripts/tests/test_check_book_annotation.py -v` | | |
| `zen skill catalog check book-annotation --json` | | 服务不可用则记 BLOCKED |
| `zen skill catalog dry-run book-annotation --prompt "为 [[注:示例]] 写一条释义注" --json` | | 服务不可用则记 BLOCKED |

## 放行决定

- [ ] PASS：skill、检查器、夹具、指南全部通过。
- [ ] PARTIAL：skill/夹具通过，真实服务或 dogfooding BLOCKED。
- [ ] BLOCKED：缺少服务/书稿/依赖。

## 备注

- 不改 Cargo 版本、不推送、不打标签。
- 真实书稿结果见 `dogfooding.md`。
```

- [ ] **Step 3: 运行全部检查**

```powershell
python scripts/check-book-annotation.py validate-skill examples/skills/book-annotation
python scripts/check-book-annotation.py check-book tests/fixtures/book-annotation
python scripts/tests/test_check_book_annotation.py -v
git diff --check
```

Expected: 前三条退出码 0；`git diff --check` 无输出。

- [ ] **Step 4: 填写验收结果**

把实际退出码与结果填入 `validation.md`；`zen skill catalog` 两条无法运行时记 `BLOCKED`，不伪造。

- [ ] **Step 5: 提交**

```bash
git add -- docs/operations/2026-12-12-book-annotation-guide.md docs/plans/v0.28.1/validation.md
git commit -m "docs: add v0.28.1 annotation guide and validation record"
```

---

## Self-Review

**Spec coverage:**

- 注释写作助手、Markdown、聊天优先 skill：Task 1 + Task 5。
- 三类注、三稿/批量稿、证据表：Task 1 + Task 2。
- 一条注一个 `.md`、`[[注:...]]`、`[^id]`：Task 1 + Task 3。
- 直引逐字、locator、待核、不编造：Task 1 + Task 3。
- 失败处理：Task 1 + Task 5。
- 验收夹具与 dogfooding：Task 3 + Task 4。
- 范围外（导出、PDF、原生工具）：Task 5 文档明确。

**Placeholder scan:**

- 计划中的 `[[注:<标签>]]` 是操作步骤里的占位写法，执行时由用户替换；不是计划缺口。
- Dogfooding 表格留空是记录模板，执行时填真实数据或 BLOCKED。

**Type consistency:**

- `validate-skill`、`check-book`、`validate_skill`、`check_book` 命名在脚本、测试、文档中一致。
- 注文件字段 `id/type/anchor/status/created/sources` 在 SKILL.md、note-types.md、夹具、检查器中一致。
- `TYPE_LIMITS` 与 note-types.md 的 60–120/120–250/80–150 一致。
