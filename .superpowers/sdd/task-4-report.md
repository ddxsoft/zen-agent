# Task 4 Report — docx 生成与 ZIP 校验

## Status

DONE

Commit: `8ab03c30` — `feat(export): build docx with native footnotes and zip validation`

## RED (Step 2)

Command (from `E:\taiyi-soft\zen-agent`):

```powershell
node --test scripts/tests/export-book.test.mjs
```

Result before implementation: the test file failed to load because `build-docx.mjs` did not exist.

```text
Error [ERR_MODULE_NOT_FOUND]: Cannot find module
'E:\taiyi-soft\zen-agent\examples\skills\book-export\scripts\lib\build-docx.mjs'
...
# Subtest: scripts\tests\export-book.test.mjs
not ok 1 - scripts\tests\export-book.test.mjs
# tests 1
# pass 0
# fail 1
[exit code: 1]
```

(The import graph fails first, so node:test reports the whole file as one failing subtest; this is the
expected RED for a missing module.)

## GREEN (Step 4)

```powershell
node --test scripts/tests/export-book.test.mjs
```

```text
ok 32 - builds a docx with native footnotes and validates it
ok 33 - config validation merges defaults and rejects unknown fields
ok 34 - validateDocx reports missing footnote reference
# tests 34
# pass 34
# fail 0
# duration_ms 357.3681
```

31 pre-existing tests + 3 new tests = 34/34.

## docx API shape that worked (docx 9.7.1)

Resolved via `resolveDocx({ bookRoot: process.cwd(), scriptDir: import.meta.dirname })`; the tests
reuse the returned `modules.docx` / `modules.jszip` (no new `modules` const existed from Task 1 in the
test file, so it was added there).

```js
const doc = new docx.Document({
  creator: '',
  lastModifiedBy: '',
  styles: {
    default: {
      document: {
        run: { font: { ascii, hAnsi, eastAsia }, size }, // half-points
        paragraph: { spacing: { line: twips, lineRule: 'auto' } },
      },
    },
  },
  sections: [{
    properties: {
      page: {
        size: { width: 11906, height: 16838 }, // A4 twips
        margin: { top, bottom, left, right },  // twips
      },
    },
    children: [
      new docx.Paragraph({
        heading: docx.HeadingLevel.HEADING_1,
        pageBreakBefore: true,
        children: [
          new docx.TextRun({ text, font: { ascii, hAnsi, eastAsia }, size, bold, italic }),
          new docx.FootnoteReferenceRun(1), // numeric id
        ],
      }),
    ],
  }],
  footnotes: {
    1: { children: [new docx.Paragraph({ children: [new docx.TextRun(...)] })] },
  },
});
const buffer = await docx.Packer.toBuffer(doc);
```

Key facts confirmed against the produced ZIP:

- `footnotes` keys become `word/footnotes.xml` `w:id` values; `FootnoteReferenceRun(1)` emits
  `<w:footnoteReference w:id="1"/>` in `document.xml`.
- docx always adds two internal footnotes to `footnotes.xml`: `w:type="separator" w:id="-1"` and
  `w:type="continuationSeparator" w:id="0"`. Validation must exclude these when counting user notes.
- `Paragraph` accepts `indent: { firstLine }` / `indent: { left }` in twips, `spacing: { line,
  lineRule: 'auto' }`, and `pageBreakBefore: true`.
- `TextRun.font` with `ascii`/`hAnsi`/`eastAsia` emits `<w:rFonts w:ascii=... w:hAnsi=... w:eastAsia=.../>`;
  `size` is half-points (`12pt -> 24`, `9pt -> 18`).
- `jszip.loadAsync(buffer)` + `zip.file('word/document.xml').async('string')` reads the OOXML.

## Files changed

- `examples/skills/book-export/scripts/lib/build-docx.mjs` (new, 455 lines):
  `defaultConfig`, `validateConfig`, `buildDocxBuffer`, `validateDocx`.
- `scripts/tests/export-book.test.mjs` (+58 lines): `resolveDocx` import, `modules` const, 3 new tests.

Committed only these two files; no `git add -A`.

## Self-review / manual OOXML evidence

Generated a chapter with H1/H2/H3, body emphasis, blockquote, two footnotes, custom config
(`fonts.body=仿宋`, `lineSpacing=2.0`, `marginsCm.top=2.0`) and inspected the XML:

- `w:pgSz w:w="11906" w:h="16838"`; margins `top=1134` (2.0cm), `left/right=1797` (3.17cm),
  `bottom=1440` (2.54cm) — conversion `cm*567` confirmed.
- Body `w:ind w:firstLine="480"` (2 chars × 12pt × 20); blockquote `w:ind w:left="425"` (0.75cm).
- Line spacing `w:line="480"` for 2.0 (`240 × 2`); default 1.5 would be 360.
- H1 emitted exactly one `w:pageBreakBefore`; setting `chapterPageBreak: false` emitted zero.
- Heading font 黑体; body/blockquote/footnote font 仿宋/宋体; sizes 36/30/26/24/21/18 half-points
  for h1/h2/h3/body/blockquote/footnote.
- Footnotes: refs `1, 2`; `footnotes.xml` ids `-1(separator), 0(continuationSeparator), 1, 2`;
  note paragraphs keep `w:b` for bold and support multiple paragraphs.
- `validateDocx` returns `[]` for the happy path, reports `heading "..." missing`, and reports
  `footnote count mismatch: expected 0, found 1 reference(s) and 1 footnote(s)` for an expected-count
  mismatch. Config negative cases were spot-checked: unknown root/nested field, empty font,
  out-of-range lineSpacing/margins/sizes/blockquote, non-boolean chapterPageBreak.

Implementation notes:

