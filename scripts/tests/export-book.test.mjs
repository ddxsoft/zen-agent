import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cp, mkdtemp, mkdir, access, readFile, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import {
  ExportError,
  parseManuscript,
  parseInline,
} from '../../examples/skills/book-export/scripts/lib/markdown.mjs';
import {
  UNSUPPORTED_LINE_START,
  rejectUnsupportedLineStart,
} from '../../examples/skills/book-export/scripts/lib/unsupported.mjs';
import {
  mergeInlineDefinitions,
  parseNoteParagraphs,
  resolveNotes,
  stripFrontmatter,
} from '../../examples/skills/book-export/scripts/lib/notes.mjs';
import { resolveDocx } from '../../examples/skills/book-export/scripts/lib/docx-module.mjs';
import {
  buildDocxBuffer,
  defaultConfig,
  validateConfig,
  validateDocx,
} from '../../examples/skills/book-export/scripts/lib/build-docx.mjs';

const modules = resolveDocx({
  bookRoot: process.cwd(),
  scriptDir: import.meta.dirname,
});

function captureError(fn) {
  try {
    fn();
  } catch (error) {
    return error;
  }
  assert.fail('expected parseManuscript to throw');
}

/** 每个行首不支持构造：源码片段与期望错误码。markdown.mjs 与 notes.mjs 共用同一张表。 */
const LINE_START_CASES = [
  ['- 甲', 'unsupported_list'],
  ['* 甲', 'unsupported_list'],
  ['+ 甲', 'unsupported_list'],
  ['1. 第一项', 'unsupported_list'],
  ['2) 第二项', 'unsupported_list'],
  ['``` js 不是围栏', 'unsupported_code_fence'],
  ['~~~ 不是围栏', 'unsupported_code_fence'],
  ['`x`', 'unsupported_inline_code'],
  ['_斜体_', 'unsupported_underscore_emphasis'],
  ['~~删除~~', 'unsupported_strikethrough'],
  ['[文][ref]', 'unsupported_reference_link'],
  ['———', 'unsupported_thematic_break'],
  ['~~~', 'unsupported_code_fence'],
  ['#标题', 'unsupported_heading_form'],
  ['#', 'unsupported_heading_form'],
];

function assertLineStartError(error, { code, file, line }) {
  assert.equal(error instanceof ExportError, true, `expected ExportError, got ${error}`);
  assert.equal(error.code, code);
  assert.equal(error.location.file, file);
  assert.equal(error.location.line, line);
  assert.match(error.message, new RegExp(`${file.replace(/[.\/]/g, '\\$&')}:${line}`));
}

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
  const tableError = captureError(() =>
    parseManuscript('# 标题\n\n| a | b |\n| --- | --- |', 'ch01.md')
  );
  assert.equal(tableError instanceof ExportError, true);
  assert.equal(tableError.code, 'unsupported_table');
  assert.equal(tableError.location.line, 3);
  assert.match(tableError.message, /ch01\.md:3/);
  const noPipeTable = captureError(() =>
    parseManuscript('a | b\n--- | ---', 'ch01.md')
  );
  assert.equal(noPipeTable.code, 'unsupported_table');
  assert.equal(noPipeTable.location.line, 2);
  assert.match(noPipeTable.message, /ch01\.md:2/);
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

test('rejects malformed footnote references with code and line', () => {
  for (const reference of ['[^注1]', '[^a b]', '[^]']) {
    const error = captureError(() =>
      parseManuscript(`正文${reference}。`, 'ch01.md')
    );
    assert.equal(error instanceof ExportError, true);
    assert.equal(error.code, 'invalid_footnote_reference');
    assert.equal(error.location.line, 1);
    assert.match(error.message, /ch01\.md:1/);
  }

  const multiline = captureError(() =>
    parseManuscript('第一行\n第二行[^注1]', 'ch01.md')
  );
  assert.equal(multiline.code, 'invalid_footnote_reference');
  assert.equal(multiline.location.line, 2);
  assert.match(multiline.message, /ch01\.md:2/);
});

