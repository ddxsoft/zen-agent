# Task 3 Report: 书稿夹具与注释检查器

- Repo: `E:\taiyi-soft\zen-agent`
- Base: `master` @ `1f86a858` (Tasks 1–2 complete, 12 tests passing)
- Commit: `5db0ad80 test(skill): add book annotation fixture and layout checker`
- Result: **DONE** — 18/18 tests pass, both CLI subcommands verified.

## What was done (TDD order)

1. **Step 1 — fixture**: created the 8 files under `tests/fixtures/book-annotation/`.
   Extracted every fenced block from the brief programmatically and compared it to the
   on-disk file; **8/8 byte-identical** (including trailing newline), so the long note
   bodies were not hand-approximated.
2. **Step 2 — failing tests**: appended `FIXTURE` + `CheckBookTests` to
   `scripts/tests/test_check_book_annotation.py`, also extracted verbatim from the
   brief's `python` block (2911 chars), inserted with two blank lines of separation.
   No existing test was touched.
3. **Step 3 — RED** (see evidence below).
4. **Step 4 — implementation**: added `TYPE_LIMITS`, `ID_RE`, `check_book()`, the
   `check-book` subparser, and refactored `main` to dispatch per command.
5. **Step 5 — GREEN** (see evidence below).
6. **Step 6 — commit**: only the 10 paths listed in the brief; `git add` used explicit
   paths (never `-A`), so the unrelated dirty briefs/reports/spec/plan in `.superpowers`
   and `docs` were left unstaged.

## RED evidence (before implementation)

Command: `python scripts/tests/test_check_book_annotation.py -v`

```
Ran 18 tests in 1.195s

FAILED (failures=6)
```

The 6 failures are exactly the new `CheckBookTests`, and the valid-fixture test shows
the intended root cause:

```
AssertionError: 2 != 0 : usage: check-book-annotation.py [-h] {validate-skill} ...
check-book-annotation.py: error: argument command: invalid choice: 'check-book' (choose from validate-skill)
```

The other five fail on their expected substrings (`'missing note' not found in ''`,
`'orphan note' ...`, `'direct quote not found' ...`, `'length' ...`,
`'duplicate id' ...`), i.e. RED for the right reason (command not registered), not
because of a fixture bug. The 12 pre-existing tests stayed green throughout.

## GREEN evidence (after implementation, re-run post-commit)

```
$ python -B scripts/tests/test_check_book_annotation.py -v
Ran 18 tests in 1.157s
OK

$ python -B scripts/check-book-annotation.py check-book tests/fixtures/book-annotation
book ok
exit=0

$ python -B scripts/check-book-annotation.py validate-skill examples/skills/book-annotation
skill ok
exit=0

$ git status --porcelain -- scripts tests     # (no output)
```

18 = 12 pre-existing + 6 new. The brief's stale "11 tests PASS" was ignored per the
controller resolution. `validate-skill` output and exit codes are unchanged.

## Files changed (commit `5db0ad80`, 10 files, +227/-0)

- `scripts/check-book-annotation.py` (+96)
- `scripts/tests/test_check_book_annotation.py` (+68)
- `tests/fixtures/book-annotation/00_meta/style.md` (4)
- `tests/fixtures/book-annotation/00_meta/note-types.md` (3)
- `tests/fixtures/book-annotation/00_meta/notes-examples/01.md` (3)
- `tests/fixtures/book-annotation/10_sources/txt/S001.txt` (4)
- `tests/fixtures/book-annotation/30_draft/ch01/01-1.md` (7)
- `tests/fixtures/book-annotation/40_notes/ch01-001.md` (14)
- `tests/fixtures/book-annotation/40_notes/ch01-002.md` (14)
- `tests/fixtures/book-annotation/40_notes/ch01-003.md` (14)

No Rust/Cargo changes; Python 3 standard library only.

## Self-review

- **Dispatch (controller resolution 1)**: `main` now branches on `args.command`.
  `check-book` calls `check_book()` and `return`s, so `validate_skill` is never invoked
  for it; `validate-skill` falls through to the original block, so its stdout
  (`skill ok` / one error per line) and 0/1 exit codes are untouched. `args.skill_dir`
  is only read on the `validate-skill` path, so the new subparser does not create an
  `AttributeError`.
- **No weakening of Task 1/2 hardening**: `parse_frontmatter`, `strip_fenced_code`, and
  `validate_skill` are unmodified (diff shows only additions above `check_book` and the
  `main` refactor). The 12 prior tests, including the fence-aware heading and 4-space
  `sources` cases, still pass.
- **Fixture math**: non-whitespace body lengths are 释义 80 (limit 60–120), 互文 114
  (80–150), 考据 138 (120–250) — all in range with margin; `test_too_long_fails` adds
  160 chars, pushing 释义 to 240 > 120, so it fails for the intended reason. All three
  anchors are substrings of the draft manuscript; all three `direct` quotes are
  substrings of `S001.txt` after `normalize()`.
- **CRLF safety**: repo emits `LF will be replaced by CRLF` warnings on this Windows
  checkout, but `check_book` compares against `normalize()`d text and length counts strip
  `\s+`, so a CRLF checkout cannot flip any test.
- **Commit hygiene**: `git add` was path-scoped; post-commit `git status` for
  `scripts`/`tests` is empty and the unrelated dirty files remain unstaged.

## Concerns