- `validateConfig` deep-merges only known, valid fields; unknown fields, wrong types and
  out-of-range numbers are returned as error strings (not thrown). Defaults: `fonts` 宋体/黑体/宋体,
  sizes 12/18/15/13/9pt, line 1.5, indent 2 chars, margins 2.54/3.17cm, `chapterPageBreak: true`,
  blockquote 0.75cm/10.5pt.
- `buildDocxBuffer` re-validates config defensively and throws `ExportError('invalid_config')` rather
  than silently defaulting; it also throws `missing_note` / `empty_note` for inconsistent notes/order.
- `validateDocx` checks: `document.xml` exists; `footnotes.xml` exists when expected count > 0; every
  `w:footnoteReference` id has a user footnote; reference count == expected count == user footnote
  count (separator/continuationSeparator excluded); no literal `[^` in `document.xml`; every expected
  heading text appears in the concatenated `w:t` text (entities decoded).

## Concerns

- `validateDocx` is structural only (ZIP/XML), as designed; it cannot prove Word pagination or visual
  layout. Task 5's guide still needs the user visual check.
- docx 9.7.1 always writes `dcterms:created` / `dcterms:modified` timestamps with the current time;
  there is no option to suppress them. I set `creator: ''` and `lastModifiedBy: ''` so docx does not
  write its default `"Un-named"` author, but the timestamps remain. This is a library limitation vs.
  the design's "不写作者/日期"; no task file was added to strip `docProps/core.xml`.
- Footnote count is derived from ids > 0 after excluding separator types; ids are generated 1..N from
  `order`, so this is safe. If a future change uses id 0 for a user note, validation would undercount.
- The heading-presence check concatenates all `w:t` text, so it proves the heading text is in
  `document.xml`, not that it is in a paragraph with a heading style.
- The pre-existing dirty worktree (task briefs/reports, `progress.md`, unrelated docs, untracked
  personal-approval plan) was left untouched. This report file is also not part of the commit, per
  the brief's "commit only the two task files".

---

# Task 4 Review Fix — italics option (2026-12-12)

## Status

DONE

Commit: `5ad6b873` — `fix(export): emit italics with docx italics option`

## Review finding

`build-docx.mjs` passed `italic: true` to `docx.TextRun`, but docx 9.7.1's option is `italics`
(plural; the type declaration has `readonly italics?: boolean` and no `italic`). The unknown
`italic` key was ignored, so every `*斜体*` and `***粗斜体***` run was exported without `<w:i/>`.

## RED

Added the XML-level regression test and the `firstLineIndentChars` integer assertion first, then ran:

```powershell
node --test scripts/tests/export-book.test.mjs
```

```text
not ok 33 - config validation merges defaults and rejects unknown fields
  AssertionError: 0 !== 1            # no integer error for firstLineIndentChars: 1.5
not ok 35 - preserves italics and bold-italic when packing docx runs
  AssertionError: actual run XML has no <w:i/>:
  '<w:r><w:rPr><w:rFonts w:ascii="宋体" w:eastAsia="宋体" w:hAnsi="宋体"/><w:sz w:val="24"/>...'
# tests 35
# pass 33
# fail 2
[exit code: 1]
```

## Fix

- `build-docx.mjs`: `options.italic = true` -> `options.italics = true`.
- `build-docx.mjs`: new `mergeInteger` helper; `firstLineIndentChars` now uses it and rejects
  non-integers (`Number.isInteger`) with `expected an integer between 0 and 4`.
- `build-docx.mjs`: added the missing trailing newline (previous file ended `0x7D`; now ends `0x0A`).
- No change to design defaults or the blockquote `indentCm` 0–3 range (still `mergeNumber`).
- `export-book.test.mjs`: new `preserves italics and bold-italic when packing docx runs` test builds
  `*斜体* 与 ***粗斜体***。`, packs the document, unzips with jszip, extracts `<w:r>` elements by the
  text they contain, and asserts on real XML:
  - italic run: `/<w:i\/>/` present, `/<w:b\/>/` absent;
  - bold-italic run: both `/<w:b\/>/` and `/<w:i\/>/` present;
  - both runs must exist (`assert.ok`).

## GREEN

```powershell
node --test scripts/tests/export-book.test.mjs
```

```text
ok 33 - config validation merges defaults and rejects unknown fields
ok 35 - preserves italics and bold-italic when packing docx runs
# tests 35
# pass 35
# fail 0
# duration_ms 353.0152
```

Actual exported runs after the fix:

```xml
<w:r><w:rPr><w:rFonts w:ascii="宋体" w:eastAsia="宋体" w:hAnsi="宋体"/><w:i/><w:iCs/><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr><w:t xml:space="preserve">斜体</w:t></w:r>
<w:r><w:rPr><w:rFonts w:ascii="宋体" w:eastAsia="宋体" w:hAnsi="宋体"/><w:b/><w:bCs/><w:i/><w:iCs/><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr><w:t xml:space="preserve">粗斜体</w:t></w:r>
```

## Commit

Only the two task files were staged and committed:

```text
5ad6b873 fix(export): emit italics with docx italics option
 examples/skills/book-export/scripts/lib/build-docx.mjs | 18 +++++++++++++---
 scripts/tests/export-book.test.mjs                     | 26 +++++++++++++++++++
 2 files changed, 41 insertions(+), 3 deletions(-)
```

## Remaining concerns

- The regression asserts the exact `<w:i/>` token and requires the `<w:r>` block to contain the run
  text; this is structure-level proof, not a Word visual check.
- `firstLineIndentChars` integer validation still accepts `2.0` (as intended); fractional values such
  as `1.5` now produce an error string and keep the default (2).
- docx's forced `dcterms:created`/`dcterms:modified` timestamps and the structural-only nature of
  `validateDocx` remain as noted above.
