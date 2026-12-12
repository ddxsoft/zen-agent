# 书稿个人导出 v0.28.2 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 交付 `book-export` skill + Node 脚本，把 `30_draft/**/*.md` 与 `40_notes/<id>.md` 组合成带原生脚注的 Word `.docx`。

**Architecture:** 纯 Node 22 ESM；`markdown.mjs` 解析受限 Markdown，`notes.mjs` 解析 sidecar/内联脚注，`build-docx.mjs` 用 `docx` 9.7.1 生成文档并用 `jszip` 校验 ZIP，`export-book.mjs` 负责参数、配置、临时文件与退出码。`docx`/`jszip` 从已安装的 docx skill 解析，不新增依赖。

**Tech Stack:** Node 22、ESM、`docx` 9.7.1、`jszip`、`node:test`、`node:assert/strict`。

**设计依据:** [2026-12-13-book-export-docx-design.md](../specs/2026-12-13-book-export-docx-design.md)

**功能版本:** `v0.28.2`。不改 Cargo 版本、不改协议、不改审批、不改 Rust。

## Global Constraints

- 只提交本任务涉及的文件：`git add -- <paths>`；禁止 `git add -A`。
- 工作区可能残留 v0.28.0 / v0.28.1 的未提交文档与 `.superpowers/sdd` scratch；不要动、不要提交。
- 所有面向用户的文档与 skill 正文用中文；skill frontmatter 的 `name` 固定 `book-export`。
- 只支持正文 + 脚注；不做标题页、TOC、页码、PDF、表格、图片、链接、代码块。
- 不联网、不调用 Pandoc/LibreOffice/外部二进制、不自动安装依赖。
- 不修改正文、`40_notes/`，不补写缺失的注。
- `docx`/`jszip` 从已安装的 docx skill 解析；找不到时给出 `ZEN_DOCX_MODULE` 指引。
- 单位：1cm = 567 twips；1pt = 2 half-points；行距 1.5 → 360 twips。
- Dogfooding 没有真实书稿/Word 时记 `BLOCKED`，不得伪造 PASS。
- 测试命令：`node --test scripts/tests/export-book.test.mjs`；不引入测试框架。
- 每个任务结束前运行该任务的验证命令，并只提交该任务文件。

---

## 文件结构

| 路径 | 职责 |
| --- | --- |
| `examples/skills/book-export/SKILL.md` | 触发、前置、命令、审批、失败处理、Word 检查 |
| `examples/skills/book-export/references/export-config.md` | `export.json` 字段、默认值、范围 |
| `examples/skills/book-export/scripts/export-book.mjs` | CLI、参数、配置、编排、临时文件、退出码 |
| `examples/skills/book-export/scripts/lib/docx-module.mjs` | 解析 docx/jszip 模块 |
| `examples/skills/book-export/scripts/lib/markdown.mjs` | Markdown 子集解析、错误定位 |
| `examples/skills/book-export/scripts/lib/notes.mjs` | sidecar/内联脚注、frontmatter、重编号 |
| `examples/skills/book-export/scripts/lib/build-docx.mjs` | docx 生成、样式、脚注、ZIP 校验 |
| `scripts/probe-export-docx.mjs` | Phase 0 最小探针 |
| `scripts/tests/export-book.test.mjs` | 全部单元/端到端测试 |
| `tests/fixtures/book-export/` | 书稿夹具 |
| `docs/plans/v0.28.2/probe.md` | 探针记录 |
| `docs/plans/v0.28.2/export-dogfooding.md` | 夹具/真实书稿导出记录 |
| `docs/plans/v0.28.2/validation.md` | 验收命令与 PARTIAL/BLOCKED 结论 |
| `docs/operations/2026-12-13-book-export-guide.md` | 操作指南 |

---

## Task 1: Phase 0 探针与 docx 模块解析

**Files:**
- Create: `examples/skills/book-export/scripts/lib/docx-module.mjs`
- Create: `scripts/probe-export-docx.mjs`
- Create: `docs/plans/v0.28.2/probe.md`

**Interfaces:**
- Produces: `resolveDocx({ bookRoot, scriptDir, env }) -> { docx, jszip, docxPath, jszipPath }`。
- Produces: `ExportError` class in `docx-module.mjs` with `code`, `message`, `location`。
- Consumes: 已安装的 `.zen-agent/skills/docx/node_modules/docx`。

- [ ] **Step 1: 写 docx 模块解析器**

创建 `examples/skills/book-export/scripts/lib/docx-module.mjs`：

```js
import { createRequire } from 'node:module';
import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import path from 'node:path';

export class ExportError extends Error {
  constructor(code, message, location = null) {
    super(message);
    this.name = 'ExportError';
    this.code = code;
    this.location = location;
  }
}

const require = createRequire(import.meta.url);

function ancestors(start) {
  const result = [];
  let current = path.resolve(start);
  while (true) {
    result.push(current);
    const parent = path.dirname(current);
    if (parent === current) break;
    current = parent;
  }
  return result;
}

function resolveFromRoot(root) {
  try {
    return require.resolve('docx', { paths: [root] });
  } catch {
    return null;
  }
}

export function resolveDocx({ bookRoot, scriptDir, env = process.env }) {
  const explicit = env.ZEN_DOCX_MODULE;
  let docxPath = null;

  if (explicit) {
    const target = path.resolve(explicit);
    if (existsSync(path.join(target, 'package.json'))) {
      docxPath = target;
    } else {
      docxPath = resolveFromRoot(target);
    }
    if (!docxPath) {
      throw new ExportError(
        'dependency_invalid',
        `ZEN_DOCX_MODULE 无法解析 docx：${target}`
      );
    }
  } else {
    const candidates = [
      bookRoot,
      path.join(bookRoot, 'skills', 'docx'),
      path.join(bookRoot, '.zen-agent', 'skills', 'docx'),
      ...ancestors(bookRoot).map((root) =>
        path.join(root, '.zen-agent', 'skills', 'docx')
      ),
      ...ancestors(scriptDir).map((root) =>
        path.join(root, '.zen-agent', 'skills', 'docx')
      ),
      path.join(homedir(), '.zen-agent', 'skills', 'docx'),
    ];
    for (const root of candidates) {
      docxPath = resolveFromRoot(root);
      if (docxPath) break;
    }
  }

  if (!docxPath) {
    throw new ExportError(
      'dependency_missing',
      '找不到 docx 模块。请安装 docx skill，或设置 ZEN_DOCX_MODULE 指向 node_modules/docx。'
    );
  }

  let jszipPath;
  try {
    jszipPath = require.resolve('jszip', { paths: [path.dirname(docxPath)] });
  } catch {
    throw new ExportError(
      'dependency_missing',
      '找到 docx 模块，但找不到 jszip。请检查 docx skill 的 node_modules。'
    );
  }

  return {
    docx: require(docxPath),
    jszip: require(jszipPath),
    docxPath,
    jszipPath,
  };
}
```

