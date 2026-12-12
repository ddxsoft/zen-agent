import { ExportError } from './docx-module.mjs';
import {
  matchUnsupportedLineStart,
  rejectUnsupportedInline,
  rejectUnsupportedLineStart,
} from './unsupported.mjs';

export { ExportError };

// 只支持设计约定的 Markdown 子集；越界语法一律抛 ExportError，不生成半成品。
// 行首构造（列表、块引用、分隔线、缺空格的标题等）统一由 unsupported.mjs 判定，不在此重复。

const HEADING_LINE = /^(#{1,6})[ \t]+(.*)$/;
const BLOCKQUOTE_LINE = /^ {0,3}> ?(.*)$/;
const DEFINITION_LINE = /^ {0,3}\[\^([A-Za-z0-9_-]+)\][:：][ \t]*(.*)$/;
const HTML_TAG = /<\/?[A-Za-z][A-Za-z0-9-]*(?:\s[^>]*)?>/;
// GFM 表格分隔行，即使没有首尾竖线也算表格。
const TABLE_DELIMITER = /^\s*\|?(?:\s*:?-{3,}:?\s*\|)+\s*:?-{3,}:?\s*\|?\s*$/;
// 形似脚注定义但 id 不合法的行，必须报错而不是降级成段落。
// 冒号必须紧跟 `]`：`[^a] : 注` 是普通引用 + 文本。
const DEFINITION_SHAPE = /^ {0,3}\[\^[^\]]*\][:：]/;
const FOOTNOTE_FRAGMENT = /\[\^[^\]]*\]?/;
const INLINE_TOKEN = /(\*\*\*[^*]+\*\*\*|\*\*[^*]+\*\*|\*[^*]+\*|\[\^[A-Za-z0-9_-]+\])/g;

const FALLBACK_LOCATION = { file: '<inline>', line: 1 };

const isAscii = (char) => char !== undefined && /[\x20-\x7E]/.test(char);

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

function footnoteFragment(value) {
  const match = FOOTNOTE_FRAGMENT.exec(value);
  return match ? match[0] : '[^';
}