test('rejects malformed and empty footnote definitions', () => {
  const malformed = captureError(() =>
    parseManuscript('正文[^a]。\n\n[^注1]: 注。', 'ch01.md')
  );
  assert.equal(malformed.code, 'invalid_footnote_reference');
  assert.equal(malformed.location.line, 3);
  assert.match(malformed.message, /ch01\.md:3/);

  const empty = captureError(() =>
    parseManuscript('正文[^a]。\n\n[^a]:', 'ch01.md')
  );
  assert.equal(empty.code, 'empty_footnote_definition');
  assert.equal(empty.location.line, 3);
  assert.match(empty.message, /ch01\.md:3/);
});

test('rejects unsupported syntax inside footnote definition bodies', () => {
  const link = captureError(() =>
    parseManuscript('正文[^a]。\n\n[^a]: 见[链接](https://example.com)。', 'ch01.md')
  );
  assert.equal(link.code, 'unsupported_link');
  assert.equal(link.location.line, 3);
  assert.match(link.message, /ch01\.md:3/);

  const nested = captureError(() =>
    parseManuscript('正文[^a]。\n\n[^a]: 见[^b]。', 'ch01.md')
  );
  assert.equal(nested.code, 'invalid_footnote_reference');
  assert.equal(nested.location.line, 3);
});

test('keeps prose pipes as paragraph text', () => {
  const result = parseManuscript('A|B|C 是三种方案。', 'ch01.md');
  assert.equal(result.blocks.length, 1);
  assert.equal(result.blocks[0].kind, 'paragraph');
  assert.equal(
    result.blocks[0].runs.map((run) => run.text).join(''),
    'A|B|C 是三种方案。'
  );
});

test('rejects thematic break and tilde code fence', () => {
  const breakError = captureError(() =>
    parseManuscript('# 标题\n\n正文\n\n---\n\n后文', 'ch01.md')
  );
  assert.equal(breakError.code, 'unsupported_thematic_break');
  assert.equal(breakError.location.line, 5);
  assert.match(breakError.message, /ch01\.md:5/);

  const fenceError = captureError(() =>
    parseManuscript('# 标题\n\n~~~js\nx\n~~~', 'ch01.md')
  );
  assert.equal(fenceError.code, 'unsupported_code_fence');
  assert.equal(fenceError.location.line, 3);
});

test('rejects raw html with file and line', () => {
  const error = captureError(() =>
    parseManuscript('# 标题\n\n<div>块</div>', 'ch01.md')
  );
  assert.equal(error.code, 'unsupported_html');
  assert.equal(error.location.line, 3);
  assert.match(error.message, /ch01\.md:3/);
});

test('parseInline keeps unmatched asterisks literal and emits warning', () => {
  const result = parseInline('未配对的 **文本', { file: 'ch01.md', line: 1 });
  assert.equal(result.runs[0].text, '未配对的 **文本');
  assert.equal(result.warnings.length, 1);
});

test('attributes unmatched emphasis warning to the offending line', () => {
  const result = parseManuscript('第一行\n第二行\n第三行 **未配对', 'ch01.md');
  assert.equal(result.warnings.length, 1);
  assert.match(result.warnings[0], /ch01\.md:3/);
});

test('parses footnote refs inside emphasis delimiters', () => {
  const bold = parseManuscript('**重点[^1]**的说明。', 'ch01.md').blocks[0].runs;
  assert.equal(bold.some((r) => r.kind === 'footnoteRef' && r.id === '1'), true);
  assert.equal(bold.some((r) => r.kind === 'text' && r.bold && r.text === '重点'), true);
  assert.equal(bold.every((r) => r.kind !== 'text' || r.italic !== true), true);

  const italic = parseManuscript('*斜体[^b]*', 'ch01.md').blocks[0].runs;
  assert.equal(italic.some((r) => r.kind === 'footnoteRef' && r.id === 'b'), true);
  assert.equal(italic.some((r) => r.kind === 'text' && r.italic && r.text === '斜体'), true);

  const both = parseManuscript('***粗斜[^c]***', 'ch01.md').blocks[0].runs;
  assert.equal(both.some((r) => r.kind === 'footnoteRef' && r.id === 'c'), true);
  assert.equal(
    both.some((r) => r.kind === 'text' && r.bold && r.italic && r.text === '粗斜'),
    true
  );

  const multiline = parseManuscript('第一行\n**重点[^d]**', 'ch01.md');
  const ref = multiline.blocks[0].runs.find((r) => r.kind === 'footnoteRef');
  assert.equal(ref.location.line, 2);
});