- [ ] **Step 2: 写最小探针**

创建 `scripts/probe-export-docx.mjs`：

```js
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { resolveDocx } from '../examples/skills/book-export/scripts/lib/docx-module.mjs';

const { docx, jszip, docxPath, jszipPath } = resolveDocx({
  bookRoot: process.cwd(),
  scriptDir: import.meta.dirname,
});

const { Document, Packer, Paragraph, TextRun, FootnoteReferenceRun } = docx;
const doc = new Document({
  sections: [
    {
      properties: {},
      children: [
        new Paragraph({
          children: [new TextRun('正文'), new FootnoteReferenceRun(1)],
        }),
      ],
    },
  ],
  footnotes: {
    1: { children: [new Paragraph('脚注一')] },
  },
});

const buffer = await Packer.toBuffer(doc);
const zip = await jszip.loadAsync(buffer);
const documentXml = await zip.file('word/document.xml').async('string');
const footnotesXml = await zip.file('word/footnotes.xml').async('string');

const refCount = [...documentXml.matchAll(/<w:footnoteReference[^>]*w:id="(\d+)"/g)].length;
const footIds = [...footnotesXml.matchAll(/<w:footnote[^>]*w:id="(\d+)"/g)].map((m) => m[1]);

if (refCount !== 1 || !footIds.includes('1')) {
  throw new Error(`probe failed: refs=${refCount}, footIds=${footIds.join(',')}`);
}

const dir = await mkdtemp(path.join(tmpdir(), 'zen-export-probe-'));
const out = path.join(dir, 'probe.docx');
await writeFile(out, buffer);
await rm(dir, { recursive: true, force: true });

console.log('PROBE_OK');
console.log(`docx=${docxPath}`);
console.log(`jszip=${jszipPath}`);
console.log(`bytes=${buffer.length}`);
console.log(`footnotes=${footIds.length}`);
```

- [ ] **Step 3: 运行探针**

Run: `node scripts/probe-export-docx.mjs`
Expected: 输出 `PROBE_OK`、docx/jszip 路径、bytes、footnotes。

如果失败：不要继续 Task 2；把错误写入 `docs/plans/v0.28.2/probe.md`，状态记 `BLOCKED`，回到设计评审（Python OOXML 备选方案）。

- [ ] **Step 4: 写探针记录**

创建 `docs/plans/v0.28.2/probe.md`：

```markdown
# v0.28.2 导出 Phase 0 探针

- 日期：2026-12-13
- Node：
- docx：
- jszip：
- 命令：`node scripts/probe-export-docx.mjs`
- 结果：PROBE_OK / BLOCKED
- 观察：footnotes.xml 存在，引用 id 对应，Packer 输出可被 jszip 读取。
```

- [ ] **Step 5: 提交**

```bash
git add -- examples/skills/book-export/scripts/lib/docx-module.mjs scripts/probe-export-docx.mjs docs/plans/v0.28.2/probe.md
git commit -m "test(export): probe docx footnotes and module resolution"
```

---

## Task 2: Markdown 解析器

**Files:**
- Create: `examples/skills/book-export/scripts/lib/markdown.mjs`
- Create: `scripts/tests/export-book.test.mjs`

**Interfaces:**
- Produces: `parseManuscript(text, fileLabel) -> { blocks, inlineDefinitions, warnings }`。
- Produces: `parseInline(text, location) -> { runs, warnings }`。
- Produces: `ExportError`（复用 `docx-module.mjs` 的类，或在此重新导出）。
- Data:
  - `Block = { kind: 'heading'|'paragraph'|'blockquote', level?, runs, location }`
  - `Run = { kind: 'text', text, bold?, italic? } | { kind: 'footnoteRef', id, location }`
  - `location = { file, line }`
  - `inlineDefinitions: Map<string, { text, location }>`

**Rules:**
- 标题 `#`/`##`/`###`；`####`+ 报错。
- 空行分段；段落内软换行按“两侧都是 ASCII 才补空格”合并。
- `**`/`*`/`***`；未配对 warning，按字面文本。
- `>` 连续行合并为引用块。
- `[^id]` 脚注引用；id `[A-Za-z0-9_-]+`。
- 行首 `[^id]: 注文` 收集为内联定义；重复报错。
- 表格行、图片、链接、代码块、HTML、正文 frontmatter 报错。
- 标题里出现脚注报错。

- [ ] **Step 1: 写失败的解析器测试**

创建 `scripts/tests/export-book.test.mjs`：

```js
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  parseManuscript,
  parseInline,
} from '../../examples/skills/book-export/scripts/lib/markdown.mjs';

test('parses headings, paragraphs, emphasis, blockquote and footnote refs', () => {
  const source = [
    '# 第一章',
    '',
    '正文**重点**与*强调*并存[^ch01-001]。',
    '',
    '> 引用块的一段话。',
    '',
    '## 第一节',
  ].join('\n');
  const result = parseManuscript(source, '30_draft/ch01/01.md');
  assert.equal(result.blocks.length, 4);
  assert.equal(result.blocks[0].kind, 'heading');
  assert.equal(result.blocks[0].level, 1);
  assert.equal(result.blocks[1].kind, 'paragraph');
  assert.equal(result.blocks[1].runs.some((r) => r.kind === 'footnoteRef' && r.id === 'ch01-001'), true);
  assert.equal(result.blocks[1].runs.some((r) => r.kind === 'text' && r.bold), true);
  assert.equal(result.blocks[1].runs.some((r) => r.kind === 'text' && r.italic), true);
  assert.equal(result.blocks[2].kind, 'blockquote');
  assert.equal(result.blocks[3].kind, 'heading');
  assert.equal(result.blocks[3].level, 2);
});

test('collects inline footnote definitions and rejects duplicates', () => {
  const source = [
    '正文[^a]。',
    '',
    '[^a]: 第一条注。',
  ].join('\n');
  const result = parseManuscript(source, 'ch01.md');
  assert.equal(result.inlineDefinitions.get('a').text, '第一条注。');
  assert.throws(
    () => parseManuscript('正文[^a]。\n\n[^a]: 一。\n\n[^a]: 二。', 'ch01.md'),
    /duplicate inline footnote definition/
  );
});

test('rejects unsupported Markdown with file and line', () => {
  assert.throws(
    () => parseManuscript('# 标题\n\n| a | b |\n| --- | --- |', 'ch01.md'),
    /unsupported table/
  );
  assert.throws(
    () => parseManuscript('# 标题\n\n![图](a.png)', 'ch01.md'),
    /unsupported image/
  );
  assert.throws(
    () => parseManuscript('# 标题\n\n[链接](https://example.com)', 'ch01.md'),
    /unsupported link/
  );
  assert.throws(
    () => parseManuscript('# 标题\n\n```js\nx\n```', 'ch01.md'),
    /unsupported code fence/
  );
  assert.throws(
    () => parseManuscript('---\ntitle: x\n---\n\n正文', 'ch01.md'),
    /frontmatter/
  );
});

test('rejects footnote in heading and heading level 4', () => {
  assert.throws(
    () => parseManuscript('# 标题[^a]', 'ch01.md'),
    /footnote in heading/
  );
  assert.throws(
    () => parseManuscript('#### 太深', 'ch01.md'),
    /unsupported heading level/
  );
});

test('parseInline keeps unmatched asterisks literal and emits warning', () => {
  const result = parseInline('未配对的 **文本', { file: 'ch01.md', line: 1 });
  assert.equal(result.runs[0].text, '未配对的 **文本');
  assert.equal(result.warnings.length, 1);
});
```

