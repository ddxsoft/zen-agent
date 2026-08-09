use super::FocusTarget;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Route {
    #[default]
    Chat,
    WorkView(WorkViewKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkViewKind {
    Status,
    Tasks,
    Skills,
    Mcp,
    Channels,
    Diagnostics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    Command,
    Help,
    Sessions,
    Context,
    Approval,
    Confirmation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overlay {
    pub kind: OverlayKind,
    pub return_focus: FocusTarget,
}

impl Overlay {
    pub const fn new(kind: OverlayKind, return_focus: FocusTarget) -> Self {
        Self { kind, return_focus }
    }
}
