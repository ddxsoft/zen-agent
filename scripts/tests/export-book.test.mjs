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
