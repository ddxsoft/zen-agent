# Task 1 Report: Classify `prompt.turn_busy` as `category: turn`

## Status

**DONE**

## Commits

| SHA | Subject |
|-----|---------|
| `f9d39c66` | fix(cli): classify prompt.turn_busy as category turn |

## TDD Evidence

### RED (Step 2)

Command:

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-cli --test cli_smoke format_operator_error_maps_turn_busy -q
```

Result: **FAILED** — assertion `rendered.contains("category: turn")` failed; output was `category: unknown`.

### GREEN (Step 4)

Same command. Result: **PASSED** (1 passed).

Regression check:

```powershell
cargo test -p zen-agent-cli --test cli_smoke cli_formats_control_plane_errors_with_operator_category -q
```

Result: **PASSED** (1 passed).

## Changes

### `bins/zen-agent-cli/src/lib.rs`

- Added early `prompt.turn_busy` arm at top of `format_operator_error` category chain → `"turn"`.
- When category is `"turn"`, append hint line: `hint: zen interrupt-session <session_id>`.
- All other categories unchanged.

### `bins/zen-agent-cli/tests/cli_smoke.rs`

- Added `format_operator_error_maps_turn_busy` test per plan (asserts `category: turn`, `prompt.turn_busy`, `zen interrupt-session`).

## Self-Review

| Check | Result |
|-------|--------|
| Scope limited to Task 1 | Yes — only `format_operator_error` + one test |
| `prompt.turn_busy` checked before other branches | Yes — first arm in if-chain |
| Other categories unaffected | Yes — regression test passes |
| Hint only on `turn` category | Yes — conditional format branch |
| TDD order (test before impl) | Yes — RED confirmed before GREEN |
| Commit message matches plan | Yes |

## Concerns

1. **Disk space (environmental):** E: drive was nearly full (~30 MB free) at session start; cleared `target/debug/incremental` (~9.8 GB) to unblock builds. Not a code issue; recommend monitoring E: free space during CI/local builds.
2. **Pre-existing warnings:** `zen-agent-app` emits unused-import/dead-code warnings during CLI test builds; unrelated to this change.

## Files Touched

- `bins/zen-agent-cli/src/lib.rs`
- `bins/zen-agent-cli/tests/cli_smoke.rs`

## Out of Scope (not touched)

- Approval next-id, REPL, skills attach UX (later plan tasks)
