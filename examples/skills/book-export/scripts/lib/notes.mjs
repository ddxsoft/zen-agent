import { readdir, readFile as fsReadFile } from 'node:fs/promises';
import path from 'node:path';
import { ExportError, parseInline } from './markdown.mjs';

// 脚注解析：sidecar（40_notes/<id>.md）优先，内联 [^id]: 定义兜底。
// 注文只允许段落与强调；其他块级/行内语法一律报错，不生成半成品。

const NOTES_DIR = '40_notes';
const NOTE_EXT = '.md';

const FENCE_LINE = /^\s*(?:```|~~~)/;
const BLOCKQUOTE_LINE = /^ {0,3}>/;
const HEADING_LINE = /^ {0,3}#{1,6}[ \t]/;
const TABLE_LINE = /^\s*\|/;
// GFM 表格分隔行，即使没有首尾竖线也算表格。
const TABLE_DELIMITER = /^\s*\|?(?:\s*:?-{3,}:?\s*\|)+\s*:?-{3,}:?\s*\|?\s*$/;
const THEMATIC_BREAK = /^(?:(?:\*[ \t]*){3,}|(?:_[ \t]*){3,}|(?:-[ \t]*){3,})$/;
const IMAGE_INLINE = /!\[[^\]]*\]/;
const LINK_INLINE = /\[[^\]]*\]\([^)]*\)/;
const HTML_TAG = /<\/?[A-Za-z][A-Za-z0-9-]*(?:\s[^>]*)?>/;
const ASCII_CHAR = /[\x20-\x7E]/;

function locationOf(file, line) {
  return { file, line };
}

function noteError(code, detail, location) {
  return new ExportError(
    code,
    `${detail} at ${location.file}:${location.line}`,
    location
  );
}

/**
 * 去掉笔记文件的 frontmatter，返回正文。
 * 支持 BOM、空 frontmatter（`---\n---`）以及 EOF 处没有换行的收尾 `---`。
 * bodyStartLine 是正文首字符所在的行号（1-based），供错误定位使用。
 */
export function stripFrontmatter(text) {
  const normalized = String(text ?? '')
    .replace(/^\uFEFF/, '')
    .replace(/\r\n?/g, '\n');
  const lines = normalized.split('\n');
  if (lines[0].trimEnd() !== '---') {
    return { body: normalized, hasFrontmatter: false, bodyStartLine: 1 };
  }
  let close = -1;
  for (let index = 1; index < lines.length; index++) {
    if (lines[index].trimEnd() === '---') {
      close = index;
      break;
    }
  }
  if (close === -1) {
    return { body: normalized, hasFrontmatter: false, bodyStartLine: 1 };
  }
  return {
    body: lines.slice(close + 1).join('\n'),
    hasFrontmatter: true,
    bodyStartLine: close + 2,
  };
}

/** 注文正文只支持段落：逐行拒绝引用块/表格/图片/链接/代码块/HTML 等语法。 */
function rejectUnsupportedLine(line, location) {
  const trimmed = line.trim();
  if (FENCE_LINE.test(line)) {
    throw noteError(
      'unsupported_code_fence',
      'unsupported code fence in note',
      location
    );
  }
  if (BLOCKQUOTE_LINE.test(line)) {
    throw noteError(
      'unsupported_blockquote',
      'unsupported blockquote in note',
      location
    );
  }
  if (TABLE_LINE.test(line) || TABLE_DELIMITER.test(trimmed)) {
    throw noteError('unsupported_table', 'unsupported table in note', location);
  }
  if (THEMATIC_BREAK.test(trimmed)) {
    throw noteError(
      'unsupported_thematic_break',
      'unsupported thematic break in note',
      location
    );
  }
  if (HEADING_LINE.test(line)) {
    throw noteError(
      'unsupported_heading',
      'unsupported heading in note',
      location
    );
  }
  if (IMAGE_INLINE.test(line)) {
    throw noteError('unsupported_image', 'unsupported image in note', location);
  }
  if (LINK_INLINE.test(line)) {
    throw noteError('unsupported_link', 'unsupported link in note', location);
  }
  if (HTML_TAG.test(line)) {
    throw noteError('unsupported_html', 'unsupported html in note', location);
  }
}

/**
 * 按空行把注文拆成段落，每段用 parseInline 解析。
 * startLine 是 text 首字符所在的行号，软换行定位与 markdown.mjs 保持一致。
 */
function parseNoteParagraphs(text, file, startLine) {
  const paragraphs = [];
  const warnings = [];
  const lines = String(text ?? '')
    .replace(/\r\n?/g, '\n')
    .split('\n');
  let group = null;

  const flush = () => {
    if (!group) return;
    const items = group;
    group = null;
    const location = locationOf(file, startLine + items[0].offset);
    const starts = [];
    let joined = '';
    for (const item of items) {
      const needsSpace =
        joined !== '' &&
        ASCII_CHAR.test(joined.at(-1)) &&
        ASCII_CHAR.test(item.text[0] ?? '');
      if (needsSpace) joined += ' ';
      starts.push({ index: joined.length, offset: item.offset });
      joined += item.text;
    }
    const lineAt = (index) => {
      let line = location.line;
      for (const start of starts) {
        if (start.index > index) break;
        line = startLine + start.offset;
      }
      return line;
    };
    // 注文里再出现脚注引用/定义属于越界语法，按非法引用报错。
    const nested = joined.indexOf('[^');
    if (nested >= 0) {
      throw noteError(
        'invalid_footnote_reference',
        'invalid footnote reference in note',
        locationOf(file, lineAt(nested))
      );
    }
    const inline = parseInline(joined, location, lineAt);
    warnings.push(...inline.warnings);
    paragraphs.push(inline.runs);
  };

  for (let index = 0; index < lines.length; index++) {
    const line = lines[index].trimEnd();
    if (line.trim() === '') {
      flush();
      continue;
    }
    rejectUnsupportedLine(line, locationOf(file, startLine + index));
    group ??= [];
    group.push({ text: line, offset: index });
  }
  flush();

  return { paragraphs, warnings };
}

/** 解析引用到的脚注：sidecar 优先，内联兜底。 */
export async function resolveNotes({
  bookRoot,
  refs = [],
  inlineDefinitions = new Map(),
  readFile = fsReadFile,
} = {}) {
  const notes = new Map();
  const order = [];
  const warnings = [];
  const errors = [];
  const locationsById = new Map();

  for (const ref of refs) {
    if (!locationsById.has(ref.id)) {
      locationsById.set(ref.id, []);
      order.push(ref.id);
    }
    locationsById.get(ref.id).push(ref.location);
  }

  for (const [id, locations] of locationsById) {
    if (locations.length > 1) {
      errors.push(
        new ExportError(
          'duplicate_reference',
          `duplicate footnote reference [^${id}] at ${locations
            .map((location) => `${location.file}:${location.line}`)
            .join(', ')}`,
          locations[1]
        )
      );
    }
  }

  const notesDir = path.join(bookRoot, NOTES_DIR);
  let sidecarIds = new Set();
  try {
    const entries = await readdir(notesDir, { withFileTypes: true });
    sidecarIds = new Set(
      entries
        .filter((entry) => entry.isFile() && entry.name.endsWith(NOTE_EXT))
        .map((entry) => entry.name.slice(0, -NOTE_EXT.length))
    );
  } catch (error) {
    if (error?.code !== 'ENOENT' && error?.code !== 'ENOTDIR') throw error;
  }

  const parseOrRecord = (text, location) => {
    try {
      return parseNoteParagraphs(text, location.file, location.line);
    } catch (error) {
      if (error instanceof ExportError) {
        errors.push(error);
        return null;
      }
      throw error;
    }
  };

  for (const id of order) {
    const refLocation = locationsById.get(id)[0];
    const inline = inlineDefinitions.get(id);
    const relPath = `${NOTES_DIR}/${id}${NOTE_EXT}`;

    if (sidecarIds.has(id)) {
      if (inline) {
        warnings.push(
          `sidecar note ${relPath} wins over inline definition for [^${id}] at ${inline.location.file}:${inline.location.line}`
        );
      }
      const raw = await readFile(path.join(notesDir, `${id}${NOTE_EXT}`), 'utf8');
      const { body, bodyStartLine } = stripFrontmatter(raw);
      const location = locationOf(relPath, bodyStartLine);
      if (body.trim() === '') {
        errors.push(
          noteError('empty_note', `empty note [^${id}] in ${relPath}`, location)
        );
        continue;
      }
      const parsed = parseOrRecord(body, location);
      if (!parsed) continue;
      warnings.push(...parsed.warnings);
      notes.set(id, {
        paragraphs: parsed.paragraphs,
        source: 'sidecar',
        location,
      });
      continue;
    }

    if (inline) {
      const location = inline.location ?? refLocation;
      if (String(inline.text ?? '').trim() === '') {
        errors.push(
          noteError(
            'empty_note',
            `empty note [^${id}] in inline definition`,
            location
          )
        );
        continue;
      }
      const parsed = parseOrRecord(inline.text, location);
      if (!parsed) continue;
      warnings.push(...parsed.warnings);
      notes.set(id, {
        paragraphs: parsed.paragraphs,
        source: 'inline',
        location,
      });
      continue;
    }

    errors.push(
      new ExportError(
        'missing_note',
        `missing note [^${id}] referenced at ${refLocation.file}:${refLocation.line}`,
        refLocation
      )
    );
  }

  for (const id of [...sidecarIds].sort()) {
    if (!locationsById.has(id)) {
      warnings.push(`unreferenced note ${id} at ${NOTES_DIR}/${id}${NOTE_EXT}`);
    }
  }

  return { notes, order, warnings, errors };
}

/**
 * 校验 mergeInlineDefinitions 的输入形状，避免把调用方的 bug 变成裸 TypeError。
 * 形状错误是程序错误而不是书稿错误，直接抛出 ExportError。
 */
function assertDefinitionEntry(entry, index) {
  const label = `inline definition entry #${index + 1}`;
  if (!entry || typeof entry !== 'object') {
    throw new ExportError(
      'invalid_inline_definitions',
      `${label} is not an object`
    );
  }
  if (typeof entry.file !== 'string' || entry.file === '') {
    throw new ExportError(
      'invalid_inline_definitions',
      `${label} has no file label`
    );
  }
  if (!(entry.definitions instanceof Map)) {
    throw new ExportError(
      'invalid_inline_definitions',
      `${label} for ${entry.file} has no definitions Map`
    );
  }
  for (const [id, definition] of entry.definitions) {
    if (typeof id !== 'string') {
      throw new ExportError(
        'invalid_inline_definitions',
        `${label} for ${entry.file} has a non-string footnote id`
      );
    }
    if (
      !definition ||
      typeof definition !== 'object' ||
      typeof definition.text !== 'string'
    ) {
      throw new ExportError(
        'invalid_inline_definitions',
        `${label} [^${id}] in ${entry.file} has no text`
      );
    }
    const { location } = definition;
    if (
      location !== undefined &&
      (typeof location !== 'object' ||
        location === null ||
        typeof location.file !== 'string' ||
        typeof location.line !== 'number')
    ) {
      throw new ExportError(
        'invalid_inline_definitions',
        `${label} [^${id}] in ${entry.file} has an invalid location`
      );
    }
  }
}