test('rejects invalid footnote references inside emphasis', () => {
  for (const source of ['**重点[^注1]**', '*斜体[^a b]*', '***粗斜[^]***']) {
    const error = captureError(() =>
      parseManuscript(`${source}的说明。`, 'ch01.md')
    );
    assert.equal(error instanceof ExportError, true);
    assert.equal(error.code, 'invalid_footnote_reference');
    assert.equal(error.location.line, 1);
    assert.match(error.message, /ch01\.md:1/);
  }
});

test('rejects thematic breaks in dash underscore and star forms', () => {
  for (const breaker of ['---', '***', '___', '- - -', '* * *']) {
    const error = captureError(() =>
      parseManuscript(`正文\n\n${breaker}\n\n后文`, 'ch01.md')
    );
    assert.equal(error instanceof ExportError, true);
    assert.equal(error.code, 'unsupported_thematic_break');
    assert.equal(error.location.line, 3);
    assert.match(error.message, /ch01\.md:3/);
  }
});

test('accepts full-width colon only immediately after footnote id', () => {
  const defined = parseManuscript('正文[^a]。\n\n[^a]：注文。', 'ch01.md');
  assert.equal(defined.inlineDefinitions.get('a').text, '注文。');

  const notDefinition = parseManuscript('正文[^a]。\n\n[^a] : 注文。', 'ch01.md');
  assert.equal(notDefinition.inlineDefinitions.size, 0);
  const lastRuns = notDefinition.blocks.at(-1).runs;
  assert.equal(lastRuns.some((r) => r.kind === 'footnoteRef' && r.id === 'a'), true);
  assert.equal(
    lastRuns.some((r) => r.kind === 'text' && r.text === ' : 注文。'),
    true
  );
});

test('normalizes BOM and CRLF line endings', () => {
  const result = parseManuscript('\uFEFF# 标题\r\n\r\n正文\r\n', 'ch01.md');
  assert.equal(result.blocks.length, 2);
  assert.equal(result.blocks[0].kind, 'heading');
  assert.equal(result.blocks[0].runs[0].text, '标题');
  assert.equal(result.blocks[1].kind, 'paragraph');
  assert.equal(result.blocks[1].runs[0].text, '正文');
});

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

test('mergeInlineDefinitions reports cross-file duplicate ids', () => {
  const merged = mergeInlineDefinitions([
    {
      file: 'ch01.md',
      definitions: new Map([
        ['a', { text: '一。', location: { file: 'ch01.md', line: 9 } }],
      ]),
    },
    {
      file: 'ch02.md',
      definitions: new Map([
        ['a', { text: '二。', location: { file: 'ch02.md', line: 5 } }],
      ]),
    },
  ]);
  assert.equal(merged.errors.length, 1);
  assert.equal(merged.errors[0] instanceof ExportError, true);
  assert.equal(merged.errors[0].code, 'duplicate_inline_definition');
  assert.match(merged.errors[0].message, /ch01\.md:9/);
  assert.match(merged.errors[0].message, /ch02\.md:5/);
  assert.equal(merged.definitions.get('a').text, '一。');
});

