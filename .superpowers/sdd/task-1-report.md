# Task 1 Report: Skill 骨架与离线校验器

**Status:** DONE
**Commit:** `01ae936c` — feat(skill): add book annotation skill skeleton and validator
**Branch:** master
**Date:** 2026-12-12

## What I implemented

Task 1 of the v0.28.1 book annotation assistant, following the brief's steps in order with
strict TDD (test first, watch it fail, then implement):

1. `scripts/tests/test_check_book_annotation.py` — three `unittest` cases driving the CLI via
   `subprocess`:
   - valid package passes with `skill ok` on stdout and exit 0,
   - replacing the `## Evidence` heading triggers `missing heading` and non-zero exit,
   - stripping the frontmatter triggers `frontmatter` and non-zero exit.
2. `scripts/check-book-annotation.py` — stdlib-only offline validator:
   - `normalize()`, `parse_frontmatter()` (minimal YAML subset), `validate_skill(root) -> list[str]`,
     `main(argv)`;
   - `validate-skill <dir>` subcommand; exit 0 on pass, 1 on validation errors (messages on stdout),
     argparse usage errors exit 2;
   - checks: SKILL.md presence, frontmatter presence, required frontmatter keys
     (`name`, `description`, `version`, `category`), `name == book-annotation`, all 8 required
     headings, and absence of `TODO`/`TBD`.
3. `examples/skills/book-annotation/SKILL.md` — the skill skeleton (frontmatter + When to use,
   Before drafting, Evidence, Draft, Self-check, Write back, Batch, Do not).

All three files are byte-for-byte identical to the code blocks in
`.superpowers/sdd/task-1-brief.md` (verified programmatically by extracting the fenced blocks from
the brief and diffing against the working files: all three reported `MATCH`).

## RED / GREEN evidence

### RED #1 — test file exists, validator does not

Command: `python scripts/tests/test_check_book_annotation.py -v`

```text
test_missing_frontmatter_fails ... ERROR
test_missing_heading_fails ... ERROR
test_valid_skill_package_passes ... FAIL

AssertionError: 2 != 0 : C:\Users\...\python.exe: can't open file
'E:\taiyi-soft\zen-agent\scripts\check-book-annotation.py':
[Errno 2] No such file or directory

FileNotFoundError: [WinError 3] 系统找不到指定的路径。:
'E:\taiyi-soft\zen-agent\examples\skills\book-annotation'

Ran 3 tests in 0.041s
FAILED (failures=1, errors=2)
```

Matches the brief's expected failure (`can't open file ... check-book-annotation.py` /
`FileNotFoundError`).

### RED #2 — validator exists, SKILL.md does not

Command: same.

```text
test_missing_frontmatter_fails ... ERROR
test_missing_heading_fails ... ERROR
test_valid_skill_package_passes ... FAIL

AssertionError: 1 != 0 : missing E:\taiyi-soft\zen-agent\examples\skills\book-annotation\SKILL.md

Ran 3 tests in 0.066s
FAILED (failures=1, errors=2)
```

Matches the brief's expected failure (`missing .../SKILL.md`). The two `copytree` errors are the
same missing-directory consequence, since the fixture directory does not exist yet.

### GREEN — after SKILL.md

Command: `python scripts/check-book-annotation.py validate-skill examples/skills/book-annotation`

```text
skill ok
[validator exit=0]
```

Command: `python scripts/tests/test_check_book_annotation.py -v`

```text
test_missing_frontmatter_fails (__main__.ValidateSkillTests.test_missing_frontmatter_fails) ... ok
test_missing_heading_fails (__main__.ValidateSkillTests.test_missing_heading_fails) ... ok
test_valid_skill_package_passes (__main__.ValidateSkillTests.test_valid_skill_package_passes) ... ok

----------------------------------------------------------------------
Ran 3 tests in 0.173s

