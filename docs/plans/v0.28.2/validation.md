# v0.28.2 书稿导出验收

## 产物

- skill：`examples/skills/book-export/`
- 探针：`scripts/probe-export-docx.mjs`
- 测试：`scripts/tests/export-book.test.mjs`
- 夹具：`tests/fixtures/book-export/`
- 指南：`docs/operations/2026-12-13-book-export-guide.md`
- Dogfooding：`docs/plans/v0.28.2/export-dogfooding.md`

## 命令与结果

| 命令 | 退出码 | 结果 |
| --- | --- | --- |
| `node --test scripts/tests/export-book.test.mjs` | 0 | PASS：`tests 46`、`pass 46`、`fail 0`（修复后复跑，结果不变） |
| `node scripts/probe-export-docx.mjs` | 0 | PASS：`PROBE_OK`，`footnotes=2`，`bytes=8592` |
| `node examples/skills/book-export/scripts/export-book.mjs --book tests/fixtures/book-export --out <temp>/book.docx --force` | 0 | PASS：`chapters: 2`、`footnotes: 4`、`warnings: 1`，ZIP 校验通过（修复后复跑，结果不变） |
| `zen skill catalog check book-export --json` | 4 | BLOCKED：`{"ok":false,"error":{"category":"service_unreachable","code":"UNAVAILABLE","message":"RPC failed (UNAVAILABLE): tcp connect error"}}` |
| `git diff --check` | 2 | 只列既存 scratch 告警（见备注） |

## 提交

| 提交 | 内容 |
| --- | --- |
| `bfa27fae` | `docs(export): add book export skill guide and validation` — 新增 5 个文档 |
| `f01e7652` | `fix(export): correct skill run path and document common error codes` — 评审修复（本次） |

`f01e7652` 修复内容：SKILL 与指南的运行命令改为 skill 相对路径 `node <skill>/scripts/export-book.mjs`（指南补注本仓库具体路径 `examples/skills/book-export/scripts/export-book.mjs`）；`footnotes:` 明确为“被正文引用的脚注数，不包含未被引用的注文件”；失败表与错误码表补充 `footnote_in_heading`、`frontmatter`、`unsupported_heading_level`、`unsupported_heading`、`unsupported_blockquote`（`empty_footnote_definition` 原已存在，补上 id/位置说明）；配置参考行距范围改为与代码错误信息一致的 `between 1 and 3`。

修复仅涉及文档，未改动代码、测试或夹具。

### 命令输出摘要

`node --test scripts/tests/export-book.test.mjs`：

```text
1..46
# tests 46
# suites 0
# pass 46
# fail 0
# cancelled 0
# skipped 0
# todo 0
```

`node scripts/probe-export-docx.mjs`：

```text
PROBE_OK
docx=E:\taiyi-soft\zen-agent\.zen-agent\skills\docx\node_modules\docx\dist\index.cjs
jszip=E:\taiyi-soft\zen-agent\.zen-agent\skills\docx\node_modules\jszip\lib\index.js
bytes=8592
footnotes=2
```

夹具导出（stdout）：

```text
warning: unreferenced note ch02-999 at 40_notes/ch02-999.md
exported: <temp>/book.docx
chapters: 2
footnotes: 4
warnings: 1
```

`zen skill catalog check book-export --json`：

```json
{"schema_version":1,"ok":false,"error":{"category":"service_unreachable","code":"UNAVAILABLE","message":"RPC failed (UNAVAILABLE): tcp connect error"}}
```

## Task 8 收口复跑

- 日期：2026-12-13
- 分支 / HEAD：`master` / `33ddfd5e`
- 环境：Windows，`node v22.15.1`（`C:\Program Files\nodejs\node.exe`），`zen` = `target\release\zen.exe`
- 复跑方式：只运行下列命令，不改动代码、测试、夹具；工作区仍保留既存 scratch 改动（未纳入本次提交）。

| # | 命令 | 退出码 | 一行结果 |
| --- | --- | --- | --- |
| 1 | `node --test scripts/tests/export-book.test.mjs` | 0 | `tests 46` / `pass 46` / `fail 0`；与 Task 7 记录一致 |
| 2 | `node scripts/probe-export-docx.mjs` | 0 | `PROBE_OK`、`footnotes=2`、`bytes=8596`（Task 7 记录为 `bytes=8592`，见备注） |
| 3 | `node examples\skills\book-export\scripts\export-book.mjs --book tests\fixtures\book-export --out $env:TEMP\book-export-final.docx --force` | 0 | `chapters: 2`、`footnotes: 4`、`warnings: 1`；产物 9479 字节，CLI 内置 ZIP/XML 校验未报错 |
| 4 | `git diff --check` | 2 | 只报既存 scratch 的空白/CRLF 告警，未报告 `docs/plans/v0.28.2/validation.md` 或导出产物 |
| 附 | `zen skill catalog check book-export --json` | 4 | 仍为 `service_unreachable` / `UNAVAILABLE` / `RPC failed (UNAVAILABLE): tcp connect error`（非命令清单内的第 5 条，见备注） |

