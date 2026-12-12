# 书稿个人导出（Word .docx）设计方案（v0.28.2）

> **状态**：设计定稿
> **功能版本**：`v0.28.2`；Cargo 版本与发行由发行流程决定
> **范围**：`zen-personal` 的 `book-export` skill + Node 脚本；不改 Rust、不改 CLI/服务、不改审批
> **前置**：v0.28.1 注释助手已静态交付（`40_notes/<id>.md` + 正文 `[^id]`；真实 dogfooding 仍 `BLOCKED`），见 [注释助手设计](2026-12-12-book-annotation-assistant-design.md)
> **后续**：子代理（写作能力线第四段）

---

## 1. 背景与当前事实

用户要把 Markdown 书稿导出为 Word `.docx`，交给编辑/出版社。当前仓库里：

| 事实 | 影响 |
| --- | --- |
| 团队版 `document.export` 是 Docker + Typst 的 PDF 流水线，设计明确不含 Word 导出 | 不能复用团队导出 |
| 个人版没有导出 CLI、模型工具或 skill | 本设计从零交付 |
| `.zen-agent/skills/docx` 已带 `docx` 9.7.1 与 9.1MB `node_modules`，支持原生脚注 | 复用依赖，不重复打包 |
| 本机 Node 22 可用；没有 Pandoc、没有 LibreOffice | 不依赖外部排版二进制 |
| 注释助手输出 `40_notes/<id>.md`，正文只有 `[^id]` | 导出必须先组合 sidecar 注文 |
| v0.28.0 审批自动信任已按方案 C 收口，shell 仍是逐次审批 | 每次导出会弹一次审批，可接受 |

用户已明确的选择：

1. 主交付格式是 **Word `.docx`**，使用 Word 原生脚注。
2. 形态是 **skill + Node 脚本**，不改 Rust。
3. 版式由 **`00_meta/export.json`** 控制，不解析现成 `.docx` 模板。
4. 第一版只做 **正文 + 脚注**，不做标题页、TOC、页码。
5. Markdown 支持 **标题/段落/脚注/强调/引用块**；表格、图片、链接、代码块报错。
6. `docx` 依赖**复用已安装的 docx skill**，不复制 9MB `node_modules`。

---

## 2. 目标与非目标

### 目标

1. 一条命令把 `30_draft/**/*.md` 与 `40_notes/<id>.md` 组合成带原生脚注的 `.docx`。
2. 字体、字号、行距、页边距、首行缩进、引用块、H1 分页由 JSON 配置控制。
3. 缺注、重复注、非法 Markdown、配置越界、依赖缺失都给出明确错误，不生成半成品。
4. 写出后用 ZIP/XML 校验脚注引用与脚注数量，失败不落正式文件。
5. 用夹具和真实书稿完成 dogfooding；无 Word/书稿时如实记 `BLOCKED`。

### 非目标

- 不做标题页、自动 TOC、页眉页脚、页码。
- 不做 PDF/EPUB/LaTeX/InDesign。
- 不支持图片、表格、链接、代码块、HTML。
- 不解析或套用现成 `.docx` 模板。
- 不做参考文献格式化（GB/T 7714、Chicago 等）。
- 不做原生 `zen export` CLI 或 Rust 工具（后续可包一层）。
- 不修改正文、`40_notes/` 或“补写”缺失的注。

---

## 3. 输入契约

### 3.1 书稿目录

```text
book/
├─ 00_meta/
│  └─ export.json            可选；缺省用内置默认值
├─ 30_draft/
│  ├─ ch01/01.md
│  └─ ch02/01.md
├─ 40_notes/
│  ├─ ch01-001.md
│  └─ ch01-002.md
└─ 60_export/                默认输出目录
```

### 3.2 正文读取

- 读取 `30_draft/**/*.md`，按相对路径字典序排序。
- 跳过点文件、以 `_` 开头的文件、`60_export/` 下的文件。
- 空章节文件产生 warning，不阻断。
- 相对路径写入错误信息，便于定位。

### 3.3 脚注解析

- 正文引用：`[^id]`，`id` 只允许 `[A-Za-z0-9_-]+`；其他形式报错。
- 优先读取 `40_notes/<id>.md`：
  - 若有 `---` frontmatter，去掉 frontmatter，取正文；
  - 注文正文去首尾空白；为空报错；
  - 只支持段落与强调；引用块、表格、图片、链接报错。
- 没有 sidecar 时，回退到正文里的 `[^id]: 注文` 定义；定义必须在行首。
- sidecar 与内联定义同时存在：sidecar 优先，内联定义产生 warning 并被忽略。
- 重复内联定义：报错。
- 未引用的 sidecar：warning，不阻断。
- 脚注引用出现在标题里：报错。
- 脚注编号按正文出现顺序重排为 1..N；不沿用文件名数字。

