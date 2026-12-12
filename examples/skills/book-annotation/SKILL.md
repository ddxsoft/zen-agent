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
- 三稿是取舍不同，不是同义改写：
  - A 简洁：结论 + 一条关键依据。
  - B 展开：补异说、限定或第二证据。
  - C 保守：证据不足处标 `[待核]`。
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
3. 写 `40_notes/<id>.md`（frontmatter + 注文，格式见 `references/note-types.md`）。
4. 把 `[[注:标签]]` 替换为 `[^id]`。
5. 报告注文件、正文位置、证据数、未决项。
6. 同锚点同类型已有注时先提示已有 id，不静默新建。

## Batch

- 5–10 个锚点一轮；每条一稿。
- 用户说“展开第 N 条”时，只为该条出三稿。

## Do not

- 不写 PDF/Word 批注。
- 不维护中央 CSV。
- 不在未确认时插入正文。
- 不把推断写成事实。
- 不用“众所周知”“学界一般认为”代替来源。
