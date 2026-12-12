# 书稿导出操作指南（v0.28.2）

## 依赖

- Node 22。
- `docx` 依赖：已安装 docx skill，或设置 `ZEN_DOCX_MODULE` 指向 `node_modules/docx`。
- 不需要 Pandoc、LibreOffice、Word 即可生成文件；视觉检查需要 Word。

## 目录

```text
book/
├─ 00_meta/export.json       可选
├─ 30_draft/**/*.md
├─ 40_notes/<id>.md
└─ 60_export/book.docx       默认输出
```

`30_draft/` 下以 `.` 或 `_` 开头的文件/目录会被跳过，`60_export` 目录本身也会被跳过。
文件按相对路径的字典序处理，脚注编号按 `30_draft/` 中的首次出现顺序生成从 1 开始的连续编号。

## 配置

见 `references/export-config.md`。不写 `export.json` 时使用默认版式。

默认路径 `<book>/00_meta/export.json` 缺失时静默使用默认值；用 `--config <path>` 显式指定时，文件必须存在，否则报 `config_missing` 并以退出码 1 结束。

## 导出

```powershell
node <skill>/scripts/export-book.mjs --book <book> [--out <path>] [--config <path>] [--force]
```

- `<skill>` 是已安装的 `book-export` skill 目录（脚本位于该目录的 `scripts/` 下）。在本仓库内，具体路径为 `examples/skills/book-export/scripts/export-book.mjs`，例如：

```powershell
node examples/skills/book-export/scripts/export-book.mjs --book <book> [--out <path>] [--config <path>] [--force]
```

- 默认输出 `<book>/60_export/book.docx`。
- 已存在且没有 `--force` 时不覆盖：stderr 打印 `error: output exists: <path>`，退出码 1。
- 首次运行会触发一次 `native.shell.run` 审批。

### 实际输出格式

成功运行（以夹具 `tests/fixtures/book-export` 导出到临时路径为例）：

```text
warning: unreferenced note ch02-999 at 40_notes/ch02-999.md
exported: C:\Users\...\book.docx
chapters: 2
footnotes: 4
warnings: 1
```

- 所有 `warning: ...` 行都写到 **stdout**，且先于汇总输出。
- 汇总固定为四行：`exported:`、`chapters:`、`footnotes:`、`warnings:`。
- `chapters:` 统计 H1 数，`footnotes:` 统计被引用的脚注数（不是 `40_notes/` 中的文件总数）。

失败运行：

```text
error: config_missing: 配置文件不存在：C:\Users\...\nope.json
```

```text
error: config_invalid: unknown field "bogus"; invalid value for "config.lineSpacing": expected a number between 1 and 3
```

- 错误行写到 **stderr**，格式为 `error: <错误码>: <说明>`，部分错误附带 `(文件:行号)`。
- 书稿级错误一次性全部列出，然后退出 1；不写半成品。

### 退出码

| 退出码 | 含义 |
| --- | --- |
| 0 | 成功 |
| 1 | 导出或校验失败（书稿/配置/依赖/输出问题） |
| 2 | 用法错误（缺少 `--book`、未知或不合法参数） |

用法错误时先打印 `usage:` 行，再以退出码 2 结束。

## 失败处理

