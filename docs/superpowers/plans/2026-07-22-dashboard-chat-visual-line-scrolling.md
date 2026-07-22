# Dashboard Chat Visual-Line Scrolling Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make Dashboard and full-screen Chat scroll by wrapped terminal visual rows so long messages, explicit newlines, and CJK text respond correctly to PageUp, PageDown, Home, and End.

**Architecture:** Add one Unicode-width-aware transcript row projection and an explicit `FollowBottom | Offset(u16)` scroll position in `ui.rs`. Pass terminal geometry through the Dashboard panel render/input boundary so Chat computes its current maximum from live dimensions, while other tabs ignore the context. Reuse the projection in full-screen Chat so both surfaces share row and boundary semantics.

**Tech Stack:** Rust 2024 workspace, Ratatui, Crossterm, `unicode-width`, existing `zen-agent-tui` unit and smoke tests.

## Global Constraints

- Dashboard Chat keeps a twelve-visual-row transcript viewport.
- PageUp and PageDown move ten visual rows.
- Home selects the true top; End restores follow-bottom.
- New content follows only in `FollowBottom`; `Offset(n)` remains anchored while older content is read.
- Width zero normalizes to one; offsets use saturating arithmetic and clamp to the live maximum.
- Preserve transcript persistence, service APIs, ordering, redaction, composer history, and non-Chat behavior.
- Do not add mouse support, new dependencies, or a Dashboard widget-tree rewrite.

---

### Task 1: Shared Visual-Row Projection and Scroll Position

**Files:**
- Modify: `bins/zen-agent-tui/src/ui.rs:35-90, 430-470, 2080-2245`

**Interfaces:**
- Produces: `pub enum TranscriptScrollPosition { FollowBottom, Offset(u16) }`.
- Produces: `pub fn visual_rows(text: &str, width: usize) -> Vec<String>`.
- Preserves: `scroll_transcript_up`, `scroll_transcript_down`, `scroll_transcript_top`, `scroll_transcript_bottom`, and `current_transcript_scroll` as the state mutation/query boundary used by both Chat surfaces.

- [ ] **Step 1: Write failing projection tests in `ui.rs`**

Add tests beside the existing `InteractiveChatState` tests:

```rust
#[test]
fn visual_rows_wrap_ascii_explicit_newlines_and_empty_lines() {
    assert_eq!(
        visual_rows("abcdef\n\nxy", 3),
        vec!["abc", "def", "", "xy"]
    );
    assert!(visual_rows("", 3).is_empty());
}

#[test]
fn visual_rows_use_terminal_width_for_cjk() {
    assert_eq!(visual_rows("甲乙丙", 4), vec!["甲乙", "丙"]);
    assert_eq!(visual_rows("甲", 0), vec!["甲"]);
}
```

- [ ] **Step 2: Run the projection tests and verify RED**

Run:

```powershell
cargo test -p zen-agent-tui visual_rows_ -q
```

Expected: compilation fails because `visual_rows` does not exist.

- [ ] **Step 3: Implement the minimal visual-row projection**

Import `UnicodeWidthChar` alongside `UnicodeWidthStr`, then add:

```rust
pub fn visual_rows(text: &str, width: usize) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let width = width.max(1);
    let mut rows = Vec::new();

    for logical_line in text.split('\n') {
        if logical_line.is_empty() {
            rows.push(String::new());
            continue;
        }

        let mut row = String::new();
        let mut row_width = 0usize;
        for ch in logical_line.chars() {
            let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
            if !row.is_empty() && ch_width > 0 && row_width.saturating_add(ch_width) > width {
                rows.push(std::mem::take(&mut row));
                row_width = 0;
            }
            row.push(ch);
            row_width = row_width.saturating_add(ch_width);
        }
        if !row.is_empty() {
            rows.push(row);
        }
    }

    rows
}
```

- [ ] **Step 4: Run the projection tests and verify GREEN**

Run:

```powershell
cargo test -p zen-agent-tui visual_rows_ -q
```