/**
 * 合并多份内联定义（每个文件一份）。
 * 同一 id 跨文件重复时报 duplicate_inline_definition，并列出两处位置；
 * 保留首次出现的定义。解析器只在单文件内查重，跨文件查重由这里负责。
 */
export function mergeInlineDefinitions(entries = []) {
  if (!Array.isArray(entries)) {
    throw new ExportError(
      'invalid_inline_definitions',
      'inline definitions must be an array of entries'
    );
  }
  entries.forEach(assertDefinitionEntry);

  const definitions = new Map();
  const origins = new Map();
  const errors = [];

  for (const entry of entries) {
    for (const [id, definition] of entry.definitions) {
      if (!definitions.has(id)) {
        definitions.set(id, definition);
        origins.set(id, { file: entry.file, location: definition.location });
        continue;
      }
      const first = origins.get(id);
      const second = { file: entry.file, location: definition.location };
      const both = [first, second]
        .map(({ file, location }) =>
          location ? `${location.file}:${location.line}` : file
        )
        .join(' and ');
      errors.push(
        new ExportError(
          'duplicate_inline_definition',
          `duplicate inline footnote definition [^${id}] at ${both}`,
          second.location ?? { file: entry.file, line: 1 }
        )
      );
    }
  }

  return { definitions, errors };
}
