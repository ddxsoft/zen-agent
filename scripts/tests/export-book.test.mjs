import test from 'node:test';
import assert from 'node:assert/strict';
import {
  ExportError,
  parseManuscript,
  parseInline,
} from '../../examples/skills/book-export/scripts/lib/markdown.mjs';

function captureError(fn) {
  try {
    fn();
  } catch (error) {
    return error;
  }
  assert.fail('expected parseManuscript to throw');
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
