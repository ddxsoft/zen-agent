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
