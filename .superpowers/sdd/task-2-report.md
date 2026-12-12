# Task 2 Report: 三类注模板与文风模板

**Status:** DONE
**Commit:** `bb04977d` — docs(skill): add annotation note templates and style guide
**Base:** `2c3af1cd` (master)
**Branch:** master
**Date:** 2026-12-12

## What I implemented

Brief followed in order with strict TDD (tests first, watched them fail, then implementation).

1. `scripts/tests/test_check_book_annotation.py` — appended exactly the two cases from the brief's
   Step 1 to `ValidateSkillTests`:
   - `test_missing_reference_fails` — copy of the skill dir with `references/note-types.md`
     removed must exit non-zero with `missing reference`;
   - `test_missing_reference_heading_fails` — `## 考据` renamed to `## 考证` must exit non-zero
     with `missing reference heading`.
2. `scripts/check-book-annotation.py` — added the `REQUIRED_REFERENCES` constant after
   `REQUIRED_FRONTMATTER` and the reference loop immediately before `return errors` in
   `validate_skill`, verbatim per Steps 3. Existing checks (frontmatter parser, fence-aware heading
   validation) were not touched: the commit is purely additive (157 insertions, 0 deletions).
3. `examples/skills/book-annotation/references/note-types.md` — 三类注模板 (释义 / 考据 / 互文 +
   通用禁令), verbatim.
4. `examples/skills/book-annotation/references/style-template.md` — 文风宪章模板 (声音 / 句式禁令 /
   引注格式 / 范文 / 修改记录), verbatim.

## RED evidence

Command: `python scripts/tests/test_check_book_annotation.py -v` (after Step 1, before Step 3/4)

```text
test_demoted_heading_fails ... ok
test_four_space_sources_block_does_not_crash ... ok
test_heading_only_inside_fence_fails ... ok
test_missing_frontmatter_fails ... ok
test_missing_heading_fails ... ok
test_missing_reference_fails ... FAIL
test_missing_reference_heading_fails ... ERROR
test_sources_entry_before_list_items_does_not_crash ... ok
test_valid_skill_package_passes ... ok

FAIL: test_missing_reference_fails
  self.assertNotEqual(result.returncode, 0)
AssertionError: 0 == 0

ERROR: test_missing_reference_heading_fails
  text = path.read_text(encoding="utf-8").replace("## 考据", "## 考证")
FileNotFoundError: [Errno 2] No such file or directory:
  '...\book-annotation\references\note-types.md'

Ran 9 tests in 0.543s
FAILED (failures=1, errors=1)
```

Both fail for the expected reason: the reference files do not exist yet, and the validator has no
reference check (hence `0 == 0`). `test_missing_reference_heading_fails` surfaces as an ERROR rather
than a FAIL because its setup or the file must exist before it can be edited; that is the same root
cause (missing reference file), and the test is a genuine FAIL once the file exists without the
required heading (see GREEN).

## GREEN evidence

Command: `python scripts/check-book-annotation.py validate-skill examples/skills/book-annotation`

```text
skill ok
```

Command: `python scripts/tests/test_check_book_annotation.py -v`

```text
test_demoted_heading_fails ... ok
test_four_space_sources_block_does_not_crash ... ok
test_heading_only_inside_fence_fails ... ok
test_missing_frontmatter_fails ... ok
test_missing_heading_fails ... ok
test_missing_reference_fails ... ok
test_missing_reference_heading_fails ... ok
test_sources_entry_before_list_items_does_not_crash ... ok
test_valid_skill_package_passes ... ok

Ran 9 tests in 0.574s
OK
```

9 tests (7 from Task 1 including its 4 review regressions + 2 new), all pass. The brief's "5 tests"
is a stale count written before the Task 1 review added regression tests; requirement is "all pass".

## Extra verification beyond the two committed tests

The committed heading test covers `references/note-types.md`; `style-template.md` and the missing-file
branch for every reference are exercised by the same shared loop, and were verified manually in temp
copies (byte-safe stdout capture, Windows console is cp936 so Chinese text is decoded as GBK):

```text
style heading mutated (## 句式禁令 -> ## 句式要求) -> rc=1 "missing reference heading ## **** in references/style-template.md"
style-template removed                           -> rc=1 "missing reference references/style-template.md"
note-types removed                               -> rc=1 "missing reference references/note-types.md"
```

