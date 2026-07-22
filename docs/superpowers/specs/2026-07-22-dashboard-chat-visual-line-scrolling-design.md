# Dashboard Chat Visual-Line Scrolling Design

## Problem

Dashboard Chat currently treats each transcript message as one scrollable line. It displays up to twelve message entries and calculates its maximum scroll offset from `transcript_lines.len()`. A long message may occupy many terminal rows after explicit newlines and wrapping while still contributing only one entry. With twelve or fewer messages, the computed offset is zero, so PageUp, PageDown, Home, and End have no visible effect even when the transcript spans multiple screens.

The legacy full-screen Chat surface already counts wrapped rows, but its calculation and Dashboard Chat's message-window calculation are separate. The fix must remove that semantic split rather than add another Dashboard-only maximum-scroll cache.

## Goals

- Scroll both Chat surfaces by terminal visual rows, including explicit newlines and automatic wrapping.
- Keep Dashboard Chat's transcript viewport at twelve visual rows.
- Make PageUp and PageDown move ten visual rows.
- Make Home select the true transcript top.
- Make End restore follow-bottom behavior.
- Follow new messages only while at the bottom; keep an older absolute viewport stable while the user reads it.
- Recompute and clamp safely after terminal-width changes.
- Handle Unicode display width, including double-width CJK characters.

## Non-Goals

- Redesigning the overall Dashboard layout or replacing it with a new Ratatui widget tree.
- Adding mouse-wheel support.
- Changing transcript persistence, service APIs, message ordering, or redaction rules.
- Changing composer history navigation.

## Considered Approaches

### 1. Shared visual-row projection and semantic scroll position

Project transcript text into terminal-width-aware visual rows and represent position as follow-bottom or an absolute visual-row offset from the top. Both Dashboard and full-screen Chat use this projection and position model.

This is the selected approach. It keeps resize behavior deterministic, avoids stale cached maxima, preserves an older viewport when content is appended, and gives both Chat surfaces one scrolling contract.

### 2. Cache Dashboard's last rendered maximum offset

Dashboard could calculate a maximum during rendering and retain it for the next key event. This is smaller, but the cached value becomes stale when the terminal resizes or transcript content changes between rendering and input. It also leaves the two Chat surfaces with different row semantics.

### 3. Replace Dashboard Chat with a dedicated stateful Ratatui widget

A dedicated widget could own layout, wrapping, and scrollbar state. This would provide the cleanest long-term rendering structure, but it expands the change into a Dashboard-wide rendering refactor and is unnecessary for the scrolling defect.

## Design

### Visual-row projection

Introduce a reusable transcript projection helper in the TUI UI layer. Given transcript text and an available display width, it produces visual rows using `unicode-width`. The projection must:

- split explicit newline boundaries;
- retain an empty visual row for an empty logical line;
- wrap content without splitting a terminal cell;
- account for double-width Unicode characters;
- return rows whose display width does not exceed the supplied width;
- use a minimum width of one to avoid division or progress errors;
- emit a character wider than the configured width as one row so projection always makes progress.

Dashboard Chat will redact transcript text before projection so measurement matches rendered text. Its projected rows are already bounded to terminal width, preventing the outer Dashboard paragraph from changing their row count.

Full-screen Chat will use the same projection for row counting and viewport selection. It may continue rendering through a Ratatui `Paragraph`, but its scroll offset must be resolved from the shared projection.

### Scroll-position model

Replace the current optional offset with an explicit position:

- `FollowBottom`: display the newest viewport and follow appended content.
- `Offset(n)`: display the viewport beginning at visual row `n` from the top.

The key handler receives the same current render context used by drawing and calculates the real visual-row maximum directly from transcript content and terminal dimensions. It never relies on a previously cached maximum:

- PageUp resolves `FollowBottom` to the current maximum, then subtracts ten with saturation.
- PageDown adds ten to `Offset`; reaching the current maximum restores `FollowBottom`.
- Home selects `Offset(0)`.
- End selects `FollowBottom`.

Rendering clamps `Offset(n)` to the current maximum. This makes terminal resizing and transcript replacement safe while keeping an older absolute viewport stable when new content is appended.

### Dashboard render and input context

Dashboard Chat continues to reserve twelve rows for transcript content. Rendering will:

1. Build redacted transcript display text.
2. Project it into visual rows using the current Dashboard width.
3. Resolve the position against the projected row count and twelve-row viewport.
4. Emit exactly the selected visual-row window into the Chat panel.

The Dashboard render and event paths already have access to terminal dimensions. The active panel render and key contracts will receive a small render context containing width and height. Non-Chat panels ignore it. This avoids durable geometry state and stale render caches and makes tests deterministic.

### Full-screen viewport

Full-screen Chat will calculate its transcript area as it does today, project transcript text at that area's inner width, and resolve the same position against the area's inner height. Its scrollbar position will use the resolved top-row offset.

### Streaming and transcript updates

Transcript and streaming updates do not mutate the position:

- `FollowBottom` naturally continues to show the newest visual rows.
- `Offset(n)` remains at the same visual-row offset, so appended content does not move a reader toward the newest content.

Submitting a new prompt retains existing behavior and explicitly restores `FollowBottom`.

## Error and Boundary Handling

- Width zero is normalized to one.
- Viewport height zero yields no transcript rows.
- Empty transcript content yields an empty Dashboard window and zero full-screen scroll range.
- Oversized offsets use saturating arithmetic and are clamped during rendering and input handling.
- Redaction continues before Dashboard display; no unredacted intermediate is returned in rendered output.

## Testing

Tests will follow red-green-refactor order.

1. Add a failing Dashboard regression test with one long transcript message that wraps beyond twelve rows. Verify PageUp changes the rendered window, Home shows the first visual row, and End restores the bottom window.
2. Add projection unit coverage for explicit newlines, empty logical lines, ASCII wrapping, and CJK double-width wrapping.
3. Add position tests for repeated PageUp, PageDown returning to follow-bottom, Home, End, offset clamping, and transcript growth without reader-position drift.
4. Add a resize regression proving an offset remains valid and is clamped when projection width changes.
5. Preserve existing Dashboard Chat, composer, legacy full-screen Chat, navigation, and streaming tests.

Focused verification will run TUI unit tests and Chat-focused integration tests with `test-helpers`. Final verification will include `cargo check -p zen-agent-tui --all-targets --features test-helpers` and `git diff --check`.

## Success Criteria

- A transcript with fewer than twelve messages but more than twelve rendered rows visibly scrolls in Dashboard Chat.
- PageUp and PageDown move ten visual rows in both Chat surfaces.
- Home and End reach the actual boundaries.
- Follow-bottom, appended content, and terminal resizing behave deterministically.
- Existing Chat interactions and non-Chat Dashboard panels do not regress.
