import { ExportError } from './docx-module.mjs';

// 行首不支持构造的唯一清单。
// markdown.mjs（正文行首）与 notes.mjs（注文行首）共用本文件，两边判定不会相互漂移。
// 逐行文本（`source`）整体是一条构造时命中清单；正文/注文段落中间的行内形态由调用方另查。

const FENCE_LINE = /^\s*(?:```|~~~)/;
const BLOCKQUOTE_LINE = /^ {0,3}>/;
const TABLE_LINE = /^\s*\|/;
// GFM 表格分隔行，即使没有首尾竖线也算表格。
const TABLE_DELIMITER = /^\s*\|?(?:\s*:?-{3,}:?\s*\|)+\s*:?-{3,}:?\s*\|?\s*$/;
// 三种分隔线形式，外加全宽划线（不属 GFM，但作者常用来画分隔线）。
const THEMATIC_BREAK =
  /^(?:(?:\*[ \t]*){3,}|(?:_[ \t]*){3,}|(?:-[ \t]*){3,}|—{2,}|[─━]{2,})$/;
// 1. / 1) 这类编号列表；`2024. 年` 后没有空格不算。
const ORDERED_LIST = /^(\d{1,9}[.)])(?:[ \t]+|$)/;
const BULLET_LIST = /^[*+-](?:[ \t]+|$)/;
// `# 标题` 合法；`#标题` 是缺空格的标题形态，须报错而不是降级成段落。
const HEADING_FORM = /^(#{1,6})(?:[ \t]+.*|[^#\s].*)?$/;
const HEADING_WITH_SPACE = /^(#{1,6})[ \t]+/;
const INLINE_CODE = /`(?:[^`]*)`|``/;
const UNDERSCORE_EMPHASIS = /(?<![A-Za-z0-9])_([^_\n]+)_(?![A-Za-z0-9])/;
const STRIKETHROUGH = /~~[^~\n]+~~/;
const REFERENCE_LINK = /\[(?!\^)[^\]\n]+\]\[[^\]\n]*\]/;
const IMAGE_INLINE = /!\[[^\]]*\]/;
const LINK_INLINE = /\[[^\]]*\]\([^)]*\)/;
const HTML_TAG = /<\/?[A-Za-z][A-Za-z0-9-]*(?:\s[^>]*)?>/;

/**
 * 行首不支持构造清单，按优先级排列（先块级、后行内）。
 * match(line, trimmed) 在命中时返回 true；code/detail/codeFence 决定报错形态。
 */
export const UNSUPPORTED_LINE_START = [
  {
    code: 'unsupported_code_fence',
    detail: 'unsupported code fence',
    codeFence: true,
    match: (line) => FENCE_LINE.test(line),
  },
  {
    code: 'unsupported_blockquote',
    detail: 'unsupported blockquote',
    match: (line) => BLOCKQUOTE_LINE.test(line),
  },
  {
    code: 'unsupported_table',
    detail: 'unsupported table',
    match: (line, trimmed) => TABLE_LINE.test(line) || TABLE_DELIMITER.test(trimmed),
  },
  {
    code: 'unsupported_thematic_break',
    detail: 'unsupported thematic break',
    match: (line, trimmed) => THEMATIC_BREAK.test(trimmed),
  },
  {
    code: 'unsupported_heading_form',
    detail: 'unsupported heading form (missing space after #)',
    match: (line) =>
      HEADING_FORM.test(line) && !HEADING_WITH_SPACE.test(line),
  },
  {
    code: 'unsupported_list',
    detail: 'unsupported list',
    match: (line, trimmed) => ORDERED_LIST.test(trimmed) || BULLET_LIST.test(trimmed),
  },
  {
    code: 'unsupported_inline_code',
    detail: 'unsupported inline code',
    match: (line) => INLINE_CODE.test(line),
  },
  {
    code: 'unsupported_underscore_emphasis',
    detail: 'unsupported underscore emphasis',
    match: (line) => UNDERSCORE_EMPHASIS.test(line),
  },
  {
    code: 'unsupported_strikethrough',
    detail: 'unsupported strikethrough',
    match: (line) => STRIKETHROUGH.test(line),
  },
  {
    code: 'unsupported_reference_link',
    detail: 'unsupported reference link',
    match: (line) => REFERENCE_LINK.test(line),
  },
  {
    code: 'unsupported_image',
    detail: 'unsupported image',
    match: (line) => IMAGE_INLINE.test(line),
  },
  {
    code: 'unsupported_link',
    detail: 'unsupported link',
    match: (line) => LINK_INLINE.test(line),
  },
  {
    code: 'unsupported_html',
    detail: 'unsupported html',
    match: (line) => HTML_TAG.test(line),
  },
];

/**
 * 命中行首不支持构造时返回对应清单项，否则 null。
 * 除围栏行外，命中的行整体是一条构造（例如 `[链接](x)`、`———`）。
 */
export function matchUnsupportedLineStart(line) {
  const trimmed = String(line ?? '').trim();
  if (trimmed === '') return null;
  return UNSUPPORTED_LINE_START.find((construct) => construct.match(line, trimmed)) ?? null;
}

/**
 * 段落/注文里出现行首构造时抛 ExportError。
 * context 追加在说明后面，用于区分注文（`in note`）。
 */
export function rejectUnsupportedLineStart(line, location, context = '') {
  const construct = matchUnsupportedLineStart(line);
  if (!construct) return;
  throw new ExportError(
    construct.code,
    `${construct.detail}${context} at ${location.file}:${location.line}`,
    location
  );
}

/**
 * 段落合并后，再查跨行的行内构造；命中抛 ExportError 而不是静默降级。
 * context 追加在说明后面，用于区分「包裹在强调里」等情况。
 */
export function rejectUnsupportedInline(text, location, context = '') {
  if (!text) return;
  const at = `${location.file}:${location.line}`;
  if (INLINE_CODE.test(text)) {
    throw new ExportError(
      'unsupported_inline_code',
      `unsupported inline code ${context} at ${at}`.replace('  at', ' at'),
      location
    );
  }
  if (UNDERSCORE_EMPHASIS.test(text)) {
    throw new ExportError(
      'unsupported_underscore_emphasis',
      `unsupported underscore emphasis ${context} at ${at}`.replace('  at', ' at'),
      location
    );
  }
  if (STRIKETHROUGH.test(text)) {
    throw new ExportError(
      'unsupported_strikethrough',
      `unsupported strikethrough ${context} at ${at}`.replace('  at', ' at'),
      location
    );
  }
  if (REFERENCE_LINK.test(text)) {
    throw new ExportError(
      'unsupported_reference_link',
      `unsupported reference link ${context} at ${at}`.replace('  at', ' at'),
      location
    );
  }
}