### 3.4 脚注引用位置

- 引用可以出现在段落、引用块中；不能出现在标题或配置里。
- 第一版**同一 id 只允许引用一次**；多处引用报错并列出位置。需要多处引用时请拆成不同 id。

---

## 4. Markdown 子集

| 语法 | 行为 |
| --- | --- |
| `# 标题` / `## 标题` / `### 标题` | Word Heading 1/2/3；H1 可配置分页 |
| `####` 及更深 | 报错 |
| 空行分段 | 正文段落，首行缩进 |
| `**粗体**` / `*斜体*` / `***粗斜体***` | 对应 Word run |
| `>` 引用块 | 连续行合并；左缩进、配置字号 |
| `[^id]` | Word 原生脚注 |
| `[^id]: 定义`（行首） | 内联脚注定义；sidecar 缺失时使用 |
| 表格行、`![图片]`、`[链接](url)`、代码块（三反引号 fence）、HTML 标签 | 报错，给出文件与行号 |
| 正文 YAML frontmatter | 报错；正文文件不支持 frontmatter |
| 未配对的 `**` / `*` | warning，按字面文本输出 |

不支持嵌套强调（`***` 视为粗斜体，不再嵌套）；不支持转义、脚注嵌套、脚注内引用。

---

## 5. 版式配置

默认读 `00_meta/export.json`；文件不存在时使用下表默认值。配置文件可以只写需要覆盖的字段，缺失字段用默认值；未知字段报错。

```json
{
  "fonts": {
    "body": "宋体",
    "heading": "黑体",
    "footnote": "宋体"
  },
  "sizesPt": {
    "body": 12,
    "h1": 18,
    "h2": 15,
    "h3": 13,
    "footnote": 9
  },
  "lineSpacing": 1.5,
  "firstLineIndentChars": 2,
  "marginsCm": {
    "top": 2.54,
    "bottom": 2.54,
    "left": 3.17,
    "right": 3.17
  },
  "chapterPageBreak": true,
  "blockquote": {
    "indentCm": 0.75,
    "sizePt": 10.5
  }
}
```

约束：

- `fonts`：三个字段必填且非空字符串；空字符串报错。
- `sizesPt`：8–36；`body`、`h1`、`h2`、`h3`、`footnote` 必填。
- `lineSpacing`：1.0–3.0。
- `firstLineIndentChars`：0–4，可为 0。
- `marginsCm`：1–5。
- `chapterPageBreak`：布尔。
- `blockquote.indentCm`：0–3；`blockquote.sizePt`：8–36。
- 支持 `.5` 与整数；其他类型报错。

单位换算：

- 1cm = 567 twips；1pt = 2 half-points；行距 1.5 → 360 twips（240 × 1.5）。
- 首行缩进 = `firstLineIndentChars × body 字号`，再换算 twips。
- A4 = 11906 × 16838 twips。

---

## 6. 输出与命令

```text
node <skill>/scripts/export-book.mjs --book <book> [--out <path>] [--config <path>] [--force]
```

- `--book` 必填；解析为绝对路径。
- `--out` 默认 `<book>/60_export/book.docx`；允许指向书稿外的本地路径，但只写该文件。
- `--config` 默认 `<book>/00_meta/export.json`；不存在时用默认值。
- 输出父目录不存在时创建；创建失败报错。
- 输出已存在且没有 `--force`：退出 1，不覆盖。
- 先写 `<out>.tmp-<pid>`，校验通过后 `rename`；失败删除临时文件。
- 退出码：0 成功；1 校验/导出失败；2 参数错误。
- 不联网、不调用外部二进制、不执行 shell。

---

## 7. 架构与文件结构

```text
examples/skills/book-export/
├─ SKILL.md
├─ references/
│  └─ export-config.md
└─ scripts/
   ├─ export-book.mjs          # CLI、参数、编排、写文件
   └─ lib/
      ├─ markdown.mjs          # 解析标题/段落/强调/引用/脚注引用与定义
      ├─ notes.mjs             # sidecar + 内联定义、去 frontmatter、重编号
      └─ build-docx.mjs        # docx 生成、样式、脚注、ZIP 校验
```

职责：

- `markdown.mjs`：纯函数，输入文本，输出块序列；不读文件、不写文件。
- `notes.mjs`：解析 frontmatter、收集注文、校验缺注/重复/未引用。
- `build-docx.mjs`：把块序列 + 注文 + 配置转成 `docx` 文档；写出 buffer；ZIP 校验。
- `export-book.mjs`：参数、路径、读取、编排、临时文件、重命名、退出码。

---

## 8. docx 生成

使用 `docx` 9.7.1 的原生脚注能力：

