import { ExportError } from './docx-module.mjs';

// docx 生成：版式配置校验、Word 原生脚注、以及生成后的 ZIP/XML 结构校验。
// 本模块不读文件、不写文件；调用方提供 docx/jszip 模块与已解析的块序列、注文。

const A4_WIDTH_TWIPS = 11906;
const A4_HEIGHT_TWIPS = 16838;

const ROOT_FIELDS = new Set([
  'fonts',
  'sizesPt',
  'lineSpacing',
  'firstLineIndentChars',
  'marginsCm',
  'chapterPageBreak',
  'blockquote',
]);

const NESTED_FIELDS = {
  fonts: ['body', 'heading', 'footnote'],
  sizesPt: ['body', 'h1', 'h2', 'h3', 'footnote'],
  marginsCm: ['top', 'bottom', 'left', 'right'],
  blockquote: ['indentCm', 'sizePt'],
};

const HEADING_SIZE_KEYS = { 1: 'h1', 2: 'h2', 3: 'h3' };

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

const cmToTwips = (cm) => Math.round(cm * 567);
const ptToHalfPoints = (pt) => Math.round(pt * 2);
const lineTwips = (multiplier) => Math.round(240 * multiplier);
const firstLineTwips = (chars, bodyPt) => Math.round(chars * bodyPt * 20);

