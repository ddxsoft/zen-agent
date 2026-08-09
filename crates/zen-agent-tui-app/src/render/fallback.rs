use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::scrollback::SegmentLayout;
use crate::theme::ThemeRole;

use super::{BlockLayout, RenderedRow};

pub(crate) fn layout_pending_text(text: &str, width: u16) -> BlockLayout {
    layout_plain_text(text, 0, width, "pending", ThemeRole::User)
}

pub(crate) fn layout_plain_text(
    text: &str,
    source_start: usize,
    width: u16,
    first_prefix: &str,
    role: ThemeRole,
) -> BlockLayout {
    if width == 0 {
        return BlockLayout {
            metrics: SegmentLayout::new(Vec::new()),
            rows: Vec::new(),
        };
    }

    let width = usize::from(width);
    let prefix = if !first_prefix.is_empty() && first_prefix.width().saturating_add(1) < width {
        format!("{first_prefix} ")
    } else {
        String::new()
    };
    let mut rows = Vec::new();
    let mut row = prefix;
    let mut columns = row.width();
    let mut row_source_offset = source_start;

    for (relative, character) in text.char_indices() {
        let absolute = source_start + relative;
        if character == '\n' {
            push_row(&mut rows, &mut row, role, row_source_offset);
            if relative + character.len_utf8() < text.len() {
                row_source_offset = absolute + character.len_utf8();
            }
            columns = 0;
            continue;
        }

        let rendered = if character.is_control() {
            '\u{fffd}'
        } else {
            character
        };
        let mut character_width = rendered.width().unwrap_or(1);
        if character_width > width {
            character_width = 1;
        }
        if columns > 0 && columns.saturating_add(character_width) > width {
            push_row(&mut rows, &mut row, role, row_source_offset);
            row_source_offset = absolute;
            columns = 0;
        }
        if character_width <= width.saturating_sub(columns) {
            if rendered.width().unwrap_or(1) > width {
                row.push('\u{fffd}');
            } else {
                row.push(rendered);
            }
            columns = columns.saturating_add(character_width);
        }
    }

    if !row.is_empty() || rows.is_empty() {
        push_row(&mut rows, &mut row, role, row_source_offset);
    }
    let offsets = rows
        .iter()
        .map(|rendered| rendered.source_byte_offset)
        .collect();
    BlockLayout {
        metrics: SegmentLayout::new(offsets),
        rows,
    }
}

fn push_row(
    rows: &mut Vec<RenderedRow>,
    row: &mut String,
    role: ThemeRole,
    source_byte_offset: usize,
) {
    rows.push(RenderedRow {
        text: std::mem::take(row),
        role,
        source_byte_offset,
        spans: Vec::new(),
    });
}