- `Document` 的 `footnotes` 映射保存每条注的 `Paragraph[]`。
- 正文用 `FootnoteReferenceRun(id)` 插入引用。
- 标题用 `HeadingLevel.HEADING_1/2/3`；H1 段落设置 `pageBreakBefore`（当 `chapterPageBreak` 为 true）。
- 正文段落：首行缩进；行距按配置。
- 引用块：左缩进 + 配置字号；不自动斜体。
- 脚注段落：配置的脚注字体/字号。
- 页面：A4 + 配置页边距。
- 字体同时设置 `ascii` / `hAnsi` / `eastAsia`，否则中文可能回退到 Word 默认字体。
- 文档核心属性：`title` 可留空；不写作者/日期，避免伪造。

**Phase 0 探针**：先写一个最小脚本，用 `docx` 9.7.1 生成一条脚注，解压确认 `word/footnotes.xml` 存在、引用 id 对应；再确认 `jszip` 可从 docx 依赖解析。探针失败则本设计不进入正式实现，改为 Python 标准库 OOXML 备选方案（需重新评审）。

---

## 9. 依赖解析

按顺序查找 `docx` 模块：

1. `ZEN_DOCX_MODULE` 环境变量（指向 `node_modules/docx` 目录，或包含 `node_modules/docx` 的目录）；一旦设置，只按该路径解析，不再回退
2. `<book>/node_modules/docx`
3. `<book>/skills/docx/node_modules/docx`
4. `<book>/.zen-agent/skills/docx/node_modules/docx`
5. 从 `<book>` 与脚本目录逐级向上查找 `.zen-agent/skills/docx/node_modules/docx`
6. `~/.zen-agent/skills/docx/node_modules/docx`

`jszip` 优先从 `docx` 自己的 `node_modules` 取；找不到再走同一搜索。找不到时报：

```text
找不到 docx 模块。请安装 docx skill，或设置 ZEN_DOCX_MODULE 指向 node_modules/docx。
```

不复制 9MB 依赖，不联网安装。

---

## 10. 产出校验

写出临时文件后，用 `jszip` 打开并检查：

1. `word/document.xml` 存在。
2. 有脚注时 `word/footnotes.xml` 存在。
3. 每个 `<w:footnoteReference w:id="N"/>` 都能在 `word/footnotes.xml` 找到对应 `<w:footnote w:id="N">`。
4. 引用数量等于解析出的脚注数量。
5. `document.xml` 中不残留 `[^`。
6. 每个章节标题文本出现在 `document.xml`。

任何一项失败：删除临时文件、退出 1、打印具体失败项；不重命名成正式文件。

校验只证明 ZIP/XML 结构与数量一致，不证明 Word 中的实际排版/分页；视觉检查由用户完成。

---

## 11. 失败处理

| 情况 | 行为 |
| --- | --- |
| 缺 sidecar 且无内联定义 | 报错，列出 `id` 与正文位置 |
| 重复内联定义 | 报错，列出两处位置 |
| 同一 `id` 多处引用 | 报错，列出所有位置 |
| 表格/图片/链接/代码块/HTML | 报错，列出文件与行号 |
| 标题里出现脚注 | 报错 |
| 配置文件未知字段/越界值/类型错误 | 报错，列出字段与允许范围 |
| 输出已存在且无 `--force` | 拒绝，不覆盖 |
| `docx`/`jszip` 找不到 | 报依赖解析错误，不写文件 |
| ZIP/XML 校验失败 | 删除临时文件，保留原输出 |
| 空章节 | warning，不阻断 |

错误一次性收集并打印，不“修一个再报一个”；有错误时不生成输出。

---

## 12. Skill 行为

`examples/skills/book-export/SKILL.md`：

- **触发**：导出 Word / 生成 docx / 交稿 / 排版。
- **前置**：`30_draft/` 与 `40_notes/` 存在；`docx` 依赖可用（docx skill，或设置 `ZEN_DOCX_MODULE`）。
- **流程**：
  1. 确认书稿根目录与配置（可选）。
  2. 运行 `node <skill>/scripts/export-book.mjs --book <book> [--out <path>] [--force]`；从本仓库根目录执行时为 `node examples/skills/book-export/scripts/export-book.mjs`。
  3. 有错误逐条展示，不盲目重试。
  4. 成功后报告输出路径、章节数、脚注数、ZIP 校验结果。
  5. 提醒用户用 Word 打开检查字体、脚注位置、分页；脚本不做视觉渲染。
- **审批**：`native.shell.run` 每次导出弹一次审批；不依赖 v0.28.0 自动信任。
- **禁止**：改正文/注文、补写缺失注、自动安装依赖、自动转 PDF、未确认覆盖。

---

## 13. 测试与夹具

Node 原生测试，不引入框架：

```text
node --test scripts/tests/export-book.test.mjs
```

夹具 `tests/fixtures/book-export/`：