/** 软换行：两侧都是 ASCII 时才补空格，中文直接相连。 */
function joinLines(items) {
  let text = '';
  const starts = [];
  for (const item of items) {
    const needsSpace =
      text !== '' &&
      isAscii(text.at(-1)) &&
      isAscii(item.text[0]);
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
 * 解析强调标记内部的文本：普通文本继承强调样式，脚注引用原样保留。
 * 不支持嵌套强调；当前 token 正则的 [^*]+ 已排除 `*`，此处是防御性检查。
 * 不支持在该强调两侧再包一层行内语法（如 `*[文](url)*` 里的链接），同样不能静默输出字面文本。
 */
function parseEmphasisBody(content, style, location, lineAt, context) {
  if (content.includes('*')) {
    throw invalid(
      'unsupported_nested_emphasis',
      'unsupported nested emphasis',
      location
    );
  }
  const inner = parseInline(content, location, lineAt, context);
  return inner.runs.map((run) =>
    run.kind === 'footnoteRef' ? run : { kind: 'text', text: run.text, ...style }
  );
}

const INLINE_CONTEXT = { detail: '' };
const WRAPPED_CONTEXT = { detail: 'wrapped in emphasis' };

/**
 * 解析一段行内文本。
 * location 是段落起点；lineAt 可选，用于把脚注引用定位到具体行。
 * 位于强调标记内部时用 WRAPPED_CONTEXT，说明里会注明「包裹在强调里」。
 */
export function parseInline(
  text,
  location = FALLBACK_LOCATION,
  lineAt = null,
  context = INLINE_CONTEXT
) {
  const runs = [];
  const warnings = [];
  const source = String(text ?? '');

  const pushText = (value) => {
    if (value !== '') runs.push({ kind: 'text', text: value });
  };

  // 未配对的星号按字面保留，只告警；非法脚注引用必须报错，不能当正文文本。
  // 行号取违规标记自身的位置，而不是所在段落的首行。
  const pushLiteral = (value, index) => {
    if (value === '') return;
    const lineFor = (offset) => ({
      file: location.file,
      line: lineAt ? lineAt(index + offset) : location.line,
    });
    const footnoteOffset = value.indexOf('[^');
    if (footnoteOffset >= 0) {
      throw invalid(
        'invalid_footnote_reference',
        `invalid footnote reference ${footnoteFragment(value)}`,
        lineFor(footnoteOffset)
      );
    }
    // 行内代码、`_斜体_`、`~~删除线~~`、`[文][ref]` 无法正确渲染，必须报错而不是输出字面文本。
    rejectUnsupportedInline(value, lineFor(0), context.detail);
    const starOffset = value.indexOf('*');
    if (starOffset >= 0) {
      const at = lineFor(starOffset);
      warnings.push(`unmatched emphasis marker at ${at.file}:${at.line}`);
    }
    pushText(value);
  };

  // 强调内部按偏移重定位，使内部的脚注引用仍能拿到真实行号。
  const shiftLineAt = (base) =>
    lineAt ? (innerIndex) => lineAt(base + innerIndex) : null;

  let cursor = 0;
  for (const match of source.matchAll(INLINE_TOKEN)) {
    const index = match.index;
    pushLiteral(source.slice(cursor, index), cursor);
    const token = match[0];
    if (token.startsWith('[^')) {
      const line = lineAt ? lineAt(index) : location.line;
      runs.push({
        kind: 'footnoteRef',
        id: token.slice(2, -1),
        location: { file: location.file, line },
      });
    } else if (token.startsWith('***')) {
      runs.push(
        ...parseEmphasisBody(
          token.slice(3, -3),
          { bold: true, italic: true },
          location,
          shiftLineAt(index + 3),
          WRAPPED_CONTEXT
        )
      );
    } else if (token.startsWith('**')) {
      runs.push(
        ...parseEmphasisBody(
          token.slice(2, -2),
          { bold: true },
          location,
          shiftLineAt(index + 2),
          WRAPPED_CONTEXT
        )
      );
    } else {
      runs.push(
        ...parseEmphasisBody(
          token.slice(1, -1),
          { italic: true },
          location,
          shiftLineAt(index + 1),
          WRAPPED_CONTEXT
        )
      );
    }
    cursor = index + token.length;
  }
  pushLiteral(source.slice(cursor), cursor);

  return { runs, warnings };
}

/** 段落/引用块内的表格、HTML；行首构造与行内构造由 unsupported.mjs 判定。 */
function rejectUnsupported(content, location) {
  if (!content) return;
  // 只有行首竖线或 GFM 分隔行才是表格；正文里的 a|b|c 不误判。
  if (/^\s*\|/.test(content) || TABLE_DELIMITER.test(content)) {
    throw invalid('unsupported_table', 'unsupported table', location);
  }
  if (HTML_TAG.test(content)) {
    throw invalid('unsupported_html', 'unsupported html', location);
  }
  // 行中标题（`这一行## 标题`）与行中列表标记不能静默拼接进段落。
  if (/(?:^|[^\s#])#{1,6}[ \t]/.test(content)) {
    throw invalid(
      'unsupported_heading_form',
      'unsupported heading form (missing space after #)',
      location
    );
  }
  if (/(?:^|\s)(?:\d{1,9}[.)]|[*+-])[ \t]+/.test(content)) {
    throw invalid('unsupported_list', 'unsupported list', location);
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
    rejectUnsupportedInline(joined, location);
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

    // 行首构造统一查 unsupported.mjs：列表标记、缺空格的标题、分隔线等必须报错，
    // 不能被软换行焊接进上一段。代码围栏与块引用是合法行首形式，跳过本检查。
    const lineStart = matchUnsupportedLineStart(line);
    if (lineStart && lineStart.code !== 'unsupported_blockquote') {
      rejectUnsupportedLineStart(line, location);
    }

    // [^id]: 定义必须在行首，引号行里不算定义。
    if (!quoteMatch) {
      const definition = DEFINITION_LINE.exec(line);
      if (definition) {
        flushParagraph();
        flushQuote();
        const [, id, rawBody] = definition;
        const body = rawBody.trim();
        if (body === '') {
          throw invalid(
            'empty_footnote_definition',
            `empty inline footnote definition [^${id}]`,
            location
          );
        }
        if (body.includes('[^')) {
          throw invalid(
            'invalid_footnote_reference',
            `invalid footnote reference ${footnoteFragment(body)}`,
            location
          );
        }
        rejectUnsupported(body, location);
        if (inlineDefinitions.has(id)) {
          throw invalid(
            'duplicate_inline_definition',
            `duplicate inline footnote definition [^${id}]`,
            location
          );
        }
        inlineDefinitions.set(id, { text: body, location });
        continue;
      }
      if (DEFINITION_SHAPE.test(line)) {
        throw invalid(
          'invalid_footnote_reference',
          `invalid footnote definition ${footnoteFragment(line)}`,
          location
        );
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
      // 引用行内的行首构造（如 `> - 甲`）同样必须报错。
      rejectUnsupportedLineStart(content, location);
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
