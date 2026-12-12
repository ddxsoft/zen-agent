---
name: book-export
description: 把 Markdown 书稿与 40_notes sidecar 导出为带 Word 原生脚注的 .docx。用于“导出 Word / 生成 docx / 交稿 / 排版”。
version: 0.1.0
category: writing
tags:
  - export
  - docx
  - book
---

# Book Export

## When to use

- 用户要求把书稿导出为 Word / `.docx`。
- 用户说“交稿”“排版”“生成 Word”。
- 书稿已按 `30_draft/` + `40_notes/` 组织。

## Before running

1. 确认书稿根目录有 `30_draft/` 与 `40_notes/`。
2. 确认 `00_meta/export.json` 可选存在；不存在则用默认版式。
3. 确认 `docx` 依赖可用：已安装 docx skill，或设置 `ZEN_DOCX_MODULE`。

## Run

```text
node <skill>/scripts/export-book.mjs --book <book> [--out <path>] [--config <path>] [--force]
```

`<skill>` 是已安装的 `book-export` skill 目录（脚本位于该目录的 `scripts/` 下）。本仓库内的具体路径为 `examples/skills/book-export`。

- 默认输出 `<book>/60_export/book.docx`。
- 已存在且没有 `--force` 时不覆盖。
- 首次运行会触发一次 `native.shell.run` 审批；这是现有监督模式边界。
- 退出码：`0` 成功；`1` 导出/校验失败；`2` 用法错误（缺少 `--book`、未知参数）。
- 成功时 stdout 先逐行输出 `warning: ...`，再输出四行汇总：
  `exported:`（输出路径）、`chapters:`（H1 数）、`footnotes:`（被正文引用的脚注数，不包含未被引用的注文件）、`warnings:`（warning 数）。
- 失败时 stderr 输出 `error: <code>: <message>`，可能带 `(文件:行号)`；不打印栈。
- 显式 `--config` 指向不存在的文件报 `config_missing`；默认 `00_meta/export.json` 缺失则静默用默认值。

## After running

1. 报告退出码，以及输出路径、章节数、被引用的脚注数、warning 数。
2. 有错误逐条展示（按 `error:` 行，包含错误码），不自动重试、不补写注文。
3. 提醒用户用 Word 打开检查：
   - A4、页边距、宋体/黑体；
   - 脚注在页面底部，编号连续；
   - H1 前分页；
   - 引用块缩进；
   - 正文没有残留 `[^`。

## Do not

- 不修改正文或 `40_notes/`。
- 不补写缺失的注。
- 不自动安装 `docx`。
- 不自动转 PDF。
- 不在未确认时覆盖已有输出。
- 不把列表、`_斜体_`、行内代码、删除线、引用式链接、缺空格标题等无法正确渲染的写法静默降级为普通文本；这些必须报错并让作者改写。