- [ ] **Step 2: 运行测试，确认失败**

Run: `node --test scripts/tests/export-book.test.mjs`
Expected: FAIL，`Cannot find module .../markdown.mjs`。

- [ ] **Step 3: 实现解析器**

创建 `markdown.mjs`，至少实现：

```js
export class ExportError extends Error {
  constructor(code, message, location = null) {
    super(message);
    this.name = 'ExportError';
    this.code = code;
    this.location = location;
  }
}

export function parseInline(text, location) {
  const runs = [];
  const warnings = [];
  const token = /(\*\*\*[^*]+\*\*\*|\*\*[^*]+\*\*|\*[^*]+\*|\[\^[A-Za-z0-9_-]+\])/g;
  // 逐个 token：
  // - ***text*** -> text + bold + italic
  // - **text** -> bold
  // - *text* -> italic
  // - [^id] -> footnoteRef
  // 剩余文本 -> text；未配对星号 -> 原样 + warning
}

export function parseManuscript(text, fileLabel) {
  const blocks = [];
  const inlineDefinitions = new Map();
  const warnings = [];
  // 逐行状态机：
  // - 首行 --- => ExportError('frontmatter')
  // - 代码 fence => ExportError('unsupported_code_fence')
  // - 表格行 / 图片 / 链接 / HTML => 对应 ExportError
  // - 标题 => flush 段落/引用块；parseInline；footnoteRef => ExportError('footnote_in_heading')
  // - > 引用块 => 连续行合并
  // - [^id]: 定义 => 收集；重复 => ExportError('duplicate_inline_definition')
  // - 其他 => 段落行
  // 返回 { blocks, inlineDefinitions, warnings }
}
```

错误消息必须包含 `file:line`，例如：

```text
unsupported table at 30_draft/ch01/01.md:5
duplicate inline footnote definition [^a] at 30_draft/ch01/01.md:9
```

- [ ] **Step 4: 运行测试，确认通过**

Run: `node --test scripts/tests/export-book.test.mjs`
Expected: 5 tests PASS。

- [ ] **Step 5: 提交**

```bash
git add -- examples/skills/book-export/scripts/lib/markdown.mjs scripts/tests/export-book.test.mjs
git commit -m "feat(export): parse restricted manuscript markdown"
```

---

## Task 3: 脚注解析与 sidecar

**Files:**
- Create: `examples/skills/book-export/scripts/lib/notes.mjs`
- Modify: `scripts/tests/export-book.test.mjs`

**Interfaces:**
- Produces: `resolveNotes({ bookRoot, refs, inlineDefinitions, readFile }) -> { notes, order, warnings, errors }`。
  - `refs`: `[{ id, location }]`，按正文出现顺序。
  - `notes`: `Map<string, { paragraphs: Run[][], source: 'sidecar'|'inline', location }>`。
  - `order`: `string[]`，去重后的脚注顺序。
  - `errors`: `ExportError[]`；有错误时不构建 docx。
- Produces: `stripFrontmatter(text) -> { body, hasFrontmatter }`。

**Rules:**
- 同一 id 多处引用：error，列出所有位置。
- sidecar 优先；内联定义同时存在：warning，忽略内联。
- 无 sidecar 且无内联：error `missing note`。
- sidecar 正文为空：error `empty note`。
- 未引用的 `40_notes/*.md`：warning。
- 注文只支持段落与强调；引用块/表格/图片/链接/代码块/HTML：error。
- 脚注正文按空行拆成多个段落；每段用 `parseInline`。

- [ ] **Step 1: 加失败测试**

```js
import { mkdtemp, mkdir, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { resolveNotes, stripFrontmatter } from '../../examples/skills/book-export/scripts/lib/notes.mjs';

async function makeBook(files) {
  const root = await mkdtemp(path.join(tmpdir(), 'zen-notes-'));
  for (const [rel, content] of Object.entries(files)) {
    const full = path.join(root, rel);
    await mkdir(path.dirname(full), { recursive: true });
    await writeFile(full, content, 'utf8');
  }
  return root;
}

test('sidecar wins and frontmatter is stripped', async () => {
  const root = await makeBook({
    '40_notes/a.md': '---\nid: a\ntype: 释义\n---\n\n注文**正文**。',
  });
  const result = await resolveNotes({
    bookRoot: root,
    refs: [{ id: 'a', location: { file: 'ch01.md', line: 1 } }],
    inlineDefinitions: new Map([['a', { text: '内联', location: { file: 'ch01.md', line: 9 } }]]),
  });
  assert.equal(result.errors.length, 0);
  assert.equal(result.notes.get('a').source, 'sidecar');
  assert.equal(result.notes.get('a').paragraphs[0].some((r) => r.bold), true);
  assert.equal(result.warnings.length, 1);
  await rm(root, { recursive: true, force: true });
});

test('inline fallback works when no sidecar exists', async () => {
  const root = await makeBook({});
  const result = await resolveNotes({
    bookRoot: root,
    refs: [{ id: 'a', location: { file: 'ch01.md', line: 1 } }],
    inlineDefinitions: new Map([['a', { text: '内联注。', location: { file: 'ch01.md', line: 9 } }]]),
  });
  assert.equal(result.errors.length, 0);
  assert.equal(result.notes.get('a').source, 'inline');
  await rm(root, { recursive: true, force: true });
});

test('missing note and duplicate refs are errors', async () => {
  const root = await makeBook({});
  const missing = await resolveNotes({
    bookRoot: root,
    refs: [{ id: 'a', location: { file: 'ch01.md', line: 1 } }],
    inlineDefinitions: new Map(),
  });
  assert.equal(missing.errors.some((e) => e.code === 'missing_note'), true);

  const duplicate = await resolveNotes({
    bookRoot: root,
    refs: [
      { id: 'a', location: { file: 'ch01.md', line: 1 } },
      { id: 'a', location: { file: 'ch01.md', line: 3 } },
    ],
    inlineDefinitions: new Map([['a', { text: '注。', location: { file: 'ch01.md', line: 9 } }]]),
  });
  assert.equal(duplicate.errors.some((e) => e.code === 'duplicate_reference'), true);
  await rm(root, { recursive: true, force: true });
});

test('empty note and unreferenced note handling', async () => {
  const root = await makeBook({
    '40_notes/a.md': '---\nid: a\n---\n\n',
    '40_notes/orphan.md': '---\nid: orphan\n---\n\n未引用。',
  });
  const result = await resolveNotes({
    bookRoot: root,
    refs: [{ id: 'a', location: { file: 'ch01.md', line: 1 } }],
    inlineDefinitions: new Map(),
  });
  assert.equal(result.errors.some((e) => e.code === 'empty_note'), true);
  assert.equal(result.warnings.some((w) => w.includes('unreferenced note orphan')), true);
  await rm(root, { recursive: true, force: true });
});

test('stripFrontmatter leaves plain text unchanged', () => {
  assert.equal(stripFrontmatter('\n正文').body, '\n正文');
  assert.equal(stripFrontmatter('---\nid: a\n---\n\n正文').body, '\n正文');
});
```

