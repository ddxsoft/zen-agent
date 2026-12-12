import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { resolveDocx } from '../examples/skills/book-export/scripts/lib/docx-module.mjs';

const { docx, jszip, docxPath, jszipPath } = resolveDocx({
  bookRoot: process.cwd(),
  scriptDir: import.meta.dirname,
});

const { Document, Packer, Paragraph, TextRun, FootnoteReferenceRun } = docx;
const doc = new Document({
  sections: [
    {
      properties: {},
      children: [
        new Paragraph({
          children: [new TextRun('正文'), new FootnoteReferenceRun(1)],
        }),
      ],
    },
  ],
  footnotes: {
    1: { children: [new Paragraph('脚注一')] },
  },
});

const buffer = await Packer.toBuffer(doc);
const zip = await jszip.loadAsync(buffer);
const documentXml = await zip.file('word/document.xml').async('string');
const footnotesXml = await zip.file('word/footnotes.xml').async('string');

const refCount = [...documentXml.matchAll(/<w:footnoteReference[^>]*w:id="(\d+)"/g)].length;
const footIds = [...footnotesXml.matchAll(/<w:footnote[^>]*w:id="(\d+)"/g)].map((m) => m[1]);

if (refCount !== 1 || !footIds.includes('1')) {
  throw new Error(`probe failed: refs=${refCount}, footIds=${footIds.join(',')}`);
}

const dir = await mkdtemp(path.join(tmpdir(), 'zen-export-probe-'));
const out = path.join(dir, 'probe.docx');
await writeFile(out, buffer);
await rm(dir, { recursive: true, force: true });

console.log('PROBE_OK');
console.log(`docx=${docxPath}`);
console.log(`jszip=${jszipPath}`);
console.log(`bytes=${buffer.length}`);
console.log(`footnotes=${footIds.length}`);
