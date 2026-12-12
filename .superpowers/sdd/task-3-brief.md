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


