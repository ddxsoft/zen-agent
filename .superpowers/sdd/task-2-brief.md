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