test('rejects every unsupported construct in sidecar note bodies', async () => {
  const cases = [
    ['> 引用一段话。', 'unsupported_blockquote'],
    ['| a | b |', 'unsupported_table'],
    ['![图](a.png)', 'unsupported_image'],
    ['[链接](https://example.com)', 'unsupported_link'],
    ['```js', 'unsupported_code_fence'],
    ['<div>块</div>', 'unsupported_html'],
    ['## 小标题', 'unsupported_heading'],
    ['---', 'unsupported_thematic_break'],
    ['见[^b]。', 'invalid_footnote_reference'],
  ];
  for (const [body, code] of cases) {
    const root = await makeBook({ '40_notes/a.md': `---\nid: a\n---\n\n${body}\n` });
    const result = await resolveNotes({
      bookRoot: root,
      refs: [{ id: 'a', location: { file: 'ch01.md', line: 1 } }],
      inlineDefinitions: new Map(),
    });
    assert.equal(
      result.errors.length,
      1,
      `${code} expected one error, got ${result.errors.map((e) => e.code).join(',')}`
    );
    assertLineStartError(result.errors[0], { code, file: '40_notes/a.md', line: 5 });
    assert.equal(result.notes.has('a'), false);
    await rm(root, { recursive: true, force: true });
  }
});

test('shared inventory covers every code used by note body rejection', () => {
  const codes = new Set(UNSUPPORTED_LINE_START.map((construct) => construct.code));
  for (const code of [
    'unsupported_code_fence',
    'unsupported_inline_code',
    'unsupported_blockquote',
    'unsupported_table',
    'unsupported_thematic_break',
    'unsupported_heading_form',
    'unsupported_image',
    'unsupported_link',
    'unsupported_html',
    'unsupported_list',
    'unsupported_underscore_emphasis',
    'unsupported_strikethrough',
    'unsupported_reference_link',
  ]) {
    assert.equal(codes.has(code), true, `inventory is missing ${code}`);
  }
});

test('rejects every line-start construct in manuscripts with file and line', () => {
  for (const [source, code] of LINE_START_CASES) {
    const manuscript = captureError(() =>
      parseManuscript(`# 第一章\n\n正文。\n\n${source}\n\n后文。`, '30_draft/ch01/01.md')
    );
    assertLineStartError(manuscript, { code, file: '30_draft/ch01/01.md', line: 5 });
  }
});

test('rejects mid-line headings and lists in manuscripts', () => {
  // 旧行为：`1. 第一项` / `2. 第二项` 被软换行拼成同一段——必须报错而不是焊接。
  const list = captureError(() =>
    parseManuscript('# 第一章\n\n1. 第一项\n2. 第二项', 'ch01.md')
  );
  assertLineStartError(list, { code: 'unsupported_list', file: 'ch01.md', line: 3 });

  const bullet = captureError(() => parseManuscript('前文\n- 甲', 'ch01.md'));
  assertLineStartError(bullet, { code: 'unsupported_list', file: 'ch01.md', line: 2 });

  const heading = captureError(() =>
    parseManuscript('# 第一章\n\n这一行## 标题', 'ch01.md')
  );
  assertLineStartError(heading, { code: 'unsupported_heading_form', file: 'ch01.md', line: 3 });

  const blockquoted = captureError(() =>
    parseManuscript('> 引用\n> - 甲', 'ch01.md')
  );
  assertLineStartError(blockquoted, { code: 'unsupported_list', file: 'ch01.md', line: 2 });
});

test('rejects underscore emphasis, inline code, strikethrough and reference links', () => {
  for (const [source, code] of [
    ['这是_斜体_说明。', 'unsupported_underscore_emphasis'],
    ['这是 `x` 说明。', 'unsupported_inline_code'],
    ['这是~~删除~~说明。', 'unsupported_strikethrough'],
    ['见[文][ref]说明。', 'unsupported_reference_link'],
    ['[文][]说明。', 'unsupported_reference_link'],
  ]) {
    const error = captureError(() =>
      parseManuscript(`# 第一章\n\n${source}`, 'ch01.md')
    );
    assertLineStartError(error, { code, file: 'ch01.md', line: 3 });
  }
});