- [ ] **Step 2: 运行，确认失败**

Run: `node --test scripts/tests/export-book.test.mjs`
Expected: FAIL，`Cannot find module .../notes.mjs`。

- [ ] **Step 3: 实现 notes.mjs**

实现：

```js
import { readdir, readFile } from 'node:fs/promises';
import path from 'node:path';
import { ExportError, parseInline } from './markdown.mjs';

export function stripFrontmatter(text) {
  const normalized = text.replace(/\r\n/g, '\n');
  if (!normalized.startsWith('---\n')) {
    return { body: normalized, hasFrontmatter: false };
  }
  const end = normalized.indexOf('\n---\n', 4);
  if (end === -1) {
    return { body: normalized, hasFrontmatter: false };
  }
  return { body: normalized.slice(end + 5), hasFrontmatter: true };
}

export async function resolveNotes({ bookRoot, refs, inlineDefinitions }) {
  // 1. 统计 refs：重复/顺序；order 去重
  // 2. 逐个 ref：
  //    - 读 40_notes/<id>.md（存在则 sidecar）
  //    - 否则 inlineDefinitions
  //    - 否则 missing_note
  //    - sidecar + inline => warning
  //    - 空正文 => empty_note
  //    - 按空行拆段，每段 parseInline；不允许块级语法
  // 3. 扫描 40_notes/*.md，未被引用 => warning
  // 4. 返回 { notes, order, warnings, errors }
}
```

- [ ] **Step 4: 运行，确认通过**

Run: `node --test scripts/tests/export-book.test.mjs`
Expected: 10 tests PASS。

- [ ] **Step 5: 提交**

```bash
git add -- examples/skills/book-export/scripts/lib/notes.mjs scripts/tests/export-book.test.mjs
git commit -m "feat(export): resolve sidecar and inline footnotes"
```

---

## Task 4: docx 生成与 ZIP 校验

**Files:**
- Create: `examples/skills/book-export/scripts/lib/build-docx.mjs`
- Modify: `scripts/tests/export-book.test.mjs`

**Interfaces:**
- Produces: `defaultConfig() -> object`。
- Produces: `validateConfig(raw) -> { config, errors }`（部分字段覆盖默认值；未知字段 error）。
- Produces: `buildDocxBuffer({ docx, blocks, notes, order, config }) -> Promise<Buffer>`。
- Produces: `validateDocx({ jszip, buffer, expected }) -> string[]`。
  - `expected = { footnoteCount, headings }`。

**Rules:**
- A4；页边距/字号/行距/缩进/引用块按配置。
- 字体同时设置 `ascii`/`hAnsi`/`eastAsia`。
- H1 `pageBreakBefore`（配置 true 时）。
- 脚注用 `FootnoteReferenceRun(n)`，`footnotes` 映射 `n -> { children: Paragraph[] }`。
- 校验：document.xml 存在；有脚注时 footnotes.xml 存在；每个引用 id 有对应 footnote；数量一致；document.xml 无 `[^`；标题文本存在。

- [ ] **Step 1: 加失败测试**

```js
import { resolveDocx } from '../../examples/skills/book-export/scripts/lib/docx-module.mjs';
import {
  buildDocxBuffer,
  defaultConfig,
  validateConfig,
  validateDocx,
} from '../../examples/skills/book-export/scripts/lib/build-docx.mjs';
import { parseManuscript } from '../../examples/skills/book-export/scripts/lib/markdown.mjs';

const modules = resolveDocx({
  bookRoot: process.cwd(),
  scriptDir: import.meta.dirname,
});

test('builds a docx with native footnotes and validates it', async () => {
  const parsed = parseManuscript('# 第一章\n\n正文[^a]。', 'ch01.md');
  const buffer = await buildDocxBuffer({
    docx: modules.docx,
    blocks: parsed.blocks,
    notes: new Map([['a', { paragraphs: [[{ kind: 'text', text: '脚注一' }]], source: 'inline' }]]),
    order: ['a'],
    config: defaultConfig(),
  });
  const errors = await validateDocx({
    jszip: modules.jszip,
    buffer,
    expected: { footnoteCount: 1, headings: ['第一章'] },
  });
  assert.deepEqual(errors, []);
});

test('config validation merges defaults and rejects unknown fields', () => {
  const ok = validateConfig({ lineSpacing: 2.0, fonts: { body: '仿宋' } });
  assert.equal(ok.errors.length, 0);
  assert.equal(ok.config.lineSpacing, 2.0);
  assert.equal(ok.config.fonts.body, '仿宋');
  assert.equal(ok.config.fonts.heading, '黑体');

  const bad = validateConfig({ nope: 1 });
  assert.equal(bad.errors.length, 1);
  assert.match(bad.errors[0], /unknown field/);
});

test('validateDocx reports missing footnote reference', async () => {
  const parsed = parseManuscript('# 第一章\n\n正文[^a]。', 'ch01.md');
  const buffer = await buildDocxBuffer({
    docx: modules.docx,
    blocks: parsed.blocks,
    notes: new Map([['a', { paragraphs: [[{ kind: 'text', text: '脚注' }]], source: 'inline' }]]),
    order: ['a'],
    config: defaultConfig(),
  });
  const errors = await validateDocx({
    jszip: modules.jszip,
    buffer,
    expected: { footnoteCount: 2, headings: ['第一章'] },
  });
  assert.equal(errors.some((e) => e.includes('footnote count')), true);
});
```

