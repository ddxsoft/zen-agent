use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::ConversationBlock;

use super::SegmentLayout;

pub(crate) fn basic_label(block: &ConversationBlock) -> &'static str {
    match block {
        ConversationBlock::User(_) => "you",
        ConversationBlock::Assistant(_) => "assistant",
        ConversationBlock::Reasoning(_) => "reason",
        ConversationBlock::Notice(_) => "notice",
        ConversationBlock::Error(_) => "error",
        ConversationBlock::Unknown(_) => "omitted",
    }
}

pub(crate) fn label_for_width(block: &ConversationBlock, width: u16) -> &'static str {
    let label = basic_label(block);
    let prefix_width = label.width() + 1;
    if prefix_width < usize::from(width) {
        label
    } else {
        ""
    }
}

pub fn layout_basic_text(
    text: &str,
    source_start: usize,
    width: u16,
    first_row_label: &str,
) -> SegmentLayout {
    if width == 0 {
        return SegmentLayout::new(Vec::new());
    }
    let width = usize::from(width);
    let mut offsets = vec![source_start];
    let mut columns = 0_usize;
    let mut row_width = width
        .saturating_sub(first_row_label.width() + usize::from(!first_row_label.is_empty()))
        .max(1);
    for (relative, character) in text.char_indices() {
        if character == '\n' {
            let next = source_start + relative + character.len_utf8();
            if next < source_start + text.len() {
                offsets.push(next);
            }
            columns = 0;
            row_width = width;
            continue;
        }
        let character_width = if character.is_control() {
            1
        } else {
            character.width().unwrap_or(1)
        };
        if columns > 0 && columns.saturating_add(character_width) > row_width {
            offsets.push(source_start + relative);
            columns = 0;
            row_width = width;
        }
        columns = columns.saturating_add(character_width.min(row_width));
    }
    offsets.dedup();
    SegmentLayout::new(offsets)
}

#[cfg(test)]
mod tests {
    use super::layout_basic_text;

    #[test]
    fn wide_and_combining_characters_keep_utf8_safe_row_offsets() {
        let wide = layout_basic_text("你a", 0, 2, "");
        assert_eq!(wide.row_source_offsets, vec![0, "你".len()]);

        let combining = "e\u{301}x";
        let combined = layout_basic_text(combining, 0, 2, "");
        assert_eq!(combined.row_source_offsets, vec![0]);
        assert!(combined
            .row_source_offsets
            .iter()
            .all(|offset| combining.is_char_boundary(*offset)));
    }

    #[test]
    fn widths_zero_through_three_hundred_never_create_invalid_offsets() {
        let text = "你e\u{301}\ncontrol\u{7}tail";
        for width in 0..=300 {
            let layout = layout_basic_text(text, 0, width, "");
            assert!(layout.height < 32_768);
            assert!(layout
                .row_source_offsets
                .iter()
                .all(|offset| text.is_char_boundary(*offset)));
        }
    }
}
