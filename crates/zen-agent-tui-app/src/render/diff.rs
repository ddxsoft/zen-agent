use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::scrollback::SegmentLayout;
use crate::theme::ThemeRole;

use super::markdown::{rich_segment_source, RichSegment};
use super::{BlockLayout, BlockRenderContext, RenderedRow, RenderedSpan};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Header,
    Hunk,
    Added,
    Deleted,
    Context,
}

pub fn classify_diff_line(line: &str) -> DiffLineKind {
    match line {
        value if value.starts_with("diff ") || value.starts_with("index ") => DiffLineKind::Header,
        value if value.starts_with("@@") => DiffLineKind::Hunk,
        value if value.starts_with("+++") || value.starts_with("---") => DiffLineKind::Header,
        value if value.starts_with('+') => DiffLineKind::Added,
        value if value.starts_with('-') => DiffLineKind::Deleted,
        _ => DiffLineKind::Context,
    }
}

pub fn layout_diff_fence_segment(segment: &RichSegment, ctx: &BlockRenderContext) -> BlockLayout {
    if ctx.width == 0 {
        return BlockLayout {
            metrics: SegmentLayout::new(Vec::new()),
            rows: Vec::new(),
        };
    }
    let source = rich_segment_source(segment);
    let lines = source.split('\n').collect::<Vec<_>>();
    let opening = lines.iter().position(|line| is_diff_fence(line));
    let mut closed = false;
    let mut rows = Vec::new();
    let mut source_offset = segment.source_range.start;
    for (index, line) in lines.iter().enumerate() {
        let is_opening = opening == Some(index);
        let is_closing =
            opening.is_some_and(|open| index > open) && line.trim_start().starts_with("```");
        let kind = if is_opening || is_closing || opening.is_some_and(|open| index < open) || closed
        {
            DiffLineKind::Header
        } else {
            classify_diff_line(line)
        };
        let role = role_for_kind(kind);
        let prefix = if index == 0 && segment.source_range.start == 0 {
            "assistant"
        } else {
            ""
        };
        rows.extend(wrap_diff_line(line, ctx.width, prefix, role, source_offset));
        closed |= is_closing;
        if index + 1 < lines.len() {
            source_offset = source_offset
                .saturating_add(line.len() + 1)
                .min(segment.source_range.end);
        }
    }
    let offsets = rows.iter().map(|row| row.source_byte_offset).collect();
    BlockLayout {
        metrics: SegmentLayout::new(offsets),
        rows,
    }
}

fn is_diff_fence(line: &str) -> bool {
    line.trim_start()
        .strip_prefix("```")
        .is_some_and(|language| matches!(language.trim(), "diff" | "patch"))
}

fn role_for_kind(kind: DiffLineKind) -> ThemeRole {
    match kind {
        DiffLineKind::Added => ThemeRole::DiffAdded,
        DiffLineKind::Deleted => ThemeRole::DiffDeleted,
        DiffLineKind::Header | DiffLineKind::Hunk => ThemeRole::Muted,
        DiffLineKind::Context => ThemeRole::Text,
    }
}

fn wrap_diff_line(
    line: &str,
    width: u16,
    first_prefix: &str,
    role: ThemeRole,
    source_offset: usize,
) -> Vec<RenderedRow> {
    let width = usize::from(width);
    let initial_prefix =
        if !first_prefix.is_empty() && first_prefix.width().saturating_add(1) < width {
            format!("{first_prefix} ")
        } else {
            String::new()
        };
    let continuation = if width >= 3 { "  " } else { "" };
    let mut rows = Vec::new();
    let mut row = initial_prefix;
    let mut columns = row.width();
    for character in line.chars() {
        let rendered = if character.is_control() {
            '\u{fffd}'
        } else {
            character
        };
        let original_width = rendered.width().unwrap_or(1);
        let rendered = if original_width > width {
            '\u{fffd}'
        } else {
            rendered
        };
        let character_width = rendered.width().unwrap_or(1);
        if columns > 0 && columns.saturating_add(character_width) > width {
            push_row(&mut rows, &mut row, role, source_offset);
            row.push_str(continuation);
            columns = continuation.width();
        }
        if columns.saturating_add(character_width) <= width {
            row.push(rendered);
            columns = columns.saturating_add(character_width);
        }
    }
    if !row.is_empty() || rows.is_empty() {
        push_row(&mut rows, &mut row, role, source_offset);
    }
    rows
}

fn push_row(rows: &mut Vec<RenderedRow>, row: &mut String, role: ThemeRole, source_offset: usize) {
    let text = std::mem::take(row);
    rows.push(RenderedRow {
        spans: vec![RenderedSpan {
            text: text.clone(),
            role,
        }],
        text,
        role,
        source_byte_offset: source_offset,
    });
}
