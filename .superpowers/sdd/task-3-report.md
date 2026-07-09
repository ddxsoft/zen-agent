# Task 3 Report: Add TUI Session Sidebar State And Rendering

## Status

**DONE**

## Commit

| SHA | Subject |
|-----|---------|
| `45311cb` | feat(tui): add chat session sidebar state |

## Summary

Added in-memory `SessionSidebarState` with selection/navigation/confirm-switch helpers and `render_session_sidebar_lines` for redacted sidebar output. Re-exported `list_sessions`, `SessionListItemSnapshot`, and `SessionListSnapshot` from the TUI client module. No ChatTab key handling or Dashboard dispatch wiring (Tasks 4–5 scope).

## TDD Evidence

### RED (Step 2)

```
error[E0432]: unresolved import `zen_agent_tui::dashboard::session_sidebar`
  --> bins/zen-agent-tui/tests/chat_session_sidebar_smoke.rs:2:31
```

Test file existed; `session_sidebar` module did not. Failure reason matches plan expectation.

### GREEN (Step 4)

```
cargo test -p zen-agent-tui --test chat_session_sidebar_smoke -- --list
  sidebar_navigation_clamps_to_available_sessions: test
  sidebar_records_pending_switch_confirmation: test
  sidebar_renders_redacted_recent_sessions_and_selection: test
  3 tests, 0 benchmarks

cargo test -p zen-agent-tui --test chat_session_sidebar_smoke sidebar_renders_redacted_recent_sessions_and_selection -q  → ok
cargo test -p zen-agent-tui --test chat_session_sidebar_smoke sidebar_navigation_clamps_to_available_sessions -q      → ok
cargo test -p zen-agent-tui --test chat_session_sidebar_smoke sidebar_records_pending_switch_confirmation -q          → ok
```

All three smoke tests pass.

## Files Changed

| File | Action |
|------|--------|
| `bins/zen-agent-tui/src/dashboard/session_sidebar.rs` | **Added** — state struct, navigation, render helpers |
| `bins/zen-agent-tui/src/dashboard/mod.rs` | **Modified** — `pub mod session_sidebar;` |
| `bins/zen-agent-tui/src/client.rs` | **Modified** — re-export `list_sessions`, `SessionListItemSnapshot`, `SessionListSnapshot` |
| `bins/zen-agent-tui/tests/chat_session_sidebar_smoke.rs` | **Added** — three unit/smoke tests verbatim from plan |

## Interfaces Delivered

- `SessionSidebarState::new()`
- `SessionSidebarState::apply_items(Vec<SessionListItemSnapshot>)`
- `SessionSidebarState::selected_session_id(&self) -> Option<&str>`
- `SessionSidebarState::move_selection(delta: isize)`
- `SessionSidebarState::request_confirm_switch(session_id: String)`
- `SessionSidebarState::confirming_switch_to(&self) -> Option<&str>`
- `render_session_sidebar_lines(&SessionSidebarState) -> Vec<String>`

Additional helpers from plan implementation (not in test contract but present): `is_visible`, `open`, `close`, `toggle`.

## Self-Review

### Redaction

- All sidebar labels pass through `redact_sidebar_value` → `super::redact_dashboard_metadata`.
- Private parent fn is accessible from child module `session_sidebar`; **no visibility change required**.
- Test asserts `!rendered.contains("api_key")`; sensitive-marker redaction path is wired.

### In-memory projection only

- `SessionSidebarState` holds `Vec<SessionListItemSnapshot>` in memory; no SQLite or local persistence.

### Scope boundaries respected

- Did **not** wire ChatTab keys/intents or Dashboard dispatch (Tasks 4–5).
- Sidebar module is standalone; dashboard `mod.rs` only declares the submodule.

### Client re-export note

Plan specified a single line:

```rust
pub use zen_agent_client::{list_sessions, SessionListItemSnapshot, SessionListSnapshot};
```

Implementation splits across:

```rust
pub use zen_agent_client::session::{ ..., list_sessions, ... };
pub use zen_agent_client::{SessionListItemSnapshot, SessionListSnapshot};
```

Reason: `list_sessions` lives in the `session` submodule; types are also available via existing `snapshots::*` wildcard. Split re-exports compile cleanly and expose the intended public surface on `zen_agent_tui::client`.

### Concerns

None blocking. Minor deviation from plan's single-line client re-export (functionally equivalent).

## Review Fix (Important #1 — redaction assertion)

**Finding:** `sidebar_renders_redacted_recent_sessions_and_selection` asserted `!rendered.contains("api_key")` without injecting any sensitive fixture value, so the assertion was vacuously true.

**Fix:** Injected `title_summary` containing `api_key=sk-test-secret` for `session-1`. Asserts raw secret and `api_key` are absent and rendered output contains `REDACTED` (via `redact_dashboard_metadata`).

**Production code:** No change — redaction path already correct.

### Test rerun

```
cargo test -p zen-agent-tui --test chat_session_sidebar_smoke -- --list
  sidebar_navigation_clamps_to_available_sessions: test
  sidebar_records_pending_switch_confirmation: test
  sidebar_renders_redacted_recent_sessions_and_selection: test
  3 tests, 0 benchmarks

cargo test -p zen-agent-tui --test chat_session_sidebar_smoke -q
  test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

## Next Steps (out of scope)

- Task 4: Wire sidebar open/close and key handling in ChatTab.
- Task 5: Dashboard dispatch to fetch `list_sessions` and call `apply_items`.
