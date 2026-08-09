#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ColorDepth {
    NoColor = 0,
    Ansi16 = 1,
    Ansi256 = 2,
    TrueColor = 3,
}

impl ColorDepth {
    pub const fn cache_code(self) -> u8 {
        self as u8
    }

    pub const fn from_cache_code(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::NoColor),
            1 => Some(Self::Ansi16),
            2 => Some(Self::Ansi256),
            3 => Some(Self::TrueColor),
            _ => None,
        }
    }
}

pub fn project_color_depth(
    stdout_is_terminal: bool,
    term: Option<&str>,
    colorterm: Option<&str>,
    no_color: bool,
) -> ColorDepth {
    if no_color
        || !stdout_is_terminal
        || term.is_some_and(|value| value.eq_ignore_ascii_case("dumb"))
    {
        ColorDepth::NoColor
    } else if colorterm.is_some_and(|value| {
        value.eq_ignore_ascii_case("truecolor") || value.eq_ignore_ascii_case("24bit")
    }) {
        ColorDepth::TrueColor
    } else if term.is_some_and(|value| value.to_ascii_lowercase().contains("256color")) {
        ColorDepth::Ansi256
    } else {
        ColorDepth::Ansi16
    }
}
