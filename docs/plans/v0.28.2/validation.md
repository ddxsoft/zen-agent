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
| `git diff --check` | 2 | 只列既存未提交改动（含 scratch 与文档）的空白/CRLF 告警（见备注） |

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
- 分支 / HEAD：`master` / 起点 `33ddfd5e`（Task 8 记录提交 `b3c0b719` 之后按评审意见复跑一次）
- 环境：Windows，`node v22.15.1`（`C:\Program Files\nodejs\node.exe`），`zen` = `target\release\zen.exe`
- 复跑方式：只运行下列命令，不改动代码、测试、夹具；工作区仍保留既存未提交改动（含 scratch 与文档，未纳入本次提交）。
- 评审后复跑（第二次）：四条命令退出码与结论不变；探针 `bytes=8594`，夹具导出 9479 字节。字节数会随时间戳字符串浮动，不作为回归依据（见「备注」）。

| # | 命令 | 退出码 | 一行结果 |
| --- | --- | --- | --- |
| 1 | `node --test scripts/tests/export-book.test.mjs` | 0 | `tests 46` / `pass 46` / `fail 0`；两次复跑结果一致 |
| 2 | `node scripts/probe-export-docx.mjs` | 0 | `PROBE_OK`、`footnotes=2`、`bytes=8594`（本次观测值；该字节数非稳定指标，见「备注」） |
| 3 | `node examples\skills\book-export\scripts\export-book.mjs --book tests\fixtures\book-export --out $env:TEMP\book-export-final.docx --force` | 0 | `chapters: 2`、`footnotes: 4`、`warnings: 1`；产物 9479 字节（本次观测值），CLI 内置 ZIP/XML 校验未报错 |
| 4 | `git diff --check` | 2 | 只报既存未提交改动（含 scratch 与文档）的空白/CRLF 告警，未报告 `docs/plans/v0.28.2/validation.md` |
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
bytes=8594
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

命令 4 输出：`.superpowers/sdd/task-1..5-brief.md` 的 `new blank line at EOF`，以及既存未提交改动（含 scratch 与 `docs/operations/2026-12-12-personal-approval-trust-guide.md` 这类文档）的 `LF will be replaced by CRLF` 提示；退出码 2 是本仓库既存状态，不在本次任务文件上产生告警。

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

- 过期运行路径（按字符串检索定位，不引用行号；工作区可能有未提交改动使行号漂移）：在 `docs/superpowers/plans/2026-12-13-book-export-docx.md` 与 `docs/superpowers/specs/2026-12-13-book-export-docx-design.md` 中检索 `node scripts/export-book.mjs` 即可找到残留位置——plan 里出现在 Task 7 草图（`SKILL.md` 内容草稿的 Run 段）和指南草稿的导出段，design spec 里出现在 §12 Skill 流程第 2 步。
- 订正时的正确写法分两种场景：从已安装 skill 目录出发的可移植写法是 `node <skill>/scripts/export-book.mjs ...`；从本仓库根目录执行时必须用 `node examples/skills/book-export/scripts/export-book.mjs ...`（前者在仓库根目录不解析，后者就是本记录命令 3 所用的形式）。design spec §6 给出的 `node <skill>/scripts/export-book.mjs ...` 是可移植写法，本身正确，不需改动。`node scripts/export-book.mjs` 在两种场景下都无法解析到脚本，是真正的后续待订正项（本次未修改 plan 与 design spec 这两份文件）。

## 放行决定

- [ ] PASS：测试、探针、夹具导出、真实书稿 Word 检查全部通过。
- [x] PARTIAL：静态检查通过，真实书稿/Word dogfooding BLOCKED。
- [ ] BLOCKED：探针失败或缺少 docx 依赖。

## 备注