function isPlainObject(value) {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function hasOwn(object, key) {
  return Object.prototype.hasOwnProperty.call(object, key);
}

function checkObject(raw, path, allowed, errors) {
  if (!isPlainObject(raw)) {
    errors.push(`invalid value for "${path}": expected an object`);
    return false;
  }
  for (const key of Object.keys(raw)) {
    if (!allowed.includes(key)) {
      errors.push(`unknown field "${path}.${key}"`);
    }
  }
  return true;
}

function mergeString(target, raw, key, path, errors) {
  if (!hasOwn(raw, key)) return;
  const value = raw[key];
  if (typeof value !== 'string' || value.trim() === '') {
    errors.push(`invalid value for "${path}.${key}": expected a non-empty string`);
    return;
  }
  target[key] = value;
}

function mergeNumber(target, raw, key, path, min, max, errors) {
  if (!hasOwn(raw, key)) return;
  const value = raw[key];
  if (typeof value !== 'number' || !Number.isFinite(value) || value < min || value > max) {
    errors.push(
      `invalid value for "${path}.${key}": expected a number between ${min} and ${max}`
    );
    return;
  }
  target[key] = value;
}

function mergeInteger(target, raw, key, path, min, max, errors) {
  if (!hasOwn(raw, key)) return;
  const value = raw[key];
  if (!Number.isInteger(value) || value < min || value > max) {
    errors.push(
      `invalid value for "${path}.${key}": expected an integer between ${min} and ${max}`
    );
    return;
  }
  target[key] = value;
}

/**
 * 校验并合并版式配置：缺失字段用默认值，未知字段与非法值收集到 errors。
 * 非法值不会进入返回的 config，调用方应先检查 errors 再生成文档。
 */
export function validateConfig(raw = {}) {
  const config = defaultConfig();
  const errors = [];

  if (raw === undefined || raw === null) {
    return { config, errors };
  }
  if (!isPlainObject(raw)) {
    errors.push('invalid config: expected an object');
    return { config, errors };
  }

  for (const key of Object.keys(raw)) {
    if (!ROOT_FIELDS.has(key)) {
      errors.push(`unknown field "${key}"`);
    }
  }

  if (hasOwn(raw, 'fonts') && checkObject(raw.fonts, 'fonts', NESTED_FIELDS.fonts, errors)) {
    for (const key of NESTED_FIELDS.fonts) {
      mergeString(config.fonts, raw.fonts, key, 'fonts', errors);
    }
  }

  if (
    hasOwn(raw, 'sizesPt') &&
    checkObject(raw.sizesPt, 'sizesPt', NESTED_FIELDS.sizesPt, errors)
  ) {
    for (const key of NESTED_FIELDS.sizesPt) {
      mergeNumber(config.sizesPt, raw.sizesPt, key, 'sizesPt', 8, 36, errors);
    }
  }

  mergeNumber(config, raw, 'lineSpacing', 'config', 1, 3, errors);
  mergeInteger(config, raw, 'firstLineIndentChars', 'config', 0, 4, errors);

  if (
    hasOwn(raw, 'marginsCm') &&
    checkObject(raw.marginsCm, 'marginsCm', NESTED_FIELDS.marginsCm, errors)
  ) {
    for (const key of NESTED_FIELDS.marginsCm) {
      mergeNumber(config.marginsCm, raw.marginsCm, key, 'marginsCm', 1, 5, errors);
    }
  }

  if (hasOwn(raw, 'chapterPageBreak')) {
    if (typeof raw.chapterPageBreak !== 'boolean') {
      errors.push('invalid value for "chapterPageBreak": expected a boolean');
    } else {
      config.chapterPageBreak = raw.chapterPageBreak;
    }
  }

  if (
    hasOwn(raw, 'blockquote') &&
    checkObject(raw.blockquote, 'blockquote', NESTED_FIELDS.blockquote, errors)
  ) {
    mergeNumber(config.blockquote, raw.blockquote, 'indentCm', 'blockquote', 0, 3, errors);
    mergeNumber(config.blockquote, raw.blockquote, 'sizePt', 'blockquote', 8, 36, errors);
  }

  return { config, errors };
}

function fontSet(name) {
  return { ascii: name, hAnsi: name, eastAsia: name };
}

function textRun(docx, run, { font, sizePt, bold = false }) {
  const options = {
    text: run.text,
    font: fontSet(font),
    size: ptToHalfPoints(sizePt),
  };
  if (run.bold === true || bold) options.bold = true;
  if (run.italic === true) options.italics = true;
  return new docx.TextRun(options);
}

/** 行内 run 序列 -> docx 子元素；脚注引用按 order 重排后的编号写入。 */
function renderInline(docx, runs, { font, sizePt, bold, noteNumber }) {
  return runs.map((run) => {
    if (run.kind === 'footnoteRef') {
      const number = noteNumber.get(run.id);
      if (number === undefined) {
        throw new ExportError(
          'missing_note',
          `missing note [^${run.id}] while building docx`
        );
      }
      return new docx.FootnoteReferenceRun(number);
    }
    return textRun(docx, run, { font, sizePt, bold });
  });
}

function buildHeading(docx, block, config, noteNumber) {
  const sizeKey = HEADING_SIZE_KEYS[block.level];
  if (!sizeKey || !docx.HeadingLevel[`HEADING_${block.level}`]) {
    throw new ExportError(
      'unsupported_heading_level',
      `unsupported heading level ${block.level}`
    );
  }
  const options = {
    heading: docx.HeadingLevel[`HEADING_${block.level}`],
    children: renderInline(docx, block.runs, {
      font: config.fonts.heading,
      sizePt: config.sizesPt[sizeKey],
      noteNumber,
    }),
  };
  if (block.level === 1 && config.chapterPageBreak) {
    options.pageBreakBefore = true;
  }
  return new docx.Paragraph(options);
}

function buildBodyParagraph(docx, block, config, noteNumber) {
  const options = {
    children: renderInline(docx, block.runs, {
      font: config.fonts.body,
      sizePt: config.sizesPt.body,
      noteNumber,
    }),
    spacing: { line: lineTwips(config.lineSpacing), lineRule: 'auto' },
  };
  if (config.firstLineIndentChars > 0) {
    options.indent = {
      firstLine: firstLineTwips(config.firstLineIndentChars, config.sizesPt.body),
    };
  }
  return new docx.Paragraph(options);
}

function buildBlockquote(docx, block, config, noteNumber) {
  return new docx.Paragraph({
    children: renderInline(docx, block.runs, {
      font: config.fonts.body,
      sizePt: config.blockquote.sizePt,
      noteNumber,
    }),
    indent: { left: cmToTwips(config.blockquote.indentCm) },
    spacing: { line: lineTwips(config.lineSpacing), lineRule: 'auto' },
  });
}

function buildFootnote(docx, id, note, config, noteNumber) {
  if (!note || !Array.isArray(note.paragraphs) || note.paragraphs.length === 0) {
    throw new ExportError(
      'empty_note',
      `empty note [^${id}] while building docx`
    );
  }
  return note.paragraphs.map(
    (runs) =>
      new docx.Paragraph({
        children: renderInline(docx, runs, {
          font: config.fonts.footnote,
          sizePt: config.sizesPt.footnote,
          noteNumber,
        }),
      })
  );
}

/**
 * 块序列 + 注文 + 配置 -> docx buffer。
 * order 是脚注 id 的首次出现顺序，重排为 1..N；docx 原生 footnotes 映射使用同一编号。
 */
export async function buildDocxBuffer({
  docx,
  blocks = [],
  notes = new Map(),
  order = [],
  config,
  allowRepeatedReferences = false,
} = {}) {
  if (
    !docx ||
    typeof docx.Document !== 'function' ||
    typeof docx.Packer?.toBuffer !== 'function' ||
    typeof docx.Paragraph !== 'function'
  ) {
    throw new ExportError('dependency_invalid', 'docx 模块缺少 Document/Packer/Paragraph');
  }
  if (!Array.isArray(blocks)) {
    throw new ExportError('invalid_blocks', 'blocks must be an array');
  }
  if (!(notes instanceof Map)) {
    throw new ExportError('invalid_notes', 'notes must be a Map');
  }
  if (!Array.isArray(order)) {
    throw new ExportError('invalid_order', 'order must be an array');
  }

  const { config: resolved, errors } = validateConfig(config);
  if (errors.length > 0) {
    throw new ExportError('invalid_config', `invalid export config: ${errors.join('; ')}`);
  }

  const noteNumber = new Map();
  for (const [index, id] of order.entries()) {
    if (noteNumber.has(id)) {
      throw new ExportError('invalid_order', `duplicate footnote id [^${id}] in order`);
    }
    noteNumber.set(id, index + 1);
  }

  // 先校验 order 与 notes 一致，避免渲染阶段重复报同一个缺失注。
  for (const id of noteNumber.keys()) {
    if (!notes.has(id)) {
      throw new ExportError('missing_note', `missing note [^${id}] while building docx`);
    }
  }

  // 同一 id 多处引用默认报错；调用方显式允许时由 validateDocx 按 distinct id 校验。
  const seenReferences = new Map();
  for (const block of blocks) {
    for (const run of block.runs ?? []) {
      if (run.kind !== 'footnoteRef') continue;
      const first = seenReferences.get(run.id);
      if (first && !allowRepeatedReferences) {
        throw new ExportError(
          'duplicate_reference',
          `duplicate footnote reference [^${run.id}] at ${run.location.file}:${run.location.line} (first at ${first.file}:${first.line})`,
          run.location
        );
      }
      if (!first) seenReferences.set(run.id, run.location);
    }
  }

  const children = blocks.map((block) => {
    if (block.kind === 'heading') return buildHeading(docx, block, resolved, noteNumber);
    if (block.kind === 'blockquote') return buildBlockquote(docx, block, resolved, noteNumber);
    if (block.kind === 'paragraph') return buildBodyParagraph(docx, block, resolved, noteNumber);
    throw new ExportError(
      'unsupported_block',
      `unsupported block kind ${block.kind} while building docx`
    );
  });

  const footnotes = {};
  for (const [id, number] of noteNumber) {
    const note = notes.get(id);
    if (!note) {
      throw new ExportError(
        'missing_note',
        `missing note [^${id}] while building docx`
      );
    }
    footnotes[String(number)] = {
      children: buildFootnote(docx, id, note, resolved, noteNumber),
    };
  }

  const document = new docx.Document({
    // 不伪造作者；docx 默认会写 "Un-named"，传空串可省略 creator/lastModifiedBy。
    creator: '',
    lastModifiedBy: '',
    styles: {
      default: {
        document: {
          run: {
            font: fontSet(resolved.fonts.body),
            size: ptToHalfPoints(resolved.sizesPt.body),
          },
          paragraph: {
            spacing: {
              line: lineTwips(resolved.lineSpacing),
              lineRule: 'auto',
            },
          },
        },
      },
    },
    sections: [
      {
        properties: {
          page: {
            size: { width: A4_WIDTH_TWIPS, height: A4_HEIGHT_TWIPS },
            margin: {
              top: cmToTwips(resolved.marginsCm.top),
              bottom: cmToTwips(resolved.marginsCm.bottom),
              left: cmToTwips(resolved.marginsCm.left),
              right: cmToTwips(resolved.marginsCm.right),
            },
          },
        },
        children,
      },
    ],
    footnotes,
  });

  return docx.Packer.toBuffer(document);
}

const XML_ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'" };

function decodeXml(text) {
  return text.replace(
    /&(?:#x([0-9a-fA-F]+)|#([0-9]+)|(amp|lt|gt|quot|apos));/g,
    (match, hex, decimal, name) => {
      if (hex !== undefined) return String.fromCodePoint(Number.parseInt(hex, 16));
      if (decimal !== undefined) return String.fromCodePoint(Number.parseInt(decimal, 10));
      return XML_ENTITIES[name] ?? match;
    }
  );
}

/** document.xml 的可见文本（按 run 顺序拼接），用于校验标题是否落盘。 */
function documentText(xml) {
  return decodeXml(
    [...xml.matchAll(/<w:t(?:\s[^>]*)?>([^<]*)<\/w:t>/g)]
      .map((match) => match[1])
      .join('')
  );
}

/**
 * 用 jszip 校验生成结果：XML 存在、脚注引用与脚注 id 对应、数量一致、
 * 无 `[^` 残留、标题文本存在。返回错误数组，空数组表示通过。
 * 只证明 ZIP/XML 结构，不证明 Word 中的实际排版。
 */
export async function validateDocx({ jszip, buffer, expected = {} }) {
  if (!jszip || typeof jszip.loadAsync !== 'function') {
    throw new ExportError('dependency_invalid', 'jszip 模块缺少 loadAsync');
  }

  const errors = [];
  const zip = await jszip.loadAsync(buffer);

  const documentFile = zip.file('word/document.xml');
  if (!documentFile) {
    return ['word/document.xml missing'];
  }
  const documentXml = await documentFile.async('string');

  const expectedCount = expected.footnoteCount;
  const hasExpectedCount = Number.isInteger(expectedCount) && expectedCount >= 0;

  const footnoteFile = zip.file('word/footnotes.xml');
  const footnotesXml = footnoteFile ? await footnoteFile.async('string') : '';

  const refIds = [...documentXml.matchAll(/<w:footnoteReference\b[^>]*\bw:id="(-?\d+)"/g)].map(
    (match) => match[1]
  );

  // docx 会额外写 separator(-1) / continuationSeparator(0) 两条内部脚注，只统计用户脚注。
  const footnoteIds = [...footnotesXml.matchAll(/<w:footnote\b([^>]*)>/g)]
    .filter((match) => !/w:type="(?:separator|continuationSeparator)"/.test(match[1]))
    .map((match) => /\bw:id="(-?\d+)"/.exec(match[1])?.[1])
    .filter((id) => id !== undefined && Number(id) > 0);

  if ((hasExpectedCount ? expectedCount > 0 : refIds.length > 0) && !footnoteFile) {
    errors.push('word/footnotes.xml missing');
  }

  const distinctRefIds = new Set(refIds);
  if (
    hasExpectedCount &&
    (distinctRefIds.size !== expectedCount || footnoteIds.length !== expectedCount)
  ) {
    errors.push(
      `footnote count mismatch: expected ${expectedCount}, found ` +
        `${refIds.length} reference(s) and ${footnoteIds.length} footnote(s); ` +
        `${distinctRefIds.size} distinct reference id(s)`
    );
  }

  const footnoteIdSet = new Set(footnoteIds);
  for (const id of refIds) {
    if (!footnoteIdSet.has(id)) {
      errors.push(`footnote reference id ${id} has no matching footnote`);
    }
  }

  if (documentXml.includes('[^')) {
    errors.push('document.xml still contains literal "[^"');
  }

  if (Array.isArray(expected.headings)) {
    const text = documentText(documentXml);
    for (const heading of expected.headings) {
      if (typeof heading === 'string' && heading !== '' && !text.includes(heading)) {
        errors.push(`heading "${heading}" missing from document.xml`);
      }
    }
  }

  return errors;
}