1. **A nonexistent or empty book root silently passes.** `check_book` globs
   `40_notes/*.md` and `30_draft/**/*.md`; if either directory (or the root itself) is
   missing, both collections are empty, no error is produced, and the CLI prints
   `book ok` with exit 0. Verified: `check-book tests/fixtures/book-annotation-missing`
   → `book ok`, exit 0. A typo'd path — or a book whose `40_notes` was never created —
   therefore reports success. Suggested one-line guard at the top of `check_book`:
   `if not root.is_dir(): return [f"missing book root {root}"]` (plus optional checks
   for `40_notes`/`30_draft`). I did **not** add it: it is outside the brief's stated
   code and outside the two controller resolutions, and no new test covers it. Flagging
   for the lead to accept or schedule as a follow-up.
2. **The 18 tests are not in CI.** `.github/workflows/ci.yml` only runs
   `unittest discover` for `packaging/team/tests` and `packaging/personal/tests`, so
   `scripts/tests/` runs only when invoked manually. This predates Task 3, but it means
   the fixture/checker has no regression gate.
3. **`check-book` duplicates id handling**: on a duplicate, the later file is reported
   and skipped, so a second copy contributes no length/anchor/quote checks. Correct for
   the current test (`duplicate id` is reported), but the skipped file's other defects
   stay invisible until the duplicate is resolved.
4. **Direct-quote matching is locator-blind.** The check only asks whether the quote is
   a substring of the source txt; it never verifies the quote sits under the declared
   `locator` page marker (`[[p.1]]`). A quote that exists on a different page of the same
   source passes. This is exactly what the brief specifies, so it is a design gap rather
   than a defect in the implementation.
5. **Cosmetic**: the brief's loop `for note_id, (data, body, path) in notes.items()`
   binds `path` without using it (kept verbatim for fidelity; harmless at runtime, would
   only matter if a linter were added).

## Post-review fix (approved follow-up, TDD)

Review approved `5db0ad80` and asked to close two fail-open gaps. Both were done
tests-first (RED → implement → GREEN), touching only `scripts/check-book-annotation.py`
and `scripts/tests/test_check_book_annotation.py`.

**RED** (before the fix): `Ran 21 tests ... FAILED (failures=3)` — exactly the three new
`CheckBookTests`: `test_missing_book_root_fails`, `test_empty_book_root_fails`,
`test_unknown_source_mode_fails`. The 18 prior tests stayed green.

**Fix 1 — root/layout guard** at the top of `check_book`:

```python
    if not root.is_dir():
        return [f"missing book root {root}"]
    errors: list[str] = []
    notes_dir = root / "40_notes"
    draft_dir = root / "30_draft"
    source_dir = root / "10_sources" / "txt"

    if not notes_dir.is_dir():
        errors.append(f"missing notes directory {notes_dir}")
    if not draft_dir.is_dir():
        errors.append(f"missing draft directory {draft_dir}")
```

A nonexistent root now exits 1 immediately instead of reporting `book ok`; a root that
exists but lacks either directory gets one explicit error per missing directory and
still runs the scan (so a note-only repo reports both layout and content problems).

**Fix 2 — `SOURCE_MODES = {"direct", "paraphrase"}`** plus per-source mode validation
after the required-key loop:

```python
            mode = str(source.get("mode", ""))
            if mode and mode not in SOURCE_MODES:
                errors.append(f"{note_id}: unknown source mode {mode}")
            if mode == "direct":
```

An empty `mode` is still covered solely by the existing `source missing mode` error (the
`if mode and ...` guard prevents a double report), and the direct-quote substring check
still runs only for `mode == "direct"`, so a typo like `Direkt` is now an error instead of
silently skipping evidence verification.

**New tests** (appended to `CheckBookTests`): nonexistent root → exit 1 +
`missing book root`; empty temp dir → exit 1 + both `missing notes directory` and
`missing draft directory`; `mode: direct` → `mode: Direkt` → exit 1 +
`unknown source mode`.

**Post-fix verification**:

```
$ python -B scripts/tests/test_check_book_annotation.py -v
Ran 21 tests in 1.378s
OK

$ python -B scripts/check-book-annotation.py check-book tests/fixtures/book-annotation
book ok                                                    (exit 0)

$ python -B scripts/check-book-annotation.py validate-skill examples/skills/book-annotation
skill ok                                                   (exit 0)

$ python -B scripts/check-book-annotation.py check-book tests/fixtures/book-annotation-missing
missing book root tests\fixtures\book-annotation-missing    (exit 1)
```

Concern 1 above is now resolved for the root and both directories.

## Remaining concerns after the fix

1. **`10_sources/txt` is still unguarded.** A book missing the source directory only
   fails when a `direct` note is checked (`missing source file S001.txt`); a
   `paraphrase`-only book never notices the missing evidence tree. Same class of bug as
   fix 1 — a guard mirroring the other two directories would close it, but it was outside
   the review's explicit scope and has no test.
2. **`paraphrase` is undocumented.** `examples/skills/book-annotation/SKILL.md` line 43
   names only `direct`; neither SKILL.md nor `references/` describes `paraphrase`. The
   validator now accepts a mode authors cannot discover, so the skill docs should list
   both modes (and ideally when to use each).
3. **No positive `paraphrase` test.** The fixture uses only `mode: direct`, so the pass
   path for `paraphrase` (no quote check, no error) is unverified; only its rejection
   neighbour (`Direkt`) is covered. Adding a `paraphrase` source to a fixture note would
   pin that behavior.
4. Concerns 2–5 from the pre-fix review still stand unchanged (no `scripts/tests/` CI
   job, duplicate-id files skipped for other checks, locator-blind quote matching,
   unused `path` binding).

## Report location

`E:\taiyi-soft\zen-agent\.superpowers\sdd\task-3-report.md` (not committed, per the
"commit only the listed files" instruction).