- 不改 Cargo 版本、不推送、不打标签。
- 真实书稿结果见 `export-dogfooding.md`。
- 后续跟进项：`docs/superpowers/plans/2026-12-13-book-export-docx.md`（plan Task 7 草图，Run 段与指南段）与 `docs/superpowers/specs/2026-12-13-book-export-docx-design.md`（design spec §12 Skill 流程第 2 步）里仍写着 `node scripts/export-book.mjs --book <book> ...`；该相对写法从仓库根目录无法解析到脚本，属过期运行路径，需要订正（本次未修改这两份文件，见上文「后续项」，按字符串检索定位，不引用行号）。
- 正确写法的准确表述：从已安装 skill 目录出发的可移植写法是 `node <skill>/scripts/export-book.mjs ...`；在本仓库根目录执行时它不解析，须写成完整仓库内路径 `node examples/skills/book-export/scripts/export-book.mjs ...`（本次命令 3 用的就是这一条）。
- `git diff --check` 退出码 2，报的是既存未提交改动（含 scratch 与文档，例如 `docs/operations/2026-12-12-personal-approval-trust-guide.md` 等）的「new blank line at EOF」与 CRLF 提示；它们不属于本次导出交付，本次未修改也未提交。
- `zen skill catalog check` 失败原因是本地服务不可达（`service_unreachable` / `UNAVAILABLE`），不是 skill 内容有问题；服务恢复后应重跑该命令。SKILL.md 的 frontmatter 已按 `name`/`description`/`version`/`category`/`tags` 格式手写核对。
- 配置参考中所有默认值与范围已逐项对照 `build-docx.mjs` 的 `defaultConfig()` 与 `validateConfig()` 确认。
- 字节数不是稳定的回归信号：`scripts/probe-export-docx.mjs` 与导出 CLI 都没有给 `docx` 传固定的 `created`/`creator`，`docx` 会把当前时间写进 `docProps/core.xml` 的 `dcterms:created` / `dcterms:modified`，所以同一份内容每次构建的字节数会随日期时间字符串的长度浮动（约 ±N 字节）。实测：同一段探针代码连跑三次得 `8595`、`8592`、`8592`；夹具导出多次运行在 `9478`–`9479` 之间浮动。因此本记录不把任何历史字节数当作权威值，判断回归只看脚注数、章节数、CLI 内置 ZIP/XML 校验这几项。
- 除夹具与探针外，还手工确认了 CLI 的错误路径：缺 `--book` → 退出 2；显式 `--config` 不存在 → `config_missing` 退出 1；输出已存在且无 `--force` → `error: output exists` 退出 1；输出写入失败 → `error: output_write: ...` 退出 1 且无栈；非法配置 → `config_invalid` 退出 1，多个问题以 `;` 拼接。

### 最终修复复跑（acc98950）

- 提交：`acc98950 fix(export): reject unsupported constructs and harden final review paths`
- `node --test scripts/tests/export-book.test.mjs`：63 tests / 63 pass / 0 fail，exit 0。
- 夹具导出：`chapters: 2`、`footnotes: 4`、`warnings: 1`，退出 0，产物 9477 字节，ZIP 校验通过。
- 修复内容：列表/行内代码/`_斜体_`/删除线/引用式链接/缺空格标题统一按 `unsupported_*` 报错，不再静默拼成正文；强调标题仍参与标题校验；空章节文件产生 `empty chapter` warning；`validateDocx` 按 distinct reference id 计数；`output_write` 报出 `mkdir`/`write`/`rename` 阶段与实际失败路径；plan 与 design spec 中三处 `node scripts/export-book.mjs` 已改为可移植写法。
- 上文「后续项」中的过期运行路径已在本次修复中处理；真实书稿/Word dogfooding 仍 BLOCKED，`zen skill catalog` 仍因服务不可达记 BLOCKED，结论保持 `PARTIAL`。

### 误报收窄（a144208b）

- 提交：`a144208b fix(export): narrow unsupported guards to avoid false positives`
- 相邻脚注引用 `[^a][^b]` 与含双下划线的 id `[^ch01_001_a]` 不再被误判为引用式链接/下划线强调。
- 行中的 `甲 - 乙`、`C# 语言`、`snake_case`、`a * b` 不再被误判为列表/标题/强调；行首列表、`#标题`、`_斜体_` 仍按 `unsupported_*` 报错。
- `node --test scripts/tests/export-book.test.mjs`：63/63 pass，exit 0；夹具导出仍为 `chapters: 2`、`footnotes: 4`、`warnings: 1`，退出 0。
- 结论保持 `PARTIAL`：真实书稿/Word dogfooding BLOCKED，`zen skill catalog` 服务不可达。
