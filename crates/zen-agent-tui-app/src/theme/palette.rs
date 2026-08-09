use ratatui::style::{Color, Style};

use super::{ColorDepth, ThemeRole};

pub(super) fn style(role: ThemeRole, depth: ColorDepth) -> Style {
    if depth == ColorDepth::NoColor {
        return Style::default();
    }

    let color = projected_color(role, depth);
    match role {
        ThemeRole::Background => Style::default().bg(color),
        ThemeRole::Selection => Style::default()
            .fg(projected_color(ThemeRole::Text, depth))
            .bg(color),
        _ => Style::default().fg(color),
    }
}

fn projected_color(role: ThemeRole, depth: ColorDepth) -> Color {
    match depth {
        ColorDepth::NoColor => unreachable!("no-color is handled before palette projection"),
        ColorDepth::Ansi16 => ansi16(role),
        ColorDepth::Ansi256 => Color::Indexed(ansi256(role)),
        ColorDepth::TrueColor => {
            let (red, green, blue) = true_color(role);
            Color::Rgb(red, green, blue)
        }
    }
}

fn true_color(role: ThemeRole) -> (u8, u8, u8) {
    match role {
        ThemeRole::Background => (0x0d, 0x11, 0x17),
        ThemeRole::Text => (0xc9, 0xd1, 0xd9),
        ThemeRole::Muted | ThemeRole::Notice => (0x8b, 0x94, 0x9e),
        ThemeRole::User => (0x58, 0xa6, 0xff),
        ThemeRole::Assistant => (0x7e, 0xe7, 0x87),
        ThemeRole::Reasoning => (0xa5, 0xd6, 0xff),
        ThemeRole::Tool | ThemeRole::Diagnostics => (0xd2, 0xa8, 0xff),
        ThemeRole::ToolResult => (0x79, 0xc0, 0xff),
        ThemeRole::DiffAdded | ThemeRole::Success => (0x3f, 0xb9, 0x50),
        ThemeRole::DiffDeleted | ThemeRole::Error => (0xf8, 0x51, 0x49),
        ThemeRole::Warning => (0xd2, 0x99, 0x22),
        ThemeRole::Approval => (0xe3, 0xb3, 0x41),
        ThemeRole::Selection => (0x1f, 0x6f, 0xeb),
        ThemeRole::Border => (0x30, 0x36, 0x3d),
        ThemeRole::Task => (0xff, 0xa6, 0x57),
        ThemeRole::Status => (0x56, 0xd3, 0x64),
        ThemeRole::Unknown => (0x6e, 0x76, 0x81),
        ThemeRole::Code => (0xc9, 0xd1, 0xd9),
        ThemeRole::CodeKeyword => (0xff, 0x7b, 0x72),
        ThemeRole::CodeString => (0xa5, 0xd6, 0xff),
        ThemeRole::CodeComment => (0x8b, 0x94, 0x9e),
    }
}

fn ansi256(role: ThemeRole) -> u8 {
    match role {
        ThemeRole::Background => 233,
        ThemeRole::Text => 252,
        ThemeRole::Muted | ThemeRole::Notice => 245,
        ThemeRole::User => 75,
        ThemeRole::Assistant => 114,
        ThemeRole::Reasoning => 153,
        ThemeRole::Tool | ThemeRole::Diagnostics => 141,
        ThemeRole::ToolResult => 111,
        ThemeRole::DiffAdded | ThemeRole::Success => 71,
        ThemeRole::DiffDeleted | ThemeRole::Error => 203,
        ThemeRole::Warning => 178,
        ThemeRole::Approval => 179,
        ThemeRole::Selection => 25,
        ThemeRole::Border => 238,
        ThemeRole::Task => 215,
        ThemeRole::Status => 77,
        ThemeRole::Unknown => 243,
        ThemeRole::Code => 252,
        ThemeRole::CodeKeyword => 210,
        ThemeRole::CodeString => 153,
        ThemeRole::CodeComment => 245,
    }
}

fn ansi16(role: ThemeRole) -> Color {
    match role {
        ThemeRole::Background => Color::Black,
        ThemeRole::Text => Color::Gray,
        ThemeRole::Muted | ThemeRole::Border | ThemeRole::Notice | ThemeRole::Unknown => {
            Color::DarkGray
        }
        ThemeRole::User | ThemeRole::Selection => Color::Blue,
        ThemeRole::Assistant | ThemeRole::DiffAdded | ThemeRole::Success | ThemeRole::Status => {
            Color::Green
        }
        ThemeRole::Reasoning | ThemeRole::ToolResult => Color::Cyan,
        ThemeRole::Tool | ThemeRole::Diagnostics => Color::Magenta,
        ThemeRole::DiffDeleted | ThemeRole::Error => Color::Red,
        ThemeRole::Warning | ThemeRole::Approval | ThemeRole::Task => Color::Yellow,
        ThemeRole::Code => Color::Gray,
        ThemeRole::CodeKeyword => Color::Red,
        ThemeRole::CodeString => Color::Cyan,
        ThemeRole::CodeComment => Color::DarkGray,
    }
}
