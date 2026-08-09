use std::collections::VecDeque;
use std::ops::Range;

use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::{AppState, ConversationBlock};
use crate::terminal::TerminalCapabilities;

use super::panel;

const OMITTED_BLOCKS_NOTICE_CODE: &str = "older_preview_blocks_omitted";

pub(crate) fn visible_block_range(
    block_count: usize,
    viewport_rows: usize,
    scroll_offset: usize,
) -> Range<usize> {
    let window = block_count.min(viewport_rows);
    let offset = scroll_offset.min(block_count.saturating_sub(window));
    let end = block_count.saturating_sub(offset);
    end.saturating_sub(window)..end
}

pub(crate) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    capabilities: TerminalCapabilities,
) {
    let block = panel("Conversation", capabilities);
    let inner = block.inner(area);
    let viewport_rows = usize::from(inner.height);
    let width = usize::from(inner.width);
    let blocks = state.conversation.scrollback.store.blocks();
    let range = visible_block_range(
        blocks.len(),
        viewport_rows,
        state.conversation.scrollback.viewport.top_row() as usize,
    );
    let mut lines = VecDeque::with_capacity(viewport_rows);

    for conversation_block in &blocks[range] {
        match conversation_block {
            ConversationBlock::User(message) => {
                push_text(&mut lines, "you", &message.text, width, viewport_rows);
            }
            ConversationBlock::Assistant(message) => {
                push_text(&mut lines, "assistant", &message.text, width, viewport_rows);
            }
            ConversationBlock::Reasoning(reasoning) => {
                push_text(&mut lines, "reason", &reasoning.text, width, viewport_rows);
            }
            ConversationBlock::Notice(notice) => {
                let label = if notice.code == OMITTED_BLOCKS_NOTICE_CODE {
                    "older preview blocks omitted"
                } else {
                    notice.code.as_str()
                };
                push_line(
                    &mut lines,
                    bounded_code("notice", label, width),
                    viewport_rows,
                );
            }
            ConversationBlock::Error(error) => push_line(
                &mut lines,
                bounded_code("error", &error.code, width),
                viewport_rows,
            ),
            ConversationBlock::Unknown(unknown) => push_line(
                &mut lines,
                bounded_prefixed("omitted", &unknown.omission_marker, width),
                viewport_rows,
            ),
        }
    }

    if state.conversation.scrollback.viewport.follow() {
        if let Some(pending) = &state.conversation.pending_user {
            push_text(&mut lines, "pending", &pending.text, width, viewport_rows);
        }
    }
    if lines.is_empty() && viewport_rows > 0 {
        lines.push_back("No conversation yet".to_owned());
    }

    frame.render_widget(
        Paragraph::new(lines.into_iter().map(Line::from).collect::<Vec<_>>()).block(block),
        area,
    );
}

fn push_text(
    lines: &mut VecDeque<String>,
    prefix: &str,
    text: &str,
    width: usize,
    capacity: usize,
) {
    for logical_line in text.split('\n') {
        push_line(
            lines,
            bounded_prefixed(prefix, logical_line, width),
            capacity,
        );
    }
}

fn push_line(lines: &mut VecDeque<String>, line: String, capacity: usize) {
    if capacity == 0 {
        return;
    }
    if lines.len() == capacity {
        lines.pop_front();
    }
    lines.push_back(line);
}

fn bounded_prefixed(prefix: &str, value: &str, width: usize) -> String {
    bounded_chars(prefix, value.chars().map(safe_character), width)
}

fn bounded_code(prefix: &str, code: &str, width: usize) -> String {
    bounded_chars(
        prefix,
        std::iter::once('[')
            .chain(code.chars().map(safe_character))
            .chain(std::iter::once(']')),
        width,
    )
}

fn safe_character(character: char) -> char {
    if character.is_control() && character != '\t' {
        '�'
    } else {
        character
    }
}

fn bounded_chars(prefix: &str, value: impl Iterator<Item = char>, width: usize) -> String {
    let mut line = String::with_capacity(width);
    for (character_count, character) in prefix
        .chars()
        .chain(std::iter::once(' '))
        .chain(value)
        .enumerate()
    {
        if character_count == width {
            break;
        }
        line.push(character);
    }
    line
}
