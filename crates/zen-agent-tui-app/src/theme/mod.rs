mod capabilities;
mod palette;

pub use capabilities::{project_color_depth, ColorDepth};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThemeId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThemeRole {
    Background,
    Text,
    Muted,
    User,
    Assistant,
    Reasoning,
    Tool,
    ToolResult,
    DiffAdded,
    DiffDeleted,
    Success,
    Warning,
    Error,
    Approval,
    Selection,
    Border,
    Task,
    Status,
    Diagnostics,
    Notice,
    Unknown,
}

impl ThemeRole {
    pub const ALL: [Self; 21] = [
        Self::Background,
        Self::Text,
        Self::Muted,
        Self::User,
        Self::Assistant,
        Self::Reasoning,
        Self::Tool,
        Self::ToolResult,
        Self::DiffAdded,
        Self::DiffDeleted,
        Self::Success,
        Self::Warning,
        Self::Error,
        Self::Approval,
        Self::Selection,
        Self::Border,
        Self::Task,
        Self::Status,
        Self::Diagnostics,
        Self::Notice,
        Self::Unknown,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    id: ThemeId,
}

impl Theme {
    pub const fn default_dark() -> Self {
        Self { id: ThemeId(1) }
    }

    pub const fn id(self) -> ThemeId {
        self.id
    }

    pub fn style(self, role: ThemeRole, depth: ColorDepth) -> ratatui::style::Style {
        palette::style(role, depth)
    }
}