| 情况 | 行为 |
| --- | --- |
| 缺注且无内联定义 | 退出 1，`missing_note`，列出 id 与位置 |
| 同一 id 多处引用 | 退出 1，`duplicate_reference`，列出位置 |
| 注文为空 | 退出 1，`empty_note` |
| 同文件中重复的内联注定义 | 退出 1，`duplicate_inline_definition` |
| 脚注引用语法错误 | 退出 1，`invalid_footnote_reference` |
| 内联注定义为空 | 退出 1，`empty_footnote_definition`，列出 id 与位置 |
| 正文文件以 frontmatter 开头 | 退出 1，`frontmatter`，列出文件:行号 |
| 标题里出现脚注引用 | 退出 1，`footnote_in_heading`，列出文件:行号 |
| 四级及更深标题 | 退出 1，`unsupported_heading_level`，列出文件:行号与层级 |
| 注文体内出现标题 | 退出 1，`unsupported_heading`，列出文件:行号 |
| 注文体内出现引用块 | 退出 1，`unsupported_blockquote`，列出文件:行号 |
| 表格/图片/链接/代码块/HTML/分隔线 | 退出 1，`unsupported_*`，列出文件:行号 |
| 列表标记（`-`/`*`/`+`/`1.`/`1)`） | 退出 1，`unsupported_list`，列出文件:行号 |
| 行内代码（反引号） | 退出 1，`unsupported_inline_code`，列出文件:行号 |
| `_斜体_` | 退出 1，`unsupported_underscore_emphasis`，列出文件:行号 |
| `~~删除线~~` | 退出 1，`unsupported_strikethrough`，列出文件:行号 |
| 引用式链接 `[文][ref]` | 退出 1，`unsupported_reference_link`，列出文件:行号 |
| 缺空格的标题 `#标题` | 退出 1，`unsupported_heading_form`，列出文件:行号 |
| 空章节文件 | warning `empty chapter <path>`，不阻断 |
| 嵌套强调 | 退出 1，`unsupported_nested_emphasis` |
| 配置未知字段/越界 | 退出 1，`config_invalid`，列出全部字段问题 |
| 显式 `--config` 文件不存在 | 退出 1，`config_missing` |
| 配置文件不可读/非对象 | 退出 1，`config_invalid` |
| 找不到 docx/jszip | 退出 1，`dependency_missing`，给出 `ZEN_DOCX_MODULE` 指引 |
| docx/jszip 模块结构不对 | 退出 1，`dependency_invalid` |
| 输出写入失败 | 退出 1，`output_write`；消息含 `mkdir`/`write`/`rename` 阶段与实际失败路径，不打印栈 |
| `30_draft/` 无 Markdown | 退出 1，`no_markdown` |
| 生成后 ZIP/XML 校验失败 | 退出 1，`validate: ...` |
| 输出已存在 | 拒绝；加 `--force` 覆盖 |

用户可能看到的错误码：`missing_note`、`duplicate_reference`、`empty_note`、`duplicate_inline_definition`、`invalid_footnote_reference`、`empty_footnote_definition`、`footnote_in_heading`、`frontmatter`、`unsupported_heading_level`、`unsupported_heading`、`unsupported_heading_form`、`unsupported_blockquote`、`unsupported_table`、`unsupported_image`、`unsupported_link`、`unsupported_code_fence`、`unsupported_html`、`unsupported_thematic_break`、`unsupported_list`、`unsupported_inline_code`、`unsupported_underscore_emphasis`、`unsupported_strikethrough`、`unsupported_reference_link`、`unsupported_nested_emphasis`、`invalid_config`、`config_invalid`、`config_missing`、`dependency_missing`、`dependency_invalid`、`output_write`。

## Word 检查清单

- A4、页边距符合配置。
- 正文宋体、标题黑体（或配置字体）。
- 脚注在页面底部，编号连续。
- H1 前分页。
- 引用块有缩进。
- 正文没有残留 `[^`。

CLI 自带的 ZIP/XML 校验只在结构层面检查（`document.xml`/`footnotes.xml` 存在、脚注引用与脚注 id 数量一致、标题文本落盘、无 `[^` 残留），不证明 Word 中的实际排版，因此仍需人工在 Word 中确认上表。

## 版本边界

v0.28.2 只做正文 + 脚注；不做标题页、TOC、页码、PDF、表格、图片、链接、代码块。列表、`_斜体_`、行内代码、删除线、引用式链接、缺空格标题等无法正确渲染的写法会**报错**，不会静默降级成普通文本。