Expected: 2 tests pass.

- [ ] **Step 5: Write failing semantic scroll-position tests**

Replace direct assertions against `transcript_scroll_override` in the local test module with the desired explicit state and add:

```rust
#[test]
fn transcript_scroll_position_preserves_offset_and_restores_follow_bottom() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    assert_eq!(state.transcript_scroll_position, TranscriptScrollPosition::FollowBottom);

    state.scroll_transcript_up(10, 30);
    assert_eq!(state.transcript_scroll_position, TranscriptScrollPosition::Offset(20));

    state.scroll_transcript_down(10, 30);
    assert_eq!(state.transcript_scroll_position, TranscriptScrollPosition::FollowBottom);
    assert_eq!(state.current_transcript_scroll(30), 30);
}

#[test]
fn transcript_absolute_offset_does_not_move_when_content_grows() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    state.scroll_transcript_top();
    state.scroll_transcript_down(10, 30);
    assert_eq!(state.current_transcript_scroll(30), 10);
    assert_eq!(state.current_transcript_scroll(50), 10);
}
```

- [ ] **Step 6: Run the semantic tests and verify RED**

Run:

```powershell
cargo test -p zen-agent-tui transcript_scroll_position_preserves_offset_and_restores_follow_bottom transcript_absolute_offset_does_not_move_when_content_grows -q
```

Expected: compilation fails because `TranscriptScrollPosition` and `transcript_scroll_position` do not exist.

- [ ] **Step 7: Replace the optional offset with the explicit position**

Add and wire the type as follows:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TranscriptScrollPosition {
    #[default]
    FollowBottom,
    Offset(u16),
}
```

In `InteractiveChatState`, replace:

```rust
pub transcript_scroll_override: Option<u16>,
```

with:

```rust
pub transcript_scroll_position: TranscriptScrollPosition,
```

Initialize it with `TranscriptScrollPosition::FollowBottom`. Implement the existing methods with these bodies:

```rust
pub fn scroll_transcript_up(&mut self, lines: u16, max_scroll: u16) {
    let current = self.current_transcript_scroll(max_scroll);
    self.transcript_scroll_position =
        TranscriptScrollPosition::Offset(current.saturating_sub(lines));
}

pub fn scroll_transcript_down(&mut self, lines: u16, max_scroll: u16) {
    let current = self.current_transcript_scroll(max_scroll);
    let next = current.saturating_add(lines).min(max_scroll);
    self.transcript_scroll_position = if next >= max_scroll {
        TranscriptScrollPosition::FollowBottom
    } else {
        TranscriptScrollPosition::Offset(next)
    };
}

pub fn scroll_transcript_top(&mut self) {
    self.transcript_scroll_position = TranscriptScrollPosition::Offset(0);
}

pub fn scroll_transcript_bottom(&mut self) {
    self.transcript_scroll_position = TranscriptScrollPosition::FollowBottom;
}