命令 1 输出摘要：

```text
1..46
# tests 46
# suites 0
# pass 46
# fail 0
# cancelled 0
# skipped 0
# todo 0
```

命令 2 输出：

```text
PROBE_OK
docx=E:\taiyi-soft\zen-agent\.zen-agent\skills\docx\node_modules\docx\dist\index.cjs
jszip=E:\taiyi-soft\zen-agent\.zen-agent\skills\docx\node_modules\jszip\lib\index.js
bytes=8596
footnotes=2
```

命令 3 输出（stderr 为空）：

```text
warning: unreferenced note ch02-999 at 40_notes/ch02-999.md
exported: C:\Users\ddxso\AppData\Local\Temp\book-export-final.docx
chapters: 2
footnotes: 4
warnings: 1
```

命令 4 输出：`.superpowers/sdd/task-1..5-brief.md` 的 `new blank line at EOF`，以及若干 scratch 文件的 `LF will be replaced by CRLF` 提示；退出码 2 是本仓库既存状态，不在本次任务文件上产生告警。

`zen skill catalog check book-export --json` 输出：

```json
{"schema_version":1,"ok":false,"error":{"category":"service_unreachable","code":"UNAVAILABLE","message":"RPC failed (UNAVAILABLE): tcp connect error"}}
```

### Task 8 放行结论

- [ ] PASS
- [x] PARTIAL（与上文「放行决定」一致：静态检查全绿，真实书稿 / Word dogfooding 仍 BLOCKED）
- [ ] BLOCKED

BLOCKED 原因（引自 `docs/plans/v0.28.2/export-dogfooding.md`）：

> 真实书稿：无（本次环境没有可用书稿）
> Word：不可用（本次环境没有 Word）
> `- [x] BLOCKED（原因：无真实书稿 / 无 Word）`

即：本环境既无真实书稿也无 Word，视觉检查项（A4/页边距、字体、脚注位置与编号、H1 分页、引用块缩进、真实书稿上无残留 `[^`）全部未执行，因此不能升为 PASS。`zen skill catalog` 服务不可达同样是环境限制，不影响 skill 内容本身的结论。

### 后续项（本次未修改相关文件）

- `docs/superpowers/plans/2026-12-13-book-export-docx.md` 仍有 2 处过期运行路径 `node scripts/export-book.mjs --book <book> ...`（HEAD 版本第 1304、1406 行，分别是 SKILL.md 草稿与指南草稿的 Run/导出段落）；现在正确写法是 `node <skill>/scripts/export-book.mjs ...`（本仓库具体路径 `examples/skills/book-export/scripts/export-book.mjs`）。
- `docs/superpowers/specs/2026-12-13-book-export-docx-design.md` 的 `node <skill>/scripts/export-book.mjs ...`（第 177 行）写法正确，无需改动；但同文件第 298 行（§12 Skill 流程第 2 步）写的是 `node scripts/export-book.mjs --book <book> ...`，同样是过期的相对路径，建议与 plan 一并订正。

## 放行决定

- [ ] PASS：测试、探针、夹具导出、真实书稿 Word 检查全部通过。
- [x] PARTIAL：静态检查通过，真实书稿/Word dogfooding BLOCKED。
- [ ] BLOCKED：探针失败或缺少 docx 依赖。

## 备注

- 不改 Cargo 版本、不推送、不打标签。
- 真实书稿结果见 `export-dogfooding.md`。
- `git diff --check` 退出码 2，只报 `.superpowers/sdd/task-1..5-brief.md` 的「new blank line at EOF」及若干 scratch 文件的 CRLF 提示；这些文件是既存 scratch 改动，不属于本次 Task 7 交付，本次未修改也未提交它们。
- `zen skill catalog check` 失败原因是本地服务不可达（`service_unreachable` / `UNAVAILABLE`），不是 skill 内容有问题；服务恢复后应重跑该命令。SKILL.md 的 frontmatter 已按 `name`/`description`/`version`/`category`/`tags` 格式手写核对。
- 配置参考中所有默认值与范围已逐项对照 `build-docx.mjs` 的 `defaultConfig()` 与 `validateConfig()` 确认。
- Task 8 复跑中探针 `bytes` 从 `8592` 变为 `8596`（`docx` 依赖文件未变，少量差异来自 ZIP 中 `docProps`/时间戳类元数据），脚注数与总长度仍一致；不视为回归。
- 除夹具与探针外，还手工确认了 CLI 的错误路径：缺 `--book` → 退出 2；显式 `--config` 不存在 → `config_missing` 退出 1；输出已存在且无 `--force` → `error: output exists` 退出 1；输出写入失败 → `error: output_write: ...` 退出 1 且无栈；非法配置 → `config_invalid` 退出 1，多个问题以 `;` 拼接。
