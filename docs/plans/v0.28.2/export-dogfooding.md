# v0.28.2 导出 Dogfooding

## 环境

- 日期：2026-12-13
- 夹具：`tests/fixtures/book-export`
- 真实书稿：无（本次环境没有可用书稿）
- Word：不可用（本次环境没有 Word）

## 夹具导出

- 命令：`node examples/skills/book-export/scripts/export-book.mjs --book tests/fixtures/book-export --out <temp>/book.docx --force`
- 退出码：0
- `exported:`：`<temp>/book.docx`
- `chapters:`：2
- `footnotes:`：4
- ZIP 校验：PASS

实际 stdout（stderr 为空；`<temp>` 为 `%TEMP%/book-export-fixture-t7`）：

```text
warning: unreferenced note ch02-999 at 40_notes/ch02-999.md
exported: <temp>/book.docx
chapters: 2
footnotes: 4
warnings: 1
```

- 产物大小 9480 字节。
- CLI 内置 ZIP/XML 校验通过（否则会打印 `error: validate: ...` 并退出 1）。
- `warnings: 1` 来自夹具中故意留下的未被引用注 `ch02-999`；warning 输出到 stdout，不影响退出码。
- 结果与预期一致：`exported:`、`chapters: 2`、`footnotes: 4`、退出 0。

## 真实书稿检查

| 项 | 结果 |
| --- | --- |
| A4 / 页边距 | — |
| 字体 | — |
| 页底脚注、编号连续 | — |
| H1 分页 | — |
| 引用块缩进 | — |
| 无残留 `[^` | — |

上表全部为 `—`：本次环境既无真实书稿，也无 Word，无法执行视觉检查。
其中“无残留 `[^`”在夹具路径上已由 CLI 的 ZIP/XML 校验覆盖（`document.xml` 不含字面量 `[^`），但真实书稿上的同项检查仍未执行。

## 结论

- [ ] PASS
- [ ] PARTIAL
- [x] BLOCKED（原因：无真实书稿 / 无 Word）