test('rejects mid-line headings and lists inside note bodies', async () => {
  for (const [body, code] of [
    ['这一行## 标题', 'unsupported_heading_form'],
    ['- 项', 'unsupported_list'],
    ['1. 第一项', 'unsupported_list'],
  ]) {
    const root = await makeBook({ '40_notes/a.md': `---\nid: a\n---\n\n${body}\n` });
    const result = await resolveNotes({
      bookRoot: root,
      refs: [{ id: 'a', location: { file: 'ch01.md', line: 1 } }],
      inlineDefinitions: new Map(),
    });
    assert.equal(result.errors.length, 1, body);
    assertLineStartError(result.errors[0], { code, file: '40_notes/a.md', line: 5 });
    await rm(root, { recursive: true, force: true });
  }
});

test('rejects line-start constructs through parseNoteParagraphs directly', () => {
  for (const [source, code] of LINE_START_CASES) {
    const error = captureError(() =>
      parseNoteParagraphs(`注文。\n\n${source}`, '40_notes/a.md', 1)
    );
    assertLineStartError(error, { code, file: '40_notes/a.md', line: 3 });
  }
});

test('duplicate reference message lists every location', async () => {
  const root = await makeBook({});
  const result = await resolveNotes({
    bookRoot: root,
    refs: [
      { id: 'a', location: { file: 'ch01.md', line: 1 } },
      { id: 'a', location: { file: 'ch02.md', line: 7 } },
    ],
    inlineDefinitions: new Map([
      ['a', { text: '注。', location: { file: 'ch01.md', line: 9 } }],
    ]),
  });
  const duplicate = result.errors.find((e) => e.code === 'duplicate_reference');
  assert.equal(duplicate instanceof ExportError, true);
  assert.match(duplicate.message, /ch01\.md:1/);
  assert.match(duplicate.message, /ch02\.md:7/);
  assert.equal(duplicate.location.file, 'ch02.md');
  assert.equal(duplicate.location.line, 7);
  await rm(root, { recursive: true, force: true });
});

test('keeps first-appearance order for repeated references', async () => {
  const root = await makeBook({});
  const result = await resolveNotes({
    bookRoot: root,
    refs: [
      { id: 'b', location: { file: 'ch01.md', line: 1 } },
      { id: 'a', location: { file: 'ch01.md', line: 2 } },
      { id: 'b', location: { file: 'ch01.md', line: 3 } },
    ],
    inlineDefinitions: new Map([
      ['a', { text: '甲。', location: { file: 'ch01.md', line: 10 } }],
      ['b', { text: '乙。', location: { file: 'ch01.md', line: 11 } }],
    ]),
  });
  assert.deepEqual(result.order, ['b', 'a']);
  assert.equal(result.notes.size, 2);
  assert.equal(result.notes.get('b').source, 'inline');
  assert.equal(result.notes.get('a').source, 'inline');
  assert.equal(result.errors.some((e) => e.code === 'duplicate_reference'), true);
  await rm(root, { recursive: true, force: true });
});

test('empty inline definition is an empty_note, not an empty paragraph', async () => {
  const root = await makeBook({});
  for (const text of ['', '   ', '\n\n']) {
    const result = await resolveNotes({
      bookRoot: root,
      refs: [{ id: 'a', location: { file: 'ch01.md', line: 1 } }],
      inlineDefinitions: new Map([
        ['a', { text, location: { file: 'ch01.md', line: 9 } }],
      ]),
    });
    assert.equal(result.errors.some((e) => e.code === 'empty_note'), true);
    assert.equal(result.notes.has('a'), false);
  }
  await rm(root, { recursive: true, force: true });
});

test('stripFrontmatter strips a leading BOM', () => {
  const result = stripFrontmatter('\uFEFF---\nid: a\n---\n\n正文');
  assert.equal(result.hasFrontmatter, true);
  assert.equal(result.body, '\n正文');
});

test('stripFrontmatter handles empty frontmatter', () => {
  const result = stripFrontmatter('---\n---\n\n正文');
  assert.equal(result.hasFrontmatter, true);
  assert.equal(result.body, '\n正文');
});

test('stripFrontmatter handles closing fence at EOF without newline', () => {
  const result = stripFrontmatter('---\nid: a\n---');
  assert.equal(result.hasFrontmatter, true);
  assert.equal(result.body, '');
});