pub fn current_transcript_scroll(&self, max_scroll: u16) -> u16 {
    match self.transcript_scroll_position {
        TranscriptScrollPosition::FollowBottom => max_scroll,
        TranscriptScrollPosition::Offset(offset) => offset.min(max_scroll),
    }
}
```

Update existing unit assertions from `None`/`Some(n)` to `FollowBottom`/`Offset(n)` without changing their intended behavior.

- [ ] **Step 8: Run the TUI library tests and verify GREEN**

Run:

```powershell
cargo test -p zen-agent-tui --lib -q
```

Expected: all library tests pass.

- [ ] **Step 9: Commit Task 1**

```powershell
git add bins/zen-agent-tui/src/ui.rs
git commit -m "refactor(tui): model transcript visual scrolling"
```

---

### Task 2: Width-Aware Dashboard Chat Viewport

**Files:**
- Modify: `bins/zen-agent-tui/src/dashboard/mod.rs:100-125, 880-1015, 2230-2280`
- Modify: `bins/zen-agent-tui/src/dashboard/chat_tab.rs:1-20, 285-410, 480-620`
- Modify: `bins/zen-agent-tui/src/dashboard/status_tab.rs`
- Modify: `bins/zen-agent-tui/src/dashboard/tasks_tab.rs`
- Modify: `bins/zen-agent-tui/src/dashboard/channels_tab.rs`
- Modify: `bins/zen-agent-tui/src/dashboard/mcp_tab.rs`
- Modify: `bins/zen-agent-tui/src/dashboard/diagnostics_tab.rs`
- Modify: `bins/zen-agent-tui/src/dashboard/skills_tab.rs`
- Modify: `bins/zen-agent-tui/tests/dashboard_chat_embed_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/dashboard_navigation_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/dashboard_status_tasks_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/permission_e2e_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/chat_skill_smoke.rs`

**Interfaces:**
- Consumes: `ui::visual_rows`, `InteractiveChatState::current_transcript_scroll`, and existing scroll mutation methods.
- Produces: `pub struct DashboardRenderContext { pub width: u16, pub height: u16 }` with `new(width, height)` and `Default` (`120x30`).
- Changes: `DashboardTabPanel::draw_lines(&self, state, context)` and `handle_key(&mut self, key, context)`.
- Produces: `dashboard_chat_transcript_max_scroll(state, width) -> u16`.

- [ ] **Step 1: Write the long-message Dashboard regression test**

In `dashboard_chat_embed_smoke.rs`, add a helper context and this test:

```rust
fn viewport(width: u16, height: u16) -> DashboardRenderContext {
    DashboardRenderContext::new(width, height)
}