- [ ] **Step 2: 运行，确认失败**

Run: `node --test scripts/tests/export-book.test.mjs`
Expected: FAIL，`Cannot find module .../build-docx.mjs`。

- [ ] **Step 3: 实现 build-docx.mjs**

实现要点：

```js
import { ExportError } from './docx-module.mjs';

export function defaultConfig() {
  return {
    fonts: { body: '宋体', heading: '黑体', footnote: '宋体' },
    sizesPt: { body: 12, h1: 18, h2: 15, h3: 13, footnote: 9 },
    lineSpacing: 1.5,
    firstLineIndentChars: 2,
    marginsCm: { top: 2.54, bottom: 2.54, left: 3.17, right: 3.17 },
    chapterPageBreak: true,
    blockquote: { indentCm: 0.75, sizePt: 10.5 },
  };
}

export function validateConfig(raw) {
  // 深合并默认值；检查未知字段、类型、范围；返回 { config, errors }
}

export async function buildDocxBuffer({ docx, blocks, notes, order, config }) {
  // 1. order -> noteNumber Map
  // 2. blocks -> Paragraph[]
  // 3. footnotes -> { [n]: { children: Paragraph[] } }
  // 4. new docx.Document({ styles, sections, footnotes })
  // 5. return docx.Packer.toBuffer(doc)
}

export async function validateDocx({ jszip, buffer, expected }) {
  // 1. loadAsync
  // 2. 读取 document.xml / footnotes.xml
  // 3. 正则统计 w:footnoteReference / w:footnote
  // 4. 检查数量、id 对应、[^ 残留、标题文本
  // 5. 返回错误字符串数组
}
```

关键换算：

```js
const cmToTwips = (cm) => Math.round(cm * 567);
const ptToHalfPoints = (pt) => Math.round(pt * 2);
const lineTwips = (multiplier) => Math.round(240 * multiplier);
const firstLineTwips = (chars, bodyPt) => Math.round(chars * bodyPt * 20);
```

docx 调用形状：

```js
const doc = new docx.Document({
  styles: {
    default: {
      document: {
        run: {
          font: { ascii: bodyFont, hAnsi: bodyFont, eastAsia: bodyFont },
          size: ptToHalfPoints(config.sizesPt.body),
        },
        paragraph: { spacing: { line: lineTwips(config.lineSpacing), lineRule: 'auto' } },
      },
    },
  },
  sections: [{
    properties: {
      page: {
        size: { width: 11906, height: 16838 },
        margin: {
          top: cmToTwips(config.marginsCm.top),
          bottom: cmToTwips(config.marginsCm.bottom),
          left: cmToTwips(config.marginsCm.left),
          right: cmToTwips(config.marginsCm.right),
        },
      },
    },
    children,
  }],
  footnotes,
});
```

- [ ] **Step 4: 运行，确认通过**

Run: `node --test scripts/tests/export-book.test.mjs`
Expected: 13 tests PASS。

- [ ] **Step 5: 提交**

```bash
git add -- examples/skills/book-export/scripts/lib/build-docx.mjs scripts/tests/export-book.test.mjs
git commit -m "feat(export): build docx with native footnotes and zip validation"
```

---

## Task 5: 书稿夹具

**Files:**
- Create: `tests/fixtures/book-export/00_meta/export.json`
- Create: `tests/fixtures/book-export/30_draft/ch01/01.md`
- Create: `tests/fixtures/book-export/30_draft/ch02/01.md`
- Create: `tests/fixtures/book-export/40_notes/ch01-001.md`
- Create: `tests/fixtures/book-export/40_notes/ch01-002.md`
- Create: `tests/fixtures/book-export/40_notes/ch01-003.md`
- Create: `tests/fixtures/book-export/40_notes/ch02-999.md`

**Content:**

`00_meta/export.json`：

```json
{
  "lineSpacing": 1.5,
  "chapterPageBreak": true
}
```

`30_draft/ch01/01.md`：

```markdown
# 第一章

理性化在这里还不是一个完成的概念[^ch01-001]。**重点**与*强调*并存。

> 引用块的一段话，用来检查缩进。[^ch01-002]

## 第一节

韦伯在《经济与社会》中开始使用这一术语[^ch01-003]。
```

`30_draft/ch02/01.md`：

```markdown
# 第二章

这一章使用内联脚注[^ch02-001]。

[^ch02-001]: 内联脚注定义。
```

`40_notes/ch01-001.md`：

```markdown
---
id: ch01-001
type: 释义
status: draft
---

此处“理性化”尚未成为韦伯的固定术语，指的是行动朝向可计算性与手段—目的秩序的过程。
```

`40_notes/ch01-002.md`：

```markdown
---
id: ch01-002
type: 互文
status: draft
---

此处与黑格尔“理性的狡计”形成对照，说明理性并非个体意图的直接产物。
```

`40_notes/ch01-003.md`：

```markdown
---
id: ch01-003
type: 考据
status: draft
---

韦伯在《经济与社会》中开始使用这一术语；此处按考据注处理。
```

`40_notes/ch02-999.md`：

```markdown
---
id: ch02-999
type: 释义
status: draft
---

这条注没有被正文引用，导出时应产生 warning。
```

- [ ] **Step 1: 创建夹具文件**

按上面的内容创建 7 个文件，路径与内容逐字一致。

- [ ] **Step 2: 检查夹具结构**

Run:

```powershell
Get-ChildItem tests\fixtures\book-export -Recurse -File | Select-Object FullName
```

Expected: 7 个文件，包含 `00_meta/export.json`、2 个正文、4 个注文件（ch01-001/002/003、ch02-999）。

- [ ] **Step 3: 跑现有测试**

Run: `node --test scripts/tests/export-book.test.mjs`
Expected: 13 tests PASS（夹具尚未被端到端用例使用）。

- [ ] **Step 4: 提交**

```bash
git add -- tests/fixtures/book-export
git commit -m "test(export): add book export fixture"
```

---

## Task 6: CLI 编排与端到端测试

**Files:**
- Create: `examples/skills/book-export/scripts/export-book.mjs`
- Modify: `scripts/tests/export-book.test.mjs`

**Interfaces:**
- Produces: `main(argv, env) -> Promise<number>`。
- Produces: `walkMarkdown(root) -> Promise<Array<{ full: string, rel: string }>>`。
- Produces: `loadConfig(configPath) -> Promise<object>`。
- Consumes: `resolveDocx`、`parseManuscript`、`resolveNotes`、`buildDocxBuffer`、`validateConfig`、`validateDocx`。

