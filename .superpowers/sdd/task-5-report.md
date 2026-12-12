# Task 5 Report: 操作指南与验收记录

- Status: DONE_WITH_CONCERNS
- Date: 2026-12-12
- Repo: `E:\taiyi-soft\zen-agent`, branch `master`
- Base HEAD: `7bb40266`
- Commit: `7fc4d5c2 docs: add v0.28.1 annotation guide and validation record`
- Files committed (2, exactly):
  - `docs/operations/2026-12-12-book-annotation-guide.md` (new, 83 lines)
  - `docs/plans/v0.28.1/validation.md` (new, 49 lines)

## Work performed

1. Created the operations guide from the brief, plus controller resolutions:
   - Documented `source.mode` values explicitly: `direct`（逐字引文，`quote` 必须是 `10_sources/txt/<source_id>.txt` 的精确子串，检查器逐字比对）and `paraphrase`（转述，不要求逐字，不参与逐字比对，但 `source_id`/`locator` 仍必填）。
   - Added a "文风模板" section pointing to `skills/book-annotation/references/style-template.md`（文风宪章模板，复制到 `00_meta/style.md` 后改写）。
   - Added a "注文格式" section with the frontmatter example and the two mode values.
   - Noted `zen skill catalog check` requires a running service; offline checker is the fallback.
   - Documented direct-quote mismatch behavior as "降级为 `paraphrase` 或标注待核，不改引文本身".
2. Ran all required commands and captured real exit codes/outputs (below).
3. Created `validation.md` with the actual table, `PARTIAL` verdict (not PASS), and the BLOCKED note referencing `dogfooding.md`.
4. Staged only the two docs (`git add -- <two files>`, never `-A`), ran `git diff --cached --check` (exit 0), committed.
5. Verified commit contains exactly 2 files.

## Commands, exit codes, results

| # | Command | Exit | Actual output / one-line result |
| --- | --- | --- | --- |
| 1 | `python scripts/check-book-annotation.py validate-skill examples/skills/book-annotation` | 0 | `skill ok` |
| 2 | `python scripts/check-book-annotation.py check-book tests/fixtures/book-annotation` | 0 | `book ok` |
| 3 | `python scripts/tests/test_check_book_annotation.py -v` | 0 | `Ran 21 tests in 1.939s` → `OK` (21/21) |
| 4 | `zen skill catalog check book-annotation --json` | 4 | `{"schema_version":1,"ok":false,"error":{"category":"service_unreachable","code":"UNAVAILABLE","message":"RPC failed (UNAVAILABLE): tcp connect error"}}` → **BLOCKED** |
| 5 | `zen skill catalog dry-run book-annotation --prompt "为 [[注:示例]] 写一条释义注" --json` | 4 | same `service_unreachable` / `UNAVAILABLE` / `tcp connect error` → **BLOCKED** |
| 6 | `git diff --check` | 2 | 5 pre-existing warnings: `.superpowers/sdd/task-1..5-brief.md: new blank line at EOF.` — none in the two new docs |
| — | `git diff --cached --check` (after staging only the two docs) | 0 | clean (only CRLF-conversion warnings from Git, harmless) |
| — | `git commit -m "docs: add v0.28.1 annotation guide and validation record"` | 0 | `[master 7fc4d5c2] ... 2 files changed, 132 insertions(+)` |

`zen` resolved to `e:\taiyi-soft\zen-agent\target\release\zen.exe`; binary exists but no service is listening, matching `dogfooding.md`'s BLOCKED finding.

## Verification summary

- Offline artifacts (skill package, checker, fixture, 21 tests) all pass with exit 0.
- `zen skill catalog check/dry-run` fail closed with exit 4 `service_unreachable`; recorded as BLOCKED, not PASS.
- `git diff --check` exits 2 due to **pre-existing** blank-line-at-EOF in `.superpowers/sdd/task-*-brief.md` (modified before this task; not touched by it). The two committed docs are whitespace-clean per `git diff --cached --check`.
- Overall verdict in `validation.md`: **PARTIAL** (static delivery complete; live service + real dogfooding BLOCKED).
- Commit `7fc4d5c2` contains only the two intended files; no Rust/Cargo changes, no push, no tag.

## Concerns

1. The brief expected `git diff --check` to be silent; actual exit is 2 because of 5 pre-existing `.superpowers/sdd/task-*-brief.md` EOF blank lines owned by the controller/other tasks. I did not modify those files (they are outside Task 5 scope and already dirty before this task). Recorded honestly in `validation.md` rather than faking a clean result.
2. `zen skill catalog check/dry-run` cannot be exercised without a running zen service; both are BLOCKED with the real error payload, per controller resolution #1.
3. Real dogfooding remains BLOCKED (no manuscript dir, no running service, no configured model / `book-sources` backend), per controller resolution #2; `validation.md` records PARTIAL and points to `dogfooding.md`.
4. `scripts/tests/__pycache__/` remains untracked from running the tests; it was not staged or committed.