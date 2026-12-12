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

// CLI 编排：参数/配置 -> 解析正文 -> 解析脚注 -> 生成 docx -> 校验 -> 原子落盘。
// 所有书稿级错误一次性打印并返回 1，不生成半成品；参数用法错误返回 2。

const USAGE =
  'usage: export-book.mjs --book <book> [--out <path>] [--config <path>] [--force]';
const DRAFT_DIR = '30_draft';

/** 收集 30_draft 下所有 Markdown，跳过点文件、`_` 开头与 60_export。 */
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

/** 读取并校验版式配置；默认路径缺失时使用默认值，显式 --config 缺失则报错。 */
export async function loadConfig(configPath, { required = false } = {}) {
  let raw = {};
  try {
    raw = JSON.parse(await readFile(configPath, 'utf8'));
  } catch (error) {
    if (error.code === 'ENOENT') {
      if (required) {
        throw new ExportError('config_missing', `配置文件不存在：${configPath}`);
      }
    } else {
      throw new ExportError('config_invalid', `配置文件无法读取：${configPath}`);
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

/** 把落盘阶段的 I/O 错误收进 ExportError 契约，避免裸栈。 */
function outputWriteError(stage, target, error) {
  const message = String(error?.message ?? error);
  const code = error?.code;
  const detail = code && !message.startsWith(`${code}:`) ? `${code}: ${message}` : message;
  return new ExportError('output_write', `${stage} failed: ${target}（${detail}）`);
}

function headingTexts(blocks) {
  return blocks
    .filter((block) => block.kind === 'heading')
    .map((block) =>
      block.runs
        .filter((run) => run.kind === 'text')
        .map((run) => run.text)
        .join('')
    );
}

async function exportBook({ bookRoot, outPath, configPath, configRequired, force, env }) {
  const config = await loadConfig(configPath, { required: configRequired });

  if (!force) {
    try {
      await access(outPath);
      console.error(`error: output exists: ${outPath}`);
      return 1;
    } catch {
      // 输出不存在，继续导出。
    }
  }

  let files;
  try {
    files = await walkMarkdown(path.join(bookRoot, DRAFT_DIR));
  } catch (error) {
    if (error?.code === 'ENOENT' || error?.code === 'ENOTDIR') {
      files = [];
    } else {
      throw error;
    }
  }
  if (files.length === 0) {
    console.error(`error: no_markdown: ${DRAFT_DIR} 下没有 .md 文件`);
    return 1;
  }

  const blocks = [];
  const refs = [];
  const inlineEntries = [];
  const parseErrors = [];
  const warnings = [];

  for (const file of files) {
    const label = path.relative(bookRoot, file.full).split(path.sep).join('/');
    let parsed;
    try {
      parsed = parseManuscript(await readFile(file.full, 'utf8'), label);
    } catch (error) {
      if (error instanceof ExportError) {
        parseErrors.push(error);
        continue;
      }
      throw error;
    }
    if (parsed.blocks.length === 0) {
      warnings.push(`empty chapter ${label}`);
    }
    warnings.push(...parsed.warnings);
    blocks.push(...parsed.blocks);
    for (const block of parsed.blocks) {
      for (const run of block.runs) {
        if (run.kind === 'footnoteRef') {
          refs.push({ id: run.id, location: run.location });
        }
      }
    }
    inlineEntries.push({ file: label, definitions: parsed.inlineDefinitions });
  }

  if (parseErrors.length > 0) {
    for (const error of parseErrors) console.error(formatError(error));
    return 1;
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
  warnings.push(...resolved.warnings);
  for (const warning of warnings) console.log(`warning: ${warning}`);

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

  const expected = {
    footnoteCount: resolved.order.length,
    headings: headingTexts(blocks),
  };
  const validation = await validateDocx({ jszip, buffer, expected });
  if (validation.length > 0) {
    for (const error of validation) console.error(`error: validate: ${error}`);
    return 1;
  }

  const outDir = path.dirname(outPath);
  try {
    await mkdir(outDir, { recursive: true });
  } catch (error) {
    throw outputWriteError('mkdir', outDir, error);
  }
  const tempPath = `${outPath}.tmp-${process.pid}`;
  try {
    await writeFile(tempPath, buffer);
  } catch (error) {
    await rm(tempPath, { force: true }).catch(() => {});
    throw outputWriteError('write', outPath, error);
  }
  try {
    await rename(tempPath, outPath);
  } catch (error) {
    await rm(tempPath, { force: true }).catch(() => {});
    throw outputWriteError('rename', outPath, error);
  }

  const chapters = blocks.filter(
    (block) => block.kind === 'heading' && block.level === 1
  ).length;
  console.log(`exported: ${outPath}`);
  console.log(`chapters: ${chapters}`);
  console.log(`footnotes: ${resolved.order.length}`);
  console.log(`warnings: ${warnings.length}`);
  return 0;
}

export async function main(argv = process.argv.slice(2), env = process.env) {
  let values;
  try {
    ({ values } = parseArgs({
      args: argv,
      options: {
        book: { type: 'string' },
        out: { type: 'string' },
        config: { type: 'string' },
        force: { type: 'boolean', default: false },
      },
    }));
  } catch (error) {
    console.error(formatError(error));
    console.error(USAGE);
    return 2;
  }

  if (!values.book) {
    console.error(USAGE);
    return 2;
  }

  const bookRoot = path.resolve(values.book);
  const outPath = values.out
    ? path.resolve(values.out)
    : path.join(bookRoot, '60_export', 'book.docx');
  const configPath = values.config
    ? path.resolve(values.config)
    : path.join(bookRoot, '00_meta', 'export.json');

  try {
    return await exportBook({
      bookRoot,
      outPath,
      configPath,
      configRequired: Boolean(values.config),
      force: values.force,
      env,
    });
  } catch (error) {
    if (error instanceof ExportError) {
      console.error(formatError(error));
      return 1;
    }
    throw error;
  }
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = await main();
}