**CLI 行为:**
- `--book` 必填；`--out` 默认 `<book>/60_export/book.docx`；`--config` 默认 `<book>/00_meta/export.json`；`--force` 覆盖。
- 输出父目录不存在时创建。
- 先写 `<out>.tmp-<pid>`，校验通过后 rename；失败删除临时文件。
- 退出码：0 成功；1 校验/导出失败；2 参数错误。
- 错误一次性收集并打印；有错误时不生成输出。
- `walkMarkdown` 跳过点文件、`_` 开头、`60_export/`。
- 成功输出：

```text
exported: <path>
chapters: N
footnotes: N
warnings: N
```

- warning 行格式：`warning: <message>`。

- [ ] **Step 1: 加端到端失败测试**

在 `scripts/tests/export-book.test.mjs` 追加：

```js
import { spawnSync } from 'node:child_process';
import { cp, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';

const CLI = path.resolve('examples/skills/book-export/scripts/export-book.mjs');
const FIXTURE = path.resolve('tests/fixtures/book-export');

function runCli(args, env = process.env) {
  return spawnSync(process.execPath, [CLI, ...args], { encoding: 'utf8', env });
}

async function copyFixture() {
  const root = await mkdtemp(path.join(tmpdir(), 'zen-export-'));
  await cp(FIXTURE, root, { recursive: true });
  return root;
}

test('cli exports fixture to docx with footnotes', async () => {
  const root = await copyFixture();
  const out = path.join(root, 'out', 'book.docx');
  const result = runCli(['--book', root, '--out', out]);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  const buffer = await readFile(out);
  const errors = await validateDocx({
    jszip: modules.jszip,
    buffer,
    expected: { footnoteCount: 4, headings: ['第一章', '第二章'] },
  });
  assert.deepEqual(errors, []);
  await rm(root, { recursive: true, force: true });
});

test('cli reports missing note and writes nothing', async () => {
  const root = await copyFixture();
  await rm(path.join(root, '40_notes', 'ch01-003.md'));
  const out = path.join(root, 'out', 'book.docx');
  const result = runCli(['--book', root, '--out', out]);
  assert.equal(result.status, 1);
  assert.match(result.stdout + result.stderr, /missing note/);
  await assert.rejects(readFile(out));
  await rm(root, { recursive: true, force: true });
});

test('cli rejects unknown config field', async () => {
  const root = await copyFixture();
  await writeFile(path.join(root, '00_meta', 'export.json'), '{"nope":1}', 'utf8');
  const result = runCli(['--book', root]);
  assert.equal(result.status, 1);
  assert.match(result.stdout + result.stderr, /unknown field/);
  await rm(root, { recursive: true, force: true });
});

test('cli refuses overwrite without --force', async () => {
  const root = await copyFixture();
  const out = path.join(root, 'out', 'book.docx');
  assert.equal(runCli(['--book', root, '--out', out]).status, 0);
  const second = runCli(['--book', root, '--out', out]);
  assert.equal(second.status, 1);
  assert.match(second.stdout + second.stderr, /exists/);
  assert.equal(runCli(['--book', root, '--out', out, '--force']).status, 0);
  await rm(root, { recursive: true, force: true });
});

test('cli warns on unreferenced note', async () => {
  const root = await copyFixture();
  const out = path.join(root, 'out', 'book.docx');
  const result = runCli(['--book', root, '--out', out]);
  assert.equal(result.status, 0);
  assert.match(result.stdout, /unreferenced note ch02-999/);
  await rm(root, { recursive: true, force: true });
});

test('cli rejects footnote in heading, duplicate reference, empty note', async () => {
  for (const [mutation, pattern] of [
    ['# 标题[^x]\n', /footnote in heading/],
    ['\n\n再次引用[^ch01-001]。\n', /duplicate reference/],
    ['', /empty note/],
  ]) {
    const root = await copyFixture();
    if (pattern.source === 'footnote in heading') {
      const file = path.join(root, '30_draft', 'ch01', '01.md');
      await writeFile(file, (await readFile(file, 'utf8')) + '\n' + mutation, 'utf8');
    } else if (pattern.source === 'duplicate reference') {
      const file = path.join(root, '30_draft', 'ch01', '01.md');
      await writeFile(file, (await readFile(file, 'utf8')) + mutation, 'utf8');
    } else {
      await writeFile(path.join(root, '40_notes', 'ch01-001.md'), '---\nid: ch01-001\n---\n\n', 'utf8');
    }
    const result = runCli(['--book', root]);
    assert.equal(result.status, 1);
    assert.match(result.stdout + result.stderr, pattern);
    await rm(root, { recursive: true, force: true });
  }
});

test('cli reports missing docx module with ZEN_DOCX_MODULE hint', async () => {
  const root = await copyFixture();
  const result = runCli(['--book', root], {
    ...process.env,
    ZEN_DOCX_MODULE: path.join(root, 'missing-docx'),
  });
  assert.equal(result.status, 1);
  assert.match(result.stdout + result.stderr, /ZEN_DOCX_MODULE|docx/);
  await rm(root, { recursive: true, force: true });
});
```

- [ ] **Step 2: 运行，确认失败**

Run: `node --test scripts/tests/export-book.test.mjs`
Expected: FAIL，`Cannot find module .../export-book.mjs`。

- [ ] **Step 3: 实现 CLI**

实现 `export-book.mjs`：

