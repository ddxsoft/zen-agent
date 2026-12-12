import { ExportError } from './docx-module.mjs';

export { ExportError };

// 只支持设计约定的 Markdown 子集；越界语法一律抛 ExportError，不生成半成品。

const ASCII_CHAR = /[\x20-\x7E]/;
const FENCE_LINE = /^\s*(?:```|~~~)/;
const HEADING_LINE = /^(#{1,6})[ \t]+(.*)$/;
const BLOCKQUOTE_LINE = /^ {0,3}> ?(.*)$/;
const DEFINITION_LINE = /^ {0,3}\[\^([A-Za-z0-9_-]+)\]:[ \t]*(.*)$/;
const IMAGE_INLINE = /!\[[^\]]*\]/;
const LINK_INLINE = /\[[^\]]*\]\([^)]*\)/;
const HTML_TAG = /<\/?[A-Za-z][A-Za-z0-9-]*(?:\s[^>]*)?>/;
// GFM 表格分隔行，即使没有首尾竖线也算表格。
const TABLE_DELIMITER = /^\s*\|?(?:\s*:?-{3,}:?\s*\|)+\s*:?-{3,}:?\s*\|?\s*$/;
const INLINE_TOKEN = /(\*\*\*[^*]+\*\*\*|\*\*[^*]+\*\*|\*[^*]+\*|\[\^[A-Za-z0-9_-]+\])/g;

const FALLBACK_LOCATION = { file: '<inline>', line: 1 };

function locationOf(file, line) {
  return { file, line };
}

function invalid(code, detail, location) {
  return new ExportError(
    code,
    `${detail} at ${location.file}:${location.line}`,
    location
  );
}

/** 软换行：两侧都是 ASCII 时才补空格，中文直接相连。 */
function joinLines(items) {
  let text = '';
  const starts = [];
  for (const item of items) {
    const needsSpace =
      text !== '' &&
      ASCII_CHAR.test(text.at(-1)) &&
      ASCII_CHAR.test(item.text[0] ?? '');
    if (needsSpace) text += ' ';
    starts.push({ index: text.length, line: item.line });
    text += item.text;
  }
  const lineAt = (index) => {
    let line = items[0].line;
    for (const start of starts) {
      if (start.index > index) break;
      line = start.line;
    }
    return line;
  };
  return { text, lineAt };
}

/**
 * 解析一段行内文本。
 * location 是段落起点；lineAt 可选，用于把脚注引用定位到具体行。
 */
export function parseInline(text, location = FALLBACK_LOCATION, lineAt = null) {
  const runs = [];
  const warnings = [];
  const source = String(text ?? '');

  const pushText = (value) => {
    if (value !== '') runs.push({ kind: 'text', text: value });
  };

  // 未配对的星号按字面保留，只告警，不阻断导出。
  const pushLiteral = (value) => {
    if (value === '') return;
    if (value.includes('*')) {
      warnings.push(
        `unmatched emphasis marker at ${location.file}:${location.line}`
      );
    }
    pushText(value);
  };

  let cursor = 0;
  for (const match of source.matchAll(INLINE_TOKEN)) {
    const index = match.index;
    pushLiteral(source.slice(cursor, index));
    const token = match[0];
    if (token.startsWith('[^')) {
      const line = lineAt ? lineAt(index) : location.line;
      runs.push({
        kind: 'footnoteRef',
        id: token.slice(2, -1),
        location: { file: location.file, line },
      });
    } else if (token.startsWith('***')) {
      runs.push({ kind: 'text', text: token.slice(3, -3), bold: true, italic: true });
    } else if (token.startsWith('**')) {
      runs.push({ kind: 'text', text: token.slice(2, -2), bold: true });
    } else {
      runs.push({ kind: 'text', text: token.slice(1, -1), italic: true });
    }
    cursor = index + token.length;
  }
  pushLiteral(source.slice(cursor));

  return { runs, warnings };
}

/** 段落/引用块内不允许的块级或行内语法。 */
function rejectUnsupported(content, location) {
  if (!content) return;
  const pipes = (content.match(/\|/g) ?? []).length;
  if (/^\s*\|/.test(content) || pipes >= 2 || TABLE_DELIMITER.test(content)) {
    throw invalid('unsupported_table', 'unsupported table', location);
  }
  if (IMAGE_INLINE.test(content)) {
    throw invalid('unsupported_image', 'unsupported image', location);
  }
  if (LINK_INLINE.test(content)) {
    throw invalid('unsupported_link', 'unsupported link', location);
  }
  if (HTML_TAG.test(content)) {
    throw invalid('unsupported_html', 'unsupported html', location);
  }
}

export function parseManuscript(text, fileLabel) {
  const blocks = [];
  const inlineDefinitions = new Map();
  const warnings = [];

  const source = String(text ?? '')
    .replace(/^\uFEFF/, '')
    .replace(/\r\n?/g, '\n');
  const lines = source.split('\n');

  let paragraph = null;
  let quote = null;
  let seenContent = false;

  const flushParagraph = () => {
    if (!paragraph) return;
    const items = paragraph;
    paragraph = null;
    const location = locationOf(fileLabel, items[0].line);
    const { text: joined, lineAt } = joinLines(items);
    const inline = parseInline(joined, location, lineAt);
    warnings.push(...inline.warnings);
    blocks.push({ kind: 'paragraph', runs: inline.runs, location });
  };

  const flushQuote = () => {
    if (!quote) return;
    const items = quote;
    quote = null;
    const location = locationOf(fileLabel, items[0].line);
    const { text: joined, lineAt } = joinLines(items);
    const inline = parseInline(joined, location, lineAt);
    warnings.push(...inline.warnings);
    blocks.push({ kind: 'blockquote', runs: inline.runs, location });
  };

  for (let index = 0; index < lines.length; index++) {
    const raw = lines[index];
    const lineNumber = index + 1;
    const location = locationOf(fileLabel, lineNumber);
    const line = raw.trimEnd();

    if (line.trim() === '') {
      flushParagraph();
      flushQuote();
      continue;
    }

    // 正文文件不支持 frontmatter：第一个非空行是 --- 即报错。
    if (!seenContent) {
      seenContent = true;
      if (line.trim() === '---') {
        throw invalid('frontmatter', 'unsupported frontmatter', location);
      }
    }

    const quoteMatch = BLOCKQUOTE_LINE.exec(line);
    const content = quoteMatch ? quoteMatch[1] : line;

    if (FENCE_LINE.test(content)) {
      throw invalid(
        'unsupported_code_fence',
        'unsupported code fence',
        location
      );
    }

    // [^id]: 定义必须在行首，引号行里不算定义。
    if (!quoteMatch) {
      const definition = DEFINITION_LINE.exec(line);
      if (definition) {
        flushParagraph();
        flushQuote();
        const [, id, body] = definition;
        if (inlineDefinitions.has(id)) {
          throw invalid(
            'duplicate_inline_definition',
            `duplicate inline footnote definition [^${id}]`,
            location
          );
        }
        inlineDefinitions.set(id, { text: body.trim(), location });
        continue;
      }
    }

    const heading = HEADING_LINE.exec(line);
    if (heading) {
      const level = heading[1].length;
      if (level > 3) {
        throw invalid(
          'unsupported_heading_level',
          `unsupported heading level ${level}`,
          location
        );
      }
      flushParagraph();
      flushQuote();
      const headingText = heading[2].trim();
      rejectUnsupported(headingText, location);
      const inline = parseInline(headingText, location);
      warnings.push(...inline.warnings);
      if (inline.runs.some((run) => run.kind === 'footnoteRef')) {
        throw invalid('footnote_in_heading', 'footnote in heading', location);
      }
      blocks.push({ kind: 'heading', level, runs: inline.runs, location });
      continue;
    }

    if (quoteMatch) {
      flushParagraph();
      if (content.trim() === '') {
        flushQuote();
        continue;
      }
      rejectUnsupported(content, location);
      quote ??= [];
      quote.push({ text: content, line: lineNumber });
      continue;
    }

    flushQuote();
    rejectUnsupported(line, location);
    paragraph ??= [];
    paragraph.push({ text: line, line: lineNumber });
  }

  flushParagraph();
  flushQuote();

  return { blocks, inlineDefinitions, warnings };
}