These checks ran only against copies in `TemporaryDirectory()`; `git status --porcelain -- scripts
examples` remained empty for the task paths afterwards.

## Files changed (exactly the four permitted)

```text
A  examples/skills/book-annotation/references/note-types.md    +82
A  examples/skills/book-annotation/references/style-template.md +40
M  scripts/check-book-annotation.py                             +13
M  scripts/tests/test_check_book_annotation.py                  +22
4 files changed, 157 insertions(+)
```

`git status --porcelain -- scripts examples` after commit is empty. No Rust/Cargo changes, Python
stdlib only (`argparse`, `re`, `sys`, `pathlib`, `typing` in the validator; `unittest`, `subprocess`,
`tempfile`, `shutil` in tests).

## Verbatim check

Programmatically extracted the Step 4/5 fenced blocks from `.superpowers/sdd/task-2-brief.md` and
diffed against the working files:

```text
note-types.md:     verbatim=True bytes=3051 bom=False crlf=False
style-template.md: verbatim=True bytes=1719 bom=False crlf=False
```

Committed blobs re-checked from git objects: LF-only, UTF-8, trailing newline present, equal to the
working copies (git normalizes line endings on add; `core.autocrlf=true` only affects checkout). The
first write dropped the final newline, so both files were re-saved with a trailing newline to match
the brief and repo convention before committing.

## Self-review

- [x] Tests written and watched failing before implementation (RED above).
- [x] Failure reason is the missing feature/file, not a typo.
- [x] Minimal implementation: constant + loop only, no refactor of Task 1 logic.
- [x] Task 1 hardening preserved: `parse_frontmatter` untouched; `strip_fenced_code` still used for
      `SKILL.md` headings; diff is additive only.
- [x] Error text matches the brief's contract: `missing reference {rel}` and
      `missing reference heading {heading} in {rel}`.
- [x] Both reference files byte-identical to the brief.
- [x] Validator prints `skill ok` and exits 0 on the real skill package.
- [x] All 9 tests pass; output otherwise pristine.
- [x] Commit contains only the four permitted paths (`git add --` with explicit paths, never `-A`).
- [x] Pre-existing unrelated working-tree changes (`progress.md`, briefs, docs, the untracked plan)
      left untouched and unstaged.

## Concerns

1. **Stale count in the brief.** Step 6 says "5 tests PASS"; the suite is 7 before this task and 9
   after. Treated the requirement as "all tests pass" per the task instructions. If a later gate
   greps for "5 tests", it will be wrong.
2. **Diagnostic value of `test_missing_reference_heading_fails` on a fresh tree.** Its setup does an
   unguarded `read_text` on `references/note-types.md`; in a tree that lacks that file (i.e. before
   this commit) it errors instead of failing cleanly. Post-commit that cannot happen, and the brief
   specified the code verbatim, so I did not add a guard — but a `self.assertTrue(path.is_file(...))`
   precondition would make the failure mode clearer if these references are ever moved.
3. **Heading check is substring-based** (`heading not in content`), so `## 释义` inside a fenced code
   block, or a longer heading containing that string, would satisfy the check for the references.
   The brief specified this; it is weaker than the fence-aware line-anchored check Task 1 added for
   `SKILL.md`. Acceptable for prose templates, but worth aligning if the references grow code samples.
4. **`style-template.md` has no dedicated committed test.** Only `note-types.md` is asserted in the
   new tests; style-template coverage is the shared loop plus my manual check above. Adding a third
   test was outside the brief's exact test list.
5. **Windows console encoding.** The validator emits Chinese headings in error text via `print`; when
   stdout is a pipe the process uses the locale encoding (cp936 here). Non-GBK headings would raise
   `UnicodeEncodeError`; all current headings are GBK-encodable. Pre-existing behavior, unchanged.

---

# Follow-up fix (review feedback)

**Status:** DONE
**Commit:** `1f86a858` — fix(skill): make reference heading check fence-aware and harden reads
**Base:** `bb04977d` (previous task-2 commit)
**Scope:** `scripts/check-book-annotation.py` + `scripts/tests/test_check_book_annotation.py` only.

## What the review found

Concern 3 above was valid and Important: the reference-heading check was substring-based, so
`### 释义` satisfied it, and a required heading buried in a fenced code block satisfied it too. Task 1
already had a fence-aware, line-anchored helper (`strip_fenced_code` + anchored `re.match`), which the
`SKILL.md` heading check uses; the reference check now reuses it.

