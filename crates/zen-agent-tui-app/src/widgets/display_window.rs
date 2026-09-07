use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DisplayWindow {
    pub text: String,
    pub cursor_column: u16,
    pub start_column: usize,
}

pub fn display_window(line: &str, requested_cursor_byte: usize, width: usize) -> DisplayWindow {
    if width == 0 {
        return DisplayWindow {
            text: String::new(),
            cursor_column: 0,
            start_column: 0,
        };
    }

    let cursor_byte = preceding_grapheme_boundary(line, requested_cursor_byte);
    let cursor_columns = UnicodeWidthStr::width(&line[..cursor_byte]);
    let desired_start = cursor_columns.saturating_add(1).saturating_sub(width);
    let (start_byte, start_column) = aligned_start(line, desired_start);
    let capacity = width.saturating_sub(1);
    let mut text = String::new();
    let mut displayed_width = 0usize;

    for grapheme in line[start_byte..].graphemes(true) {
        let grapheme_width = UnicodeWidthStr::width(grapheme);
        if displayed_width.saturating_add(grapheme_width) > capacity {
            break;
        }
        text.push_str(grapheme);
        displayed_width = displayed_width.saturating_add(grapheme_width);
    }

    DisplayWindow {
        text,
        cursor_column: u16::try_from(
            cursor_columns
                .saturating_sub(start_column)
                .min(width.saturating_sub(1)),
        )
        .unwrap_or(u16::MAX),
        start_column,
    }
}

fn preceding_grapheme_boundary(line: &str, requested: usize) -> usize {
    let requested = requested.min(line.len());
    if requested == line.len() {
        return requested;
    }

    line.grapheme_indices(true)
        .map(|(index, _)| index)
        .take_while(|index| *index <= requested)
        .last()
        .unwrap_or(0)
}

fn aligned_start(line: &str, desired_column: usize) -> (usize, usize) {
    let mut column = 0usize;
    for (byte, grapheme) in line.grapheme_indices(true) {
        if column >= desired_column {
            return (byte, column);
        }
        let next_column = column.saturating_add(UnicodeWidthStr::width(grapheme));
        if next_column > desired_column {
            return (byte.saturating_add(grapheme.len()), next_column);
        }
        column = next_column;
    }
    (line.len(), column)
}