```js
#!/usr/bin/env node
import { parseArgs } from 'node:util';
import { access, mkdir, readdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { resolveDocx, ExportError } from './lib/docx-module.mjs';
import { parseManuscript } from './lib/markdown.mjs';
import { mergeInlineDefinitions, resolveNotes } from './lib/notes.mjs';
import {
  buildDocxBuffer,
  validateConfig,
  validateDocx,
} from './lib/build-docx.mjs';

export async function walkMarkdown(root) {
  const result = [];
  async function visit(dir, rel) {
    for (const entry of await readdir(dir, { withFileTypes: true })) {
      if (entry.name.startsWith('.') || entry.name.startsWith('_')) continue;
      if (entry.name === '60_export') continue;
      const full = path.join(dir, entry.name);
      const next = rel ? `${rel}/${entry.name}` : entry.name;
      if (entry.isDirectory()) {
        await visit(full, next);
      } else if (entry.isFile() && entry.name.endsWith('.md')) {
        result.push({ full, rel: next });
      }
    }
  }
  await visit(root, '');
  return result.sort((a, b) => a.rel.localeCompare(b.rel));
}

export async function loadConfig(configPath) {
  const file = configPath;
  let raw = {};
  try {
    raw = JSON.parse(await readFile(file, 'utf8'));
  } catch (error) {
    if (error.code !== 'ENOENT') {
      throw new ExportError('config_invalid', `配置文件无法读取：${file}`);
    }
  }
  const { config, errors } = validateConfig(raw);
  if (errors.length) {
    throw new ExportError('config_invalid', errors.join('; '));
  }
  return config;
}

function formatError(error) {
  const location = error.location
    ? ` (${error.location.file}:${error.location.line})`
    : '';
  return `error: ${error.code ?? 'export'}: ${error.message}${location}`;
}

export async function main(argv = process.argv.slice(2), env = process.env) {
  const { values } = parseArgs({
    args: argv,
    options: {
      book: { type: 'string' },
      out: { type: 'string' },
      config: { type: 'string' },
      force: { type: 'boolean', default: false },
    },
  });
  if (!values.book) {
    console.error('usage: export-book.mjs --book <book> [--out <path>] [--config <path>] [--force]');
    return 2;
  }
  const bookRoot = path.resolve(values.book);
  const outPath = values.out
    ? path.resolve(values.out)
    : path.join(bookRoot, '60_export', 'book.docx');
  const configPath = values.config
    ? path.resolve(values.config)
    : path.join(bookRoot, '00_meta', 'export.json');
  const config = await loadConfig(configPath);

  if (!values.force) {
    try {
      await access(outPath);
      console.error(`error: output exists: ${outPath}`);
      return 1;
    } catch {
      // 不存在，继续
    }
  }

  const files = await walkMarkdown(path.join(bookRoot, '30_draft'));
  if (files.length === 0) {
    console.error('error: no_markdown: 30_draft 下没有 .md 文件');
    return 1;
  }

  const blocks = [];
  const refs = [];
  const inlineEntries = [];
  for (const file of files) {
    const parsed = parseManuscript(await readFile(file.full, 'utf8'), file.rel);
    blocks.push(...parsed.blocks);
    for (const block of parsed.blocks) {
      for (const run of block.runs) {
        if (run.kind === 'footnoteRef') {
          refs.push({ id: run.id, location: run.location });
        }
      }
    }
    inlineEntries.push({ file: file.rel, definitions: parsed.inlineDefinitions });
  }

  const merged = mergeInlineDefinitions(inlineEntries);
  if (merged.errors.length > 0) {
    for (const error of merged.errors) console.error(formatError(error));
    return 1;
  }
  const resolved = await resolveNotes({
    bookRoot,
    refs,
    inlineDefinitions: merged.definitions,
  });
  if (resolved.errors.length > 0) {
    for (const error of resolved.errors) console.error(formatError(error));
    return 1;
  }
  for (const warning of resolved.warnings) console.warn(`warning: ${warning}`);

  const { docx, jszip } = resolveDocx({
    bookRoot,
    scriptDir: import.meta.dirname,
    env,
  });
  const buffer = await buildDocxBuffer({
    docx,
    blocks,
    notes: resolved.notes,
    order: resolved.order,
    config,
  });

  const headings = blocks
    .filter((block) => block.kind === 'heading')
    .map((block) =>
      block.runs.filter((run) => run.kind === 'text').map((run) => run.text).join('')
    );
  const validation = await validateDocx({
    jszip,
    buffer,
    expected: { footnoteCount: resolved.order.length, headings },
  });
  if (validation.length > 0) {
    for (const error of validation) console.error(`error: validate: ${error}`);
    return 1;
  }

  await mkdir(path.dirname(outPath), { recursive: true });
  const tempPath = `${outPath}.tmp-${process.pid}`;
  await writeFile(tempPath, buffer);
  await rename(tempPath, outPath);

  console.log(`exported: ${outPath}`);
  const chapterCount = blocks.filter(
    (block) => block.kind === 'heading' && block.level === 1
  ).length;
  console.log(`chapters: ${chapterCount}`);
  console.log(`footnotes: ${resolved.order.length}`);
  console.log(`warnings: ${resolved.warnings.length}`);
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().then((code) => process.exit(code));
}
```

`resolveNotes` 需要 `readFile` 参数；可以省略，让 `notes.mjs` 直接用 `fs/promises`。

`main` 必须用 `try/catch` 包住 `ExportError`：打印 `formatError(error)` 并返回 1，不输出 stack trace。`parseArgs` 的用法错误单独返回 2。

错误格式：

```text
error: <code>: <message> (<file>:<line>)
```

- [ ] **Step 4: 运行，确认通过**

Run: `node --test scripts/tests/export-book.test.mjs`
Expected: 42 tests PASS。

Run:

```powershell
node examples\skills\book-export\scripts\export-book.mjs --book tests\fixtures\book-export --out $env:TEMP\book-export-smoke.docx --force
```

Expected: 输出 `exported:`、`chapters: 2`、`footnotes: 4`，退出 0。

- [ ] **Step 5: 提交**

```bash
git add -- examples/skills/book-export/scripts/export-book.mjs scripts/tests/export-book.test.mjs
git commit -m "feat(export): add book export cli and end-to-end tests"
```

---

## Task 7: Skill、配置参考与文档

**Files:**
- Create: `examples/skills/book-export/SKILL.md`
- Create: `examples/skills/book-export/references/export-config.md`
- Create: `docs/operations/2026-12-13-book-export-guide.md`
- Create: `docs/plans/v0.28.2/export-dogfooding.md`
- Create: `docs/plans/v0.28.2/validation.md`

- [ ] **Step 1: 写 SKILL.md**

````markdown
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

- 默认输出 `<book>/60_export/book.docx`。
- 已存在且没有 `--force` 时不覆盖。
- 首次运行会触发一次 `native.shell.run` 审批；这是现有监督模式边界。

## After running

1. 报告输出路径、章节数、脚注数、warning 数。
2. 有错误逐条展示，不自动重试、不补写注文。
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
````

- [ ] **Step 2: 写配置参考**

````markdown
# export.json 配置

配置文件可只写需要覆盖的字段；缺失字段用默认值；未知字段报错。

## 字段与默认值

| 字段 | 默认值 | 范围/类型 |
| --- | --- | --- |
| `fonts.body` | `宋体` | 非空字符串 |
| `fonts.heading` | `黑体` | 非空字符串 |
| `fonts.footnote` | `宋体` | 非空字符串 |
| `sizesPt.body` | `12` | 8–36 |
| `sizesPt.h1` | `18` | 8–36 |
| `sizesPt.h2` | `15` | 8–36 |
| `sizesPt.h3` | `13` | 8–36 |
| `sizesPt.footnote` | `9` | 8–36 |
| `lineSpacing` | `1.5` | 1.0–3.0 |
| `firstLineIndentChars` | `2` | 0–4 |
| `marginsCm.top` | `2.54` | 1–5 |
| `marginsCm.bottom` | `2.54` | 1–5 |
| `marginsCm.left` | `3.17` | 1–5 |
| `marginsCm.right` | `3.17` | 1–5 |
| `chapterPageBreak` | `true` | 布尔 |
| `blockquote.indentCm` | `0.75` | 0–3 |
| `blockquote.sizePt` | `10.5` | 8–36 |