#[test]
fn dashboard_chat_scrolls_one_long_wrapped_message_by_visual_rows() {
    let long = (1..=30)
        .map(|index| format!("visual row {index:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut chat = ui::InteractiveChatState::for_session("session-1".to_owned());
    chat.transcript_lines = vec![format!("assistant: {long}")];
    let mut panel = ChatTab::with_state(chat);
    let context = viewport(80, 30);

    let bottom = panel.render_lines_for_test(context).join("\n");
    assert!(bottom.contains("visual row 30"));
    assert!(!bottom.contains("visual row 01"));

    panel.handle_key(key(KeyCode::PageUp, KeyModifiers::NONE), context);
    let previous = panel.render_lines_for_test(context).join("\n");
    assert!(previous.contains("visual row 09"));
    assert!(!previous.contains("visual row 30"));

    panel.handle_key(key(KeyCode::Home, KeyModifiers::NONE), context);
    assert!(panel.render_lines_for_test(context).join("\n").contains("visual row 01"));

    panel.handle_key(key(KeyCode::End, KeyModifiers::NONE), context);
    assert!(panel.render_lines_for_test(context).join("\n").contains("visual row 30"));
}
```

Expose `render_lines_for_test` only under the existing `test-helpers` feature; it must call the same production renderer rather than duplicate viewport logic.

- [ ] **Step 2: Run the regression and verify RED**

Run:

```powershell
cargo test -p zen-agent-tui --features test-helpers --test dashboard_chat_embed_smoke dashboard_chat_scrolls_one_long_wrapped_message_by_visual_rows -q
```

Expected: compilation fails because `DashboardRenderContext`, context-aware `handle_key`, and `render_lines_for_test` do not exist.

- [ ] **Step 3: Add the Dashboard render context and pass it through panel boundaries**

In `dashboard/mod.rs`, add:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DashboardRenderContext {
    pub width: u16,
    pub height: u16,
}

impl DashboardRenderContext {
    pub const fn new(width: u16, height: u16) -> Self {
        Self { width, height }
    }
}

impl Default for DashboardRenderContext {
    fn default() -> Self {
        Self::new(120, 30)
    }
}
```

Change the panel trait to:

```rust
fn draw_lines(&self, state: &DashboardState, context: DashboardRenderContext) -> Vec<String>;
fn handle_key(
    &mut self,
    _key: crossterm::event::KeyEvent,
    _context: DashboardRenderContext,
) -> TabAction {
    TabAction::None
}
```

Update every production and test implementation listed in this task to accept `_context` when unused. Construct `DashboardRenderContext::new(width, height)` in `render_dashboard_with_panels_to_string` and pass it through `draw_active_lines`. Change `handle_dashboard_key` to accept a context and pass it to the active panel.

In the event loop, compute one context before drawing:

```rust
let terminal_size = terminal.size()?;
let render_context = DashboardRenderContext::new(
    terminal_size.width,
    terminal_size.height,
);
```

Use that value for the draw call and the subsequent key dispatch. At test call sites, pass `DashboardRenderContext::default()` unless the test explicitly exercises width.

- [ ] **Step 4: Implement Dashboard visual-row rendering and live maximum calculation**

In `chat_tab.rs`, replace message-count windowing with these helpers:

```rust
fn dashboard_transcript_rows(
    state: &ui::InteractiveChatState,
    width: u16,
) -> Vec<String> {
    let mut text = state
        .transcript_lines
        .iter()
        .map(|line| redact_chat_frame_value(line))
        .collect::<Vec<_>>()
        .join("\n");
    if !state.assistant_stream_text.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str("assistant(stream): ");
        text.push_str(&redact_chat_frame_value(&state.assistant_stream_text));
    }
    ui::visual_rows(&text, width.max(1) as usize)
}

pub fn dashboard_chat_transcript_max_scroll(
    state: &ui::InteractiveChatState,
    width: u16,
) -> u16 {
    dashboard_transcript_rows(state, width)
        .len()
        .saturating_sub(CHAT_TAB_TRANSCRIPT_VISIBLE_LINES)
        .min(u16::MAX as usize) as u16
}

fn transcript_window(
    state: &ui::InteractiveChatState,
    width: u16,
) -> Vec<String> {
    let rows = dashboard_transcript_rows(state, width);
    let max_scroll = rows
        .len()
        .saturating_sub(CHAT_TAB_TRANSCRIPT_VISIBLE_LINES)
        .min(u16::MAX as usize) as u16;
    let start = state.current_transcript_scroll(max_scroll) as usize;
    rows.into_iter()
        .skip(start)
        .take(CHAT_TAB_TRANSCRIPT_VISIBLE_LINES)
        .collect()
}
```

Pass `context.width` to the renderer. Remove the separate `assistant(stream)` line because streaming text is part of the scrollable projection. In `ChatTab::handle_key`, calculate the live maximum with `dashboard_chat_transcript_max_scroll(state, context.width)` before calling `handle_interactive_key_event`.

- [ ] **Step 5: Run the regression and verify GREEN**

Run:

```powershell
cargo test -p zen-agent-tui --features test-helpers --test dashboard_chat_embed_smoke dashboard_chat_scrolls_one_long_wrapped_message_by_visual_rows -q
```

Expected: 1 test passes.

- [ ] **Step 6: Add and run resize and append-stability regressions**

Add tests that set `Offset(5)`, render at widths 80 and 20, and assert both renders succeed with the offset clamped to each live maximum. Add a test that appends rows while at `Offset(0)` and verifies the first rendered row remains unchanged; then switch to `FollowBottom`, append a final row, and verify the new final row is visible.

Run:

```powershell
cargo test -p zen-agent-tui --features test-helpers --test dashboard_chat_embed_smoke -q
```

Expected: all Dashboard Chat embed tests pass.

- [ ] **Step 7: Run all Dashboard and permission smoke tests**

Run:

```powershell
cargo test -p zen-agent-tui --features test-helpers --test dashboard_navigation_smoke --test dashboard_status_tasks_smoke --test dashboard_chat_embed_smoke --test permission_e2e_smoke --test chat_skill_smoke -q
```

Expected: all selected tests pass.

- [ ] **Step 8: Commit Task 2**

```powershell
git add bins/zen-agent-tui/src/dashboard bins/zen-agent-tui/tests/dashboard_chat_embed_smoke.rs bins/zen-agent-tui/tests/dashboard_navigation_smoke.rs bins/zen-agent-tui/tests/dashboard_status_tasks_smoke.rs bins/zen-agent-tui/tests/permission_e2e_smoke.rs bins/zen-agent-tui/tests/chat_skill_smoke.rs
git commit -m "fix(tui): scroll dashboard chat by visual rows"
```

---

### Task 3: Full-Screen Reuse and Final Verification

**Files:**
- Modify: `bins/zen-agent-tui/src/ui.rs:2080-2220`
- Modify: `bins/zen-agent-tui/src/lib.rs:950-1010, 1210-1460`
- Modify: `bins/zen-agent-tui/tests/chat_composer_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Interfaces:**
- Consumes: `ui::visual_rows` and `TranscriptScrollPosition` from Task 1.
- Preserves: `interactive_chat_transcript_max_scroll(state, terminal_size) -> u16` and `handle_interactive_key_event(state, key, max_scroll)` public behavior.

- [ ] **Step 1: Add full-screen CJK/newline maximum-scroll coverage while Task 1 is GREEN**

In the `ui.rs` test module, add:

```rust
#[test]
fn interactive_chat_max_scroll_counts_wrapped_cjk_and_newlines() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    state.transcript_lines = vec![(0..30)
        .map(|index| format!("甲乙-{index:02}"))
        .collect::<Vec<_>>()
        .join("\n")];

    let narrow = interactive_chat_transcript_max_scroll(
        &state,
        ratatui::layout::Size { width: 24, height: 30 },
    );
    let wide = interactive_chat_transcript_max_scroll(
        &state,
        ratatui::layout::Size { width: 100, height: 30 },
    );
    assert!(narrow >= wide);
    assert!(wide > 0);
}
```

- [ ] **Step 2: Run the full-screen test and establish the protected refactor baseline**

Run:

```powershell
cargo test -p zen-agent-tui interactive_chat_max_scroll_counts_wrapped_cjk_and_newlines -q
```

Expected: the test passes. Task 1 already established `visual_rows` with failing tests; this step adds characterization coverage before replacing the older count-only implementation without changing full-screen behavior.

- [ ] **Step 3: Reuse projected rows in full-screen maximum and drawing**

In both `interactive_chat_transcript_max_scroll` and `draw_interactive_chat`, calculate:

```rust
let transcript_text = interactive_chat_transcript_text(state);
let transcript_rows = visual_rows(&transcript_text, viewport_width);
let transcript_line_count = transcript_rows.len();
let transcript_max_scroll = transcript_line_count
    .saturating_sub(viewport_height)
    .min(u16::MAX as usize) as u16;
```

Render `transcript_rows.join("\n")` through the Paragraph so displayed rows and calculated rows are identical. Remove `wrapped_line_count` after all callers use `visual_rows`.

- [ ] **Step 4: Run full-screen, composer, and TUI smoke tests**

Run:

```powershell
cargo test -p zen-agent-tui --lib -q
cargo test -p zen-agent-tui --features test-helpers --test chat_composer_smoke --test tui_smoke -q
```

Expected: all selected tests pass.

- [ ] **Step 5: Run formatting and all-target verification**

Run:

```powershell
cargo fmt --all -- --check
cargo check -p zen-agent-tui --all-targets --features test-helpers
git diff --check
```

Expected: all commands exit zero. If repository-wide formatting reports unrelated pre-existing drift, format only the touched Rust files, rerun focused tests and `git diff --check`, and record the unrelated paths without modifying them.

- [ ] **Step 6: Run the complete TUI test suite**

Run:

```powershell
cargo test -p zen-agent-tui --features test-helpers -q
```

Expected: all `zen-agent-tui` tests pass.

- [ ] **Step 7: Commit Task 3**

```powershell
git add bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/src/lib.rs bins/zen-agent-tui/tests/chat_composer_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test(tui): verify shared visual-row scrolling"
```
