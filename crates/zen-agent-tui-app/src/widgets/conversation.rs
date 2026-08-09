use std::collections::VecDeque;

use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use unicode_width::UnicodeWidthChar;

use crate::app::{AppState, ConversationBlock};
use crate::scrollback::{label_for_width, HeightCacheKey, RenderSegment, SegmentLayout};
use crate::terminal::TerminalCapabilities;

use super::panel;

pub(crate) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    capabilities: TerminalCapabilities,
) {
    let block = panel("Conversation", capabilities);
    let inner = block.inner(area);
    let capacity = usize::from(inner.height);
    let width = usize::from(inner.width);
    let mut lines = VecDeque::with_capacity(capacity);
    let scrollback = &state.conversation.scrollback;
    let visible = scrollback.viewport.visible_range(&scrollback.index);
    let segments = &scrollback.store.segments()[visible.paint_segments.clone()];

    'segments: for (visible_segment_index, segment) in segments.iter().enumerate() {
        let conversation_block = scrollback
            .store
            .block(segment.block_index)
            .expect("segment block index is validated");
        let key = HeightCacheKey {
            segment_id: segment.id.clone(),
            revision: segment.revision,
            layout: scrollback.layout,
        };
        let metrics = scrollback
            .heights
            .get(&key)
            .expect("visible layout is prepared");
        for (row_index, row) in segment_rows(conversation_block, segment, metrics).enumerate() {
            if visible_segment_index == 0 && row_index < visible.first_row_offset as usize {
                continue;
            }
            if lines.len() == capacity {
                break 'segments;
            }
            let prefix = if row_index == 0 && segment.source_range.start == 0 {
                label_for_width(conversation_block, inner.width)
            } else {
                ""
            };
            push_line(&mut lines, bounded_prefixed(prefix, row, width), capacity);
        }
    }

    if scrollback.viewport.follow() {
        if let Some(pending) = &state.conversation.pending_user {
            for logical_line in pending.text.split('\n') {
                push_line(
                    &mut lines,
                    bounded_prefixed("pending", logical_line, width),
                    capacity,
                );
            }
        }
    }
    if lines.is_empty() && capacity > 0 {
        lines.push_back("No conversation yet".to_owned());
    }

    frame.render_widget(
        Paragraph::new(lines.into_iter().map(Line::from).collect::<Vec<_>>()).block(block),
        area,
    );
}

fn segment_rows<'a>(
    block: &'a ConversationBlock,
    segment: &'a RenderSegment,
    layout: &'a SegmentLayout,
) -> impl Iterator<Item = &'a str> + 'a {
    let text = block.safe_text();
    layout
        .row_source_offsets
        .iter()
        .copied()
        .enumerate()
        .map(move |(row, start)| {
            let end = layout
                .row_source_offsets
                .get(row + 1)
                .copied()
                .unwrap_or(segment.source_range.end);
            let row = &text[start.min(text.len())..end.min(text.len())];
            row.strip_suffix('\n').unwrap_or(row)
        })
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
    let separator = (!prefix.is_empty()).then_some(' ');
    let mut line = String::with_capacity(width);
    let mut columns = 0_usize;
    for character in prefix
        .chars()
        .chain(separator)
        .chain(value.chars().map(safe_character))
    {
        let character_width = character.width().unwrap_or(1);
        if character_width > width.saturating_sub(columns) {
            if columns < width {
                line.push('�');
                columns += 1;
            }
            continue;
        }
        line.push(character);
        columns += character_width;
    }
    line
}

fn safe_character(character: char) -> char {
    if character.is_control() {
        '�'
    } else {
        character
    }
}