## 单位

- 页边距/缩进：cm → twips（1cm = 567 twips）。
- 字号：pt → half-points（1pt = 2）。
- 行距：1.5 → 360 twips（240 × 1.5）。
- 首行缩进：`firstLineIndentChars × body 字号`，再换算 twips。

## 示例

```json
{
  "lineSpacing": 1.5,
  "chapterPageBreak": true,
  "fonts": { "body": "宋体", "heading": "黑体", "footnote": "宋体" }
}
```
````

- [ ] **Step 3: 写操作指南**

````markdown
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

## 配置

见 `references/export-config.md`。不写 `export.json` 时使用默认版式。

## 导出

```powershell
node <skill>/scripts/export-book.mjs --book <book> [--out <path>] [--config <path>] [--force]
```

- 默认输出 `<book>/60_export/book.docx`。
- 已存在且没有 `--force` 时不覆盖。
- 首次运行会触发一次 `native.shell.run` 审批。

## 失败处理

| 情况 | 行为 |
| --- | --- |
| 缺注且无内联定义 | 退出 1，列出 id 与位置 |
| 同一 id 多处引用 | 退出 1，列出位置 |
| 表格/图片/链接/代码块/HTML | 退出 1，列出文件:行号 |
| 配置未知字段/越界 | 退出 1，列出字段 |
| 输出已存在 | 拒绝；加 `--force` 覆盖 |
| 找不到 docx/jszip | 给出 `ZEN_DOCX_MODULE` 指引 |

## Word 检查清单

- A4、页边距符合配置。
- 正文宋体、标题黑体（或配置字体）。
- 脚注在页面底部，编号连续。
- H1 前分页。
- 引用块有缩进。
- 正文没有残留 `[^`。

## 版本边界

v0.28.2 只做正文 + 脚注；不做标题页、TOC、页码、PDF、表格、图片、链接、代码块。
````

- [ ] **Step 4: 跑夹具 dogfooding 并记录**

```powershell
node examples\skills\book-export\scripts\export-book.mjs --book tests\fixtures\book-export --out $env:TEMP\book-export-fixture.docx --force
```

Expected: `exported:`、`chapters: 2`、`footnotes: 4`、退出 0。

创建 `docs/plans/v0.28.2/export-dogfooding.md`：

```markdown
# v0.28.2 导出 Dogfooding

## 环境

- 日期：2026-12-13
- 夹具：`tests/fixtures/book-export`
- 真实书稿：无 / 有（路径）
- Word：可用 / 不可用

## 夹具导出

- 命令：
- 退出码：
- `exported:`：
- `chapters:`：
- `footnotes:`：
- ZIP 校验：PASS / FAIL

## 真实书稿检查

| 项 | 结果 |
| --- | --- |
| A4 / 页边距 | — |
| 字体 | — |
| 页底脚注、编号连续 | — |
| H1 分页 | — |
| 引用块缩进 | — |
| 无残留 `[^` | — |

## 结论

- [ ] PASS
- [ ] PARTIAL
- [x] BLOCKED（原因：无真实书稿 / 无 Word）
```

- [ ] **Step 5: 写验收记录**

创建 `docs/plans/v0.28.2/validation.md`：

```markdown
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
| `node --test scripts/tests/export-book.test.mjs` | | |
| `node scripts/probe-export-docx.mjs` | | |
| 夹具导出命令 | | |
| `zen skill catalog check book-export --json` | | 服务不可用则 BLOCKED |
| `git diff --check` | | 只列既存 scratch 告警 |

## 放行决定

- [ ] PASS：测试、探针、夹具导出、真实书稿 Word 检查全部通过。
- [x] PARTIAL：静态检查通过，真实书稿/Word dogfooding BLOCKED。
- [ ] BLOCKED：探针失败或缺少 docx 依赖。

## 备注

- 不改 Cargo 版本、不推送、不打标签。
- 真实书稿结果见 `export-dogfooding.md`。
```

- [ ] **Step 6: 提交**

```bash
git add -- examples/skills/book-export/SKILL.md examples/skills/book-export/references/export-config.md docs/operations/2026-12-13-book-export-guide.md docs/plans/v0.28.2/export-dogfooding.md docs/plans/v0.28.2/validation.md
git commit -m "docs(export): add book export skill guide and validation"
```

---

## Task 8: 收口验证

**Files:**
- Modify: `docs/plans/v0.28.2/validation.md`

- [ ] **Step 1: 运行全部验证**

```powershell
node --test scripts/tests/export-book.test.mjs
node scripts/probe-export-docx.mjs
node examples\skills\book-export\scripts\export-book.mjs --book tests\fixtures\book-export --out $env:TEMP\book-export-final.docx --force
git diff --check
```

Expected: 测试全绿；探针 `PROBE_OK`；导出退出 0；`git diff --check` 只报告既存 scratch 文件的空白问题（若有），不报告本任务文件。

- [ ] **Step 2: 更新验收记录**

把实际测试数、探针结果、导出输出、`zen skill catalog` 状态填入 `validation.md`；没有真实书稿/Word 时保持 `PARTIAL`，写明 `BLOCKED` 原因。

- [ ] **Step 3: 提交**

```bash
git add -- docs/plans/v0.28.2/validation.md
git commit -m "docs(export): record v0.28.2 export validation"
```

---

## Self-Review

**Spec coverage:**

- Word docx、原生脚注：Task 4 + Task 6。
- Skill + Node 脚本：Task 6 + Task 7。
- JSON 版式：Task 4 + Task 7。
- 正文 + 脚注、无 TOC/页码：Task 6 + Task 7 范围说明。
- Markdown 子集与显式报错：Task 2。
- sidecar 优先 + 内联回退：Task 3。
- 依赖复用 docx skill：Task 1。
- ZIP/XML 校验：Task 4。
- 夹具、dogfooding、文档：Task 5–8。

**Placeholder scan:** 计划中的 `<book>`、`<out>` 是 CLI 参数写法；`...` 只出现在 expected error 文本与代码注释中，不是未决需求。

**Type consistency:** `ExportError`、`resolveDocx`、`parseManuscript`、`resolveNotes`、`buildDocxBuffer`、`validateDocx`、`defaultConfig`、`validateConfig` 在任务间命名一致；`notes` Map 的 value 形状在 Task 3/4/6 一致。