## Changes

1. `validate_skill`, reference loop — heading check now:
   ```python
   visible = strip_fenced_code(content)
   for heading in headings:
       pattern = rf"{re.escape(heading)}\s*$"
       if not any(re.match(pattern, line) for line in visible):
           errors.append(f"missing reference heading {heading} in {rel}")
   ```
   Error text unchanged. `strip_fenced_code` returns `list[str]`, so the loop iterates the list
   directly; the requested `visible.splitlines()` would have raised `AttributeError` on a list
   (semantics identical, attribute corrected).
2. File access hardened: `path.exists()` → `path.is_file()` (a directory at the reference path is now
   `missing reference`, not an `IsADirectoryError`), and `read_text` wrapped in
   `try/except (OSError, UnicodeDecodeError)` appending `cannot read reference {rel}` and continuing.
3. Tests: 3 new regression cases (demoted `### 考据`, `## 互文` only inside a fence, `## 句式禁令` →
   `## 禁用` in `style-template.md`) and the existing `test_missing_reference_fails` strengthened with
   `assertTrue(reference.is_file())`, unconditional `unlink()`, `assertEqual(returncode, 1)` and
   `result.stdout + result.stderr` in the message.
4. `SKILL.md` and both reference `.md` files were not touched (verified by the commit's path list).

## RED evidence (tests added before the fix)

`python scripts/tests/test_check_book_annotation.py -v` → `Ran 12 tests ... FAILED (failures=2)`

```text
test_demoted_reference_heading_fails ... FAIL
  AssertionError: 0 != 1 : skill ok
test_fenced_reference_heading_fails ... FAIL
  AssertionError: 0 != 1 : skill ok
```

Both weakened cases were accepted (`skill ok`, exit 0) exactly as the review described. The third new
test, `test_style_template_heading_fails`, passed immediately because renaming a heading still broke
the old substring check; it is a coverage guard for `style-template.md`, not a behavior red.

## GREEN evidence

`python scripts/tests/test_check_book_annotation.py -v`

```text
test_demoted_heading_fails ... ok
test_demoted_reference_heading_fails ... ok
test_fenced_reference_heading_fails ... ok
test_four_space_sources_block_does_not_crash ... ok
test_heading_only_inside_fence_fails ... ok
test_missing_frontmatter_fails ... ok
test_missing_heading_fails ... ok
test_missing_reference_fails ... ok
test_missing_reference_heading_fails ... ok
test_sources_entry_before_list_items_does_not_crash ... ok
test_style_template_heading_fails ... ok
test_valid_skill_package_passes ... ok

Ran 12 tests in 0.770s
OK
```

`python scripts/check-book-annotation.py validate-skill examples/skills/book-annotation`

```text
skill ok
```

12 tests (9 prior + 3 new), all passing; validator still exits 0 on the real package.

## Manual checks of the hardened branches (temp copies, not committed as tests)

```text
invalid UTF-8 in note-types.md      -> rc=1 'cannot read reference'      (new except branch)
tilde-fenced heading                -> rc=1 'missing reference heading'  (~~~ fences stripped)
4-backtick fence wrapping ```       -> rc=1 'missing reference heading'  (nested fence length)
heading with trailing spaces        -> rc=0 'skill ok'                   (\s*$ still tolerant)
reference path is a directory       -> rc=1 'missing reference'          (is_file hardening)
```

The `cannot read reference` branch has no committed test (hard to trigger portably without relying on
permissions); the manual check above exercises it. Happy to add an invalid-UTF-8 test if wanted.

## Concerns after the fix

1. **Error text is not fully discriminating by substring.** `missing reference heading` contains
   `missing reference`, so a substring assertion for the latter also matches the former. Existing tests
   are still valid, but a future assertion that specifically wants the missing-file case should assert
   `f"missing reference {rel}"`.
2. **`\s*$` accepts trailing whitespace** after a heading (verified above, exit 0). This matches
   Task 1's `SKILL.md` behavior and is intentional tolerance, not a weakening: a heading line still
   must start at column 0 with exactly two `#` characters.
3. **The heading check is line-anchored, not setext- or indent-aware.** An indented `  ## 释义` will
   not match (correct for Markdown ATX headings at that indent being code/blockquote content), but an
   ATX heading inside an HTML `<!-- -->` comment would count. Out of scope; noted for completeness.