OK
[tests exit=0]
```

Re-ran both after the commit: identical result (validator exit 0, 3/3 tests OK, working tree clean
for the three task paths).

## Files changed

Commit `01ae936c`, exactly three paths (`git add -- <each path>`, never `git add -A`):

| File | Change |
| --- | --- |
| `scripts/check-book-annotation.py` | new, 103 lines |
| `scripts/tests/test_check_book_annotation.py` | new, 50 lines |
| `examples/skills/book-annotation/SKILL.md` | new, 69 lines |

`3 files changed, 222 insertions(+)`. No Rust, Cargo, v0.28.0, or annotation-spec files touched.
Pre-existing dirty files (`.superpowers/sdd/progress.md`, `.superpowers/sdd/task-1-brief.md`,
`docs/superpowers/specs/2026-12-11-...-design.md`, untracked plan) were left unstaged.

## Self-review findings

- **Verbatim compliance:** byte-identical to the brief for all three files (diff check `MATCH`).
  Note: the Chinese typographic quotes (“ ”) and en dashes (–) in SKILL.md are the brief's, not
  ASCII substitutes.
- **CLI contract:** `validate-skill` returns 0/1 as specified; errors go to stdout; no stack traces
  leaked on validation failures.
- **Interface for later tasks:** `validate_skill(root: Path) -> list[str]` is imported-callable and
  returns an error list, so later tasks can extend it without touching the CLI contract.
- **Encoding/line endings:** files are UTF-8 without BOM, LF endings; the commit blobs are LF
  (git warned that a future checkout may store CRLF per repo config — no content impact).
- **Scope discipline:** only the three brief paths added; unrelated dirty files untouched; no
  `git add -A`.
- **No unused-import failures:** validator imports `re` but does not use it (verbatim from the
  brief). Harmless at runtime; flagged below in case the brief is tightened later.
- **Tests are behavioral, not mocked:** they invoke the real CLI as a subprocess against the real
  skill directory and against mutated temp copies, so they exercise the actual contract.

## Concerns

1. **Unused `re` import** in `scripts/check-book-annotation.py` (verbatim from the brief). If the
   repo later adds a Python linter gate, this will flag; trivial to remove when allowed.
2. **Minimal frontmatter parser:** the YAML subset only understands top-level scalars plus a
   `sources:` list of maps; block lists (`tags:`) are treated as an empty scalar and other nested
   keys are ignored. Sufficient for this SKILL.md, but later tasks that need `tags`/`references`
   metadata validated will need to extend `parse_frontmatter`.
3. **Substring heading check:** `heading not in text` would also match inside fenced code blocks or
   accept `### Evidence` (it contains `## Evidence`). This is the brief's specified behavior; if
   strict Markdown heading parsing is desired, it should be a follow-up change with its own test.
4. **Docstring scope:** the module docstring says "and a Markdown book layout", but the
   `validate-book`-style command described by the broader plan is not part of Task 1. Reserved for
   later tasks; currently only `validate-skill` is registered.
5. **Tests depend on the shipped SKILL.md:** the `copytree` fixtures fail loudly if
   `examples/skills/book-annotation` is ever renamed/moved, which is intentional coupling to the
   deliverable but worth knowing for future refactors.

---

# Fix round 1 — review feedback

**Commit:** `2c3af1cd` — fix(skill): harden frontmatter parsing and heading validation
**Scope:** `scripts/check-book-annotation.py`, `scripts/tests/test_check_book_annotation.py` only
(117 insertions, 25 deletions). SKILL.md and every other file untouched; `git add -- <two paths>`
used, no `git add -A`.

## Important 1 — frontmatter parsing crash (fixed)

`parse_frontmatter` now derives indentation per line instead of matching fixed 2-space/4-space
prefixes:

- any `- key: value` line indented under `sources:` starts a new entry (2-, 4-, or deeper);
- continuation `key: value` lines extend the current entry only when their indent exceeds the
  current item's dash indent;
- a nested line appearing before the first `- ` entry (`sources:` followed by a 4-space line)
  is ignored, so `data["sources"][-1]` is never indexed on an empty list.

