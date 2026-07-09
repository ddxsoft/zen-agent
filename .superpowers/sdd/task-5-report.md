# Task 5 Report: Carry-Forward Regression, Coverage Matrix, And M1 Evidence

## Status

**DONE_WITH_CONCERNS**

## Commits

- (pending) `docs(v0.12.2): record M1 composer multiline and history evidence`

Base before work: `56a155e001cf56bf1713a61a1c2c739574c2eac1`

## Step 1: M1 Acceptance Gates

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
```

| Gate | Exit | Result |
|------|------|--------|
| `cargo test -p zen-agent-tui --test chat_composer_smoke -- --list` | 0 | PASS — 9 tests listed (`multiline_submit_preserves_newlines`, `history_recall_cycles`, etc.) |
| `cargo test -p zen-agent-tui --test chat_composer_smoke multiline_submit_preserves_newlines -q` | 0 | PASS — 1 passed |
| `cargo test -p zen-agent-tui --test chat_composer_smoke history_recall_cycles -q` | 0 | PASS — 1 passed |
| `cargo test -p zen-agent-tui --test chat_composer_smoke -q` | 0 | PASS — 9 passed |
| `cargo test -p zen-agent-tui --test tui_smoke interactive_chat -q` | 0 | PASS — 8 passed |
| `cargo test -p zen-agent-tui --test dashboard_chat_embed_smoke -q` | 0 | PASS — 17 passed |
| `cargo test -p zen-agent-tui --test dashboard_navigation_smoke -q` | 101 | **FAIL** — 16 passed, 1 failed (`existing_dashboard_once_helper_signature_is_preserved_for_status_smoke`) |
| `cargo test -p zen-agent-tui --test tui_client_boundary_smoke -q` | 0 | PASS — 9 passed |
| `cargo check -p zen-agent-tui --all-targets` | 0 | PASS |

### dashboard_navigation failure detail

```
assertion failed: lib.contains("endpoint: String,\n    width: u16,\n    height: u16")
```

Root cause: `bins/zen-agent-tui/src/lib.rs` uses CRLF (`\r\n`) on this Windows checkout; the static test matches LF (`\n`) only. `run_dashboard_once_for_test` signature is present and unchanged. Not an M1 functional regression.

## Step 2: Boundary Scans

| Scan | Exit | Result |
|------|------|--------|
| `rg ... composer.rs` (fs/sqlite/history files) | 1 | PASS — no matches |
| `rg ... composer_text` (src + tests) | 0 | PASS — test function name only (`chat_snapshot_refresh_preserves_local_composer_text`); no production field |
| `rg ... skill_names\|/skill` (composer.rs, chat_tab.rs) | 1 | PASS — no matches |

## Step 3: Package-Level TUI Regression

```powershell
cargo test -p zen-agent-tui -q --no-fail-fast
```

| Suite | Result |
|-------|--------|
| (lib unit) | 5 passed |
| chat_composer_smoke | 9 passed |
| dashboard_channels_mcp_smoke | 25 passed |
| dashboard_chat_embed_smoke | 17 passed |
| dashboard_diagnostics_smoke | 6 passed |
| dashboard_navigation_smoke | 16 passed, **1 failed** (CRLF static test) |
| dashboard_status_tasks_smoke | 19 passed |
| tui_client_boundary_smoke | 9 passed |
| tui_config_smoke | 3 passed |
| tui_smoke | 93 passed |

**Package total:** 202 passed, 1 failed (exit 101).

Pre-existing `zen-agent-app` warnings only; unrelated to M1 composer.

## Step 4: Coverage Matrix

Added top row `v0.12.2-M1-composer-multiline-history` to `docs/quality/test-coverage-matrix.md` (verbatim from brief).

## Step 5: Implementation Evidence

Created `docs/plans/v0.12.2/2026-07-09-zen-agent-v0.12.2-m1-implementation-evidence.md` with preflight, gate outcomes, boundary scans, package regression, and explicit non-claims.

## Step 6: Commit

Pending: `docs(v0.12.2): record M1 composer multiline and history evidence`

## Concerns

1. `dashboard_navigation_smoke` static signature test fails on Windows CRLF — environmental, not M1 behavior.
2. Package-level `cargo test -p zen-agent-tui -q` therefore exits 101 until that carry-forward test is made line-ending agnostic.

## Out of Scope (not done)

- Skill injection (M2), session sidebar (M3), streaming (M4), zen chat REPL (M5)
- Fixing CRLF static test (outside Task 5 docs scope)

## Final Review Fix: Trailing Blank Composer Line (Important)

**Status:** FIXED

**Commit:** `fix(tui): preserve trailing blank composer line after Alt+Enter`

**Root cause:** `render_chat_tab_lines` iterated `state.composer.display_text().lines()`, which drops a trailing empty line after Alt+Enter (`"line1\n"` → one rendered line). Because `display_text()` was non-empty, the `composer: ` empty fallback was skipped, so Alt+Enter looked like a no-op.

**Fix:** Render directly from `state.composer.lines` (owned by `ComposerState`) instead of splitting `display_text()`.

**Files:**
- `bins/zen-agent-tui/src/dashboard/chat_tab.rs` — composer render loop
- `bins/zen-agent-tui/tests/dashboard_chat_embed_smoke.rs` — `chat_tab_render_preserves_trailing_blank_composer_line_after_alt_enter`

**Verification:**

| Test | Result |
|------|--------|
| `cargo test -p zen-agent-tui --test chat_composer_smoke -q` | PASS — 9 passed |
| `cargo test -p zen-agent-tui --test dashboard_chat_embed_smoke -q` | PASS — 18 passed (includes new test) |