```text
00_meta/export.json
30_draft/ch01/01.md
30_draft/ch02/01.md
40_notes/ch01-001.md
40_notes/ch01-002.md
40_notes/ch01-003.md
40_notes/ch02-999.md        # 未被引用，只警告
```

用例：

| # | 场景 | 期望 |
| --- | --- | --- |
| 1 | 正常导出 | 生成 docx；ZIP 有 footnotes；引用数=脚注数 |
| 2 | 缺注且无内联定义 | 退出 1，`missing note`，不生成输出 |
| 3 | 重复 `[^id]` 定义 | 退出 1，列出两处 |
| 4 | 正文含表格 | 退出 1，文件:行号 |
| 5 | 内联 `[^id]:` 回退 | 成功，脚注正常 |
| 6 | 配置未知字段 | 退出 1，字段名 |
| 7 | 输出已存在 | 拒绝；`--force` 后成功 |
| 8 | 未引用注 | 成功，打印 warning |
| 9 | 粗体/斜体/引用块 | document.xml 包含对应样式 |
| 10 | `docx` 模块找不到 | 退出 1，给出 `ZEN_DOCX_MODULE` 指引 |
| 11 | 标题里脚注 | 退出 1 |
| 12 | 同一 id 多处引用 | 退出 1 |
| 13 | 空注文 | 退出 1 |

测试从夹具目录向上查找仓库的 `.zen-agent/skills/docx/node_modules/docx`；也可用 `ZEN_DOCX_MODULE`。测试只写临时目录，不修改夹具。

---

## 14. Dogfooding

1. 用夹具导出 `out/book.docx`，跑 ZIP/XML 校验。
2. 有真实书稿时导出第一章，用 Word 检查：
   - A4、页边距、宋体/黑体；
   - 脚注在页面底部，编号连续；
   - H1 前分页；
   - 引用块缩进；
   - 正文没有残留 `[^`。
3. 结果写入 `docs/plans/v0.28.2/export-dogfooding.md`；没有真实书稿或 Word 时记 `BLOCKED`，不伪造。
4. 汇总指标：章节数、脚注数、缺注/重复数、ZIP 校验结果、视觉检查项。

---

## 15. 文档与验收

- `docs/operations/2026-12-13-book-export-guide.md`：安装、配置、命令、失败处理、Word 检查清单。
- `docs/plans/v0.28.2/validation.md`：命令、退出码、ZIP 校验、dogfooding 状态；无服务/书稿时记 `PARTIAL` 或 `BLOCKED`。

验收门槛：

1. `node --test scripts/tests/export-book.test.mjs` 全绿。
2. 夹具导出成功，ZIP 校验通过。
3. 真实书稿第一章导出并人工检查（无书稿则 `BLOCKED`）。
4. `book ok` 级别的注文一致性由 v0.28.1 检查器保证；导出器不重复实现注文语义校验。

---

## 16. 风险与缓解

| 风险 | 缓解 |
| --- | --- |
| `docx` 9.7.1 脚注 API 与预期不同 | Phase 0 最小探针；失败则改 Python OOXML 备选方案并重新评审 |
| 用户机器找不到 `docx` 依赖 | 明确搜索顺序 + `ZEN_DOCX_MODULE` + 错误指引 |
| Markdown 子集解析漏掉写法 | 不支持语法显式报错，不静默丢弃 |
| 字体未安装导致 Word 替换 | 文档说明字体需本机安装；视觉检查由用户完成 |
| 大书稿内存占用 | 第一版整本内存处理；记录规模上限，必要时后续流式 |
| 每次导出弹审批 | 现有 shell 边界；不依赖自动信任 |
| 脚注多处引用被拒 | 第一版明确报错，提示拆分 id |
| 生成文件“能打开但排版不对” | ZIP 校验 + 用户 Word 检查清单；不宣称视觉验收 |

---

## 17. 范围外

- 标题页、自动 TOC、页眉页脚、页码。
- PDF、EPUB、LaTeX、InDesign。
- 图片、表格、链接、代码块。
- 自定义 `.docx` 模板 / 出版社模板。
- 参考文献格式化、引文样式。
- 原生 `zen export` CLI / Rust 工具。
- 自动安装 `docx` 依赖、联网转换、自动 PDF。

---

## 18. 与前后子项目的关系

- **v0.28.0 审批信任**：导出依赖 `native.shell.run`，仍走逐次审批；不依赖已关闭的自动信任。
- **v0.28.1 注释助手**：导出的脚注来源是 `40_notes/` 与正文 `[^id]`；导出器不修改注文，也不重复校验 source/locator。
- **子代理**：导出是单次确定性任务，不需要子代理；后续若做批量章节导出，可评估并行。

本设计完成后，作者可以在 `zen` 会话里用 `/skill book-export` 生成 Word；`zen export` CLI 留给后续版本。