Regression tests added: `test_four_space_sources_block_does_not_crash` (exact block from the
review, asserts no `Traceback` and return code in `(0, 1)`) and
`test_sources_entry_before_list_items_does_not_crash` (the empty-list path).

RED before the fix:

```text
FAIL: test_four_space_sources_block_does_not_crash
AssertionError: 'Traceback' unexpectedly found in
'... File "scripts/check-book-annotation.py", line 48, in parse_frontmatter
    data["sources"][-1][key.strip()] = value.strip().strip(\'"\')
    ~~~~~~~~~~~~~~~^^^^
IndexError: list index out of range'
FAIL: test_sources_entry_before_list_items_does_not_crash
(same IndexError traceback)
```

## Important 2 — heading check (fixed)

Added `strip_fenced_code(text)`, which drops ``` and ~~~ fenced blocks (including longer fences)
before heading validation. Each required heading is then matched on its own line with
`re.match(rf"{re.escape(heading)}\s*$", line)`, so `### Evidence` no longer satisfies
`## Evidence` and a heading that exists only inside a fence is missing.

Regression tests: `test_demoted_heading_fails` (`### Evidence` → exit 1, `missing heading ##
Evidence`) and `test_heading_only_inside_fence_fails` (real `## Batch` removed, copy appended
inside a ```text fence → exit 1, `missing heading ## Batch`).

RED before the fix:

```text
FAIL: test_demoted_heading_fails
AssertionError: 0 != 1 : skill ok
FAIL: test_heading_only_inside_fence_fails
AssertionError: 0 != 1 : skill ok
```

## Cheap Minors (all fixed)

- `skill.exists()` → `skill.is_file()`.
- Removed the unreachable `return 2` (the single-subcommand dispatch is now a straight path after
  `parse_args`; argparse still exits 2 on usage errors — re-verified).
- `parse_frontmatter` and `data` annotated as `dict[str, Any]`, with `Any` imported from `typing`.
- Validation-failure tests now assert `assertEqual(result.returncode, 1)` instead of
  `assertNotEqual(..., 0)`.
- `import re` is now genuinely used (fence detection + heading regex).

## GREEN after the fix

Command: `python scripts/tests/test_check_book_annotation.py -v`

```text
test_demoted_heading_fails ... ok
test_four_space_sources_block_does_not_crash ... ok
test_heading_only_inside_fence_fails ... ok
test_missing_frontmatter_fails ... ok
test_missing_heading_fails ... ok
test_sources_entry_before_list_items_does_not_crash ... ok
test_valid_skill_package_passes ... ok

----------------------------------------------------------------------
Ran 7 tests in 0.425s

OK
[tests exit=0]
```

Command: `python scripts/check-book-annotation.py validate-skill examples/skills/book-annotation`

```text
skill ok
[validator exit=0]
```

Also re-verified by direct import call that both 2-space and 4-space `sources:` blocks produce the
same parsed entries, and that a stray 4-space field under `sources:` yields an empty list without
raising.

## Fix-round self-review / remaining concerns

- The parser is still a deliberately minimal YAML subset: block sequences other than `sources:` are
  ignored (e.g. `tags:`), nested maps inside a source entry are flattened to strings, and YAML
  anchors/multiline scalars are unsupported. Adequate for the current SKILL.md; a later task that
  validates richer frontmatter will need a real parser or a broader subset.
- Fenced-code stripping follows CommonMark-style fence rules only loosely: a closing fence must use
  the same character and be at least as long as the opener; an indented fence is treated as a fence.
  Good enough for SKILL.md, but not a full Markdown parser.
- Heading lines must start at column 0 (per the review's `re.match` recipe); a heading indented up to
  3 spaces (CommonMark-legal) would be reported as missing. Intentional strictness for now.
- Verified working tree contains only the two committed files for this fix; the untracked
  `scripts/__pycache__` created by an ad-hoc import probe during verification was deleted before
  commit.