test('mergeInlineDefinitions throws ExportError for malformed entries', () => {
  const malformed = [
    null,
    {},
    { file: 'a.md' },
    { file: 'a.md', definitions: null },
    { file: 'a.md', definitions: new Map([['a', null]]) },
    {
      file: 'a.md',
      definitions: new Map([['a', { location: { file: 'a.md', line: 1 } }]]),
    },
    {
      file: 'a.md',
      definitions: new Map([['a', { text: '注。', location: { line: 1 } }]]),
    },
  ];
  for (const entry of malformed) {
    assert.throws(
      () => mergeInlineDefinitions([entry]),
      (error) =>
        error instanceof ExportError &&
        error.code === 'invalid_inline_definitions',
      `expected ExportError for ${JSON.stringify(entry)}`
    );
  }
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

test('emphasized heading text still passes heading validation', async () => {
  const parsed = parseManuscript('# **第一章**\n\n正文。', 'ch01.md');
  assert.equal(parsed.blocks[0].kind, 'heading');
  const buffer = await buildDocxBuffer({
    docx: modules.docx,
    blocks: parsed.blocks,
    notes: new Map(),
    order: [],
    config: defaultConfig(),
  });
  const errors = await validateDocx({
    jszip: modules.jszip,
    buffer,
    expected: { footnoteCount: 0, headings: ['第一章'] },
  });
  assert.deepEqual(errors, []);
});

test('validateDocx names an emphasized heading that is missing', async () => {
  const parsed = parseManuscript('正文。', 'ch01.md');
  const buffer = await buildDocxBuffer({
    docx: modules.docx,
    blocks: parsed.blocks,
    notes: new Map(),
    order: [],
    config: defaultConfig(),
  });
  const errors = await validateDocx({
    jszip: modules.jszip,
    buffer,
    expected: { footnoteCount: 0, headings: ['第一章'] },
  });
  assert.deepEqual(errors, ['heading "第一章" missing from document.xml']);
});

test('buildDocxBuffer rejects repeated references by default', async () => {
  const parsed = parseManuscript('# 第一章\n\n正文[^a]再次[^a]。', 'ch01.md');
  await assert.rejects(
    buildDocxBuffer({
      docx: modules.docx,
      blocks: parsed.blocks,
      notes: new Map([['a', { paragraphs: [[{ kind: 'text', text: '注' }]], source: 'inline' }]]),
      order: ['a'],
      config: defaultConfig(),
    }),
    (error) => error instanceof ExportError && error.code === 'duplicate_reference'
  );
});

test('validateDocx compares distinct reference ids to the expected count', async () => {
  const parsed = parseManuscript('# 第一章\n\n正文[^a]再次[^a]。', 'ch01.md');
  const buffer = await buildDocxBuffer({
    docx: modules.docx,
    blocks: parsed.blocks,
    notes: new Map([['a', { paragraphs: [[{ kind: 'text', text: '注' }]], source: 'inline' }]]),
    order: ['a'],
    config: defaultConfig(),
    allowRepeatedReferences: true,
  });
  const errors = await validateDocx({
    jszip: modules.jszip,
    buffer,
    expected: { footnoteCount: 1, headings: ['第一章'] },
  });
  assert.deepEqual(errors, []);
});

test('validateDocx counts reference occurrences in the mismatch message', async () => {
  const parsed = parseManuscript('# 第一章\n\n正文[^a]再次[^a]。', 'ch01.md');
  const buffer = await buildDocxBuffer({
    docx: modules.docx,
    blocks: parsed.blocks,
    notes: new Map([['a', { paragraphs: [[{ kind: 'text', text: '注' }]], source: 'inline' }]]),
    order: ['a'],
    config: defaultConfig(),
    allowRepeatedReferences: true,
  });
  const errors = await validateDocx({
    jszip: modules.jszip,
    buffer,
    expected: { footnoteCount: 2, headings: ['第一章'] },
  });
  assert.equal(errors.length, 1);
  assert.match(errors[0], /footnote count mismatch: expected 2, found 2 reference/);
  assert.match(errors[0], /2 reference\(s\) and 1 footnote\(s\)/);
  assert.match(errors[0], /1 distinct reference id/);
});

test('buildDocxBuffer reports a missing note once, before rendering', async () => {
  const parsed = parseManuscript('# 第一章\n\n正文[^a]。', 'ch01.md');
  await assert.rejects(
    buildDocxBuffer({
      docx: modules.docx,
      blocks: parsed.blocks,
      notes: new Map(),
      order: ['a'],
      config: defaultConfig(),
    }),
    (error) => {
      assert.equal(error instanceof ExportError, true);
      assert.equal(error.code, 'missing_note');
      assert.equal((error.message.match(/\[\^a\]/g) ?? []).length, 1);
      assert.doesNotMatch(error.message, /;/);
      return true;
    }
  );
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

  const fractional = validateConfig({ firstLineIndentChars: 1.5 });
  assert.equal(fractional.errors.length, 1);
  assert.match(fractional.errors[0], /integer/);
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

test('preserves italics and bold-italic when packing docx runs', async () => {
  const parsed = parseManuscript('*斜体* 与 ***粗斜体***。', 'ch01.md');
  const buffer = await buildDocxBuffer({
    docx: modules.docx,
    blocks: parsed.blocks,
    notes: new Map(),
    order: [],
    config: defaultConfig(),
  });
  const zip = await modules.jszip.loadAsync(buffer);
  const xml = await zip.file('word/document.xml').async('string');
  const runs = [...xml.matchAll(/<w:r\b[^>]*>[\s\S]*?<\/w:r>/g)].map((match) => match[0]);
  const italicRun = runs.find((run) => run.includes('>斜体<'));
  const boldItalicRun = runs.find((run) => run.includes('>粗斜体<'));
  assert.ok(italicRun, 'italic run is missing from document.xml');
  assert.ok(boldItalicRun, 'bold-italic run is missing from document.xml');
  assert.match(italicRun, /<w:i\/>/);
  assert.doesNotMatch(italicRun, /<w:b\/>/);
  assert.match(boldItalicRun, /<w:b\/>/);
  assert.match(boldItalicRun, /<w:i\/>/);
});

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
  for (const [caseName, mutation, pattern] of [
    ['heading', '# 标题[^x]\n', /footnote in heading/],
    ['duplicate', '\n\n再次引用[^ch01-001]。\n', /duplicate (?:footnote )?reference/],
    ['empty', '', /empty note/],
  ]) {
    const root = await copyFixture();
    if (caseName === 'heading') {
      const file = path.join(root, '30_draft', 'ch01', '01.md');
      await writeFile(file, (await readFile(file, 'utf8')) + '\n' + mutation, 'utf8');
    } else if (caseName === 'duplicate') {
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
  assert.match(result.stdout + result.stderr, /ZEN_DOCX_MODULE/);
  await rm(root, { recursive: true, force: true });
});

test('cli reports output_write without a stack trace when out cannot be created', async () => {
  const root = await copyFixture();
  const blocker = path.join(root, 'blocked');
  await writeFile(blocker, 'not a directory', 'utf8');
  const out = path.join(blocker, 'book.docx');
  const result = runCli(['--book', root, '--out', out, '--force']);
  assert.equal(result.status, 1);
  assert.match(result.stdout + result.stderr, /error: output_write/);
  assert.doesNotMatch(result.stdout + result.stderr, /^ {4}at /m);
  await rm(root, { recursive: true, force: true });
});

test('cli rejects line-start constructs end to end without writing output', async () => {
  for (const [mutation, pattern] of [
    ['\n1. 第一项\n2. 第二项\n', /unsupported_list/],
    ['\n- 甲\n', /unsupported_list/],
    ['\n这是_斜体_说明。\n', /unsupported_underscore_emphasis/],
    ['\n#没有空格\n', /unsupported_heading_form/],
  ]) {
    const root = await copyFixture();
    const file = path.join(root, '30_draft', 'ch02', '01.md');
    await writeFile(file, (await readFile(file, 'utf8')) + mutation, 'utf8');
    const out = path.join(root, 'out', 'book.docx');
    const result = runCli(['--book', root, '--out', out]);
    assert.equal(result.status, 1, result.stdout + result.stderr);
    assert.match(result.stderr, pattern);
    assert.match(result.stderr, /30_draft\/ch02\/01\.md:\d+/);
    await assert.rejects(readFile(out));
    await rm(root, { recursive: true, force: true });
  }
});

test('cli rejects line-start lists and lines inside note bodies end to end', async () => {
  const root = await copyFixture();
  const note = path.join(root, '40_notes', 'ch01-003.md');
  await writeFile(
    note,
    `${await readFile(note, 'utf8')}\n这一行## 标题\n`,
    'utf8'
  );
  const out = path.join(root, 'out', 'book.docx');
  const result = runCli(['--book', root, '--out', out]);
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.match(result.stderr, /unsupported_heading_form/);
  assert.match(result.stderr, /40_notes\/ch01-003\.md:9/);
  await assert.rejects(readFile(out));
  await rm(root, { recursive: true, force: true });
});

test('cli validates an emphasized chapter heading', async () => {
  const root = await copyFixture();
  await writeFile(
    path.join(root, '30_draft', 'ch02', '01.md'),
    (await readFile(path.join(root, '30_draft', 'ch02', '01.md'), 'utf8')).replace(
      '# 第二章',
      '# **第二章**'
    ),
    'utf8'
  );
  const out = path.join(root, 'out', 'book.docx');
  const result = runCli(['--book', root, '--out', out]);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /chapters: 2/);
  await rm(root, { recursive: true, force: true });
});

test('cli warns about an empty chapter file and still exits 0', async () => {
  const root = await copyFixture();
  await writeFile(path.join(root, '30_draft', 'ch03-empty.md'), '', 'utf8');
  const out = path.join(root, 'out', 'book.docx');
  const result = runCli(['--book', root, '--out', out]);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /warning: empty chapter 30_draft\/ch03-empty\.md/);
  assert.match(result.stdout, /warnings: 2/);
  await access(out);
  await rm(root, { recursive: true, force: true });
});

test('cli output_write names the mkdir target and stage', async () => {
  const root = await copyFixture();
  const blocker = path.join(root, 'blocked');
  await writeFile(blocker, 'not a directory', 'utf8');
  const out = path.join(blocker, 'nested', 'book.docx');
  const result = runCli(['--book', root, '--out', out, '--force']);
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.match(result.stderr, /error: output_write: mkdir failed:/);
  assert.ok(
    result.stderr.includes(blocker),
    `expected failing mkdir target in stderr, got: ${result.stderr}`
  );
  assert.doesNotMatch(result.stdout + result.stderr, /^ {4}at /m);
  await rm(root, { recursive: true, force: true });
});

test('cli usage error exits 2 with a usage line', () => {
  const result = runCli([]);
  assert.equal(result.status, 2);
  assert.match(result.stdout + result.stderr, /usage: export-book\.mjs/);
});

test('cli exports to default out path and prints summary', async () => {
  const root = await copyFixture();
  const result = runCli(['--book', root]);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  await access(path.join(root, '60_export', 'book.docx'));
  assert.match(result.stdout, /exported: /);
  assert.match(result.stdout, /chapters: 2/);
  assert.match(result.stdout, /footnotes: 4/);
  assert.match(result.stdout, /warnings: 1/);
  await rm(root, { recursive: true, force: true });
});

test('cli rejects an explicit missing config instead of using defaults', async () => {
  const root = await copyFixture();
  const config = path.join(root, '00_meta', 'missing-export.json');
  const out = path.join(root, '60_export', 'book.docx');
  const result = runCli(['--book', root, '--config', config]);
  assert.equal(result.status, 1);
  assert.match(result.stdout + result.stderr, /config_missing/);
  await assert.rejects(readFile(out));
  await rm(root, { recursive: true, force: true });
});
