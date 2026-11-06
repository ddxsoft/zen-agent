use ratatui::layout::{Constraint, Flex, Layout, Rect};

use crate::app::OverlayKind;

const WIDE_MIN_WIDTH: u16 = 120;
const MEDIUM_MIN_WIDTH: u16 = 80;
const DETAIL_MIN_HEIGHT: u16 = 20;
const SAFE_COMPACT_MIN_HEIGHT: u16 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatLayoutMode {
    Wide,
    Medium,
    Compact,
    Short,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LayoutContext {
    pub overlay: Option<OverlayKind>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatLayout {
    pub mode: ChatLayoutMode,
    pub header: Option<Rect>,
    pub sessions: Option<Rect>,
    pub conversation: Option<Rect>,
    pub context: Option<Rect>,
    pub composer: Option<Rect>,
    pub status_bar: Option<Rect>,
    pub overlay: Option<Rect>,
}

impl ChatLayout {
    pub fn compute(area: Rect, context: &LayoutContext) -> Self {
        let mode = mode_for(area);
        let mut layout = Self::empty(mode);
        if area.width == 0 || area.height == 0 {
            return layout;
        }

        let center = match mode {
            ChatLayoutMode::Wide | ChatLayoutMode::Medium | ChatLayoutMode::Compact
                if area.height >= DETAIL_MIN_HEIGHT =>
            {
                let [header, center, composer, status_bar] = Layout::vertical([
                    Constraint::Length(3),
                    Constraint::Min(0),
                    Constraint::Length(5),
                    Constraint::Length(1),
                ])
                .areas(area);
                layout.header = non_empty(header);
                layout.composer = non_empty(composer);
                layout.status_bar = non_empty(status_bar);
                center
            }
            ChatLayoutMode::Wide | ChatLayoutMode::Medium | ChatLayoutMode::Compact => {
                let [center, composer, status_bar] = Layout::vertical([
                    Constraint::Min(0),
                    Constraint::Length(3),
                    Constraint::Length(1),
                ])
                .areas(area);
                layout.composer = non_empty(composer);
                layout.status_bar = non_empty(status_bar);
                center
            }
            ChatLayoutMode::Short => {
                let status_height = area.height.min(1);
                let composer_height = area.height.saturating_sub(status_height).min(3);
                let [center, composer, status_bar] = Layout::vertical([
                    Constraint::Min(0),
                    Constraint::Length(composer_height),
                    Constraint::Length(status_height),
                ])
                .areas(area);
                layout.composer = non_empty(composer);
                layout.status_bar = non_empty(status_bar);
                center
            }
        };

        layout.assign_center_panels(center, context.overlay);
        layout.overlay = match context.overlay {
            Some(
                OverlayKind::Command
                | OverlayKind::Help
                | OverlayKind::Approval
                | OverlayKind::Confirmation,
            ) => non_empty(centered_overlay(area)),
            Some(OverlayKind::Sessions | OverlayKind::Context) | None => None,
        };
        layout
    }

    pub fn rects(&self) -> impl Iterator<Item = Rect> {
        [
            self.header,
            self.sessions,
            self.conversation,
            self.context,
            self.composer,
            self.status_bar,
            self.overlay,
        ]
        .into_iter()
        .flatten()
    }

    fn empty(mode: ChatLayoutMode) -> Self {
        Self {
            mode,
            header: None,
            sessions: None,
            conversation: None,
            context: None,
            composer: None,
            status_bar: None,
            overlay: None,
        }
    }

    fn assign_center_panels(&mut self, center: Rect, overlay: Option<OverlayKind>) {
        let Some(center) = non_empty(center) else {
            return;
        };

        match self.mode {
            ChatLayoutMode::Wide => {
                let [sessions, conversation, context] = Layout::horizontal([
                    Constraint::Percentage(18),
                    Constraint::Min(1),
                    Constraint::Percentage(20),
                ])
                .areas(center);
                self.sessions = non_empty(sessions);
                self.conversation = non_empty(conversation);
                self.context = non_empty(context);
            }
            ChatLayoutMode::Medium => {
                self.conversation = Some(center);
                match overlay {
                    Some(OverlayKind::Sessions) => {
                        let drawer_width = center.width.min(36);
                        let [drawer, _remainder] = Layout::horizontal([
                            Constraint::Length(drawer_width),
                            Constraint::Min(0),
                        ])
                        .areas(center);
                        self.sessions = non_empty(drawer);
                    }
                    Some(OverlayKind::Context) => {
                        let drawer_width = center.width.min(40);
                        let [_remainder, drawer] = Layout::horizontal([
                            Constraint::Min(0),
                            Constraint::Length(drawer_width),
                        ])
                        .areas(center);
                        self.context = non_empty(drawer);
                    }
                    Some(
                        OverlayKind::Command
                        | OverlayKind::Help
                        | OverlayKind::Approval
                        | OverlayKind::Confirmation,
                    )
                    | None => {}
                }
            }
            ChatLayoutMode::Compact => {
                self.conversation = Some(center);
                match overlay {
                    Some(OverlayKind::Sessions) => self.sessions = Some(center),
                    Some(OverlayKind::Context) => self.context = Some(center),
                    Some(
                        OverlayKind::Command
                        | OverlayKind::Help
                        | OverlayKind::Approval
                        | OverlayKind::Confirmation,
                    )
                    | None => {}
                }
            }
            ChatLayoutMode::Short => {
                self.conversation = Some(center);
            }
        }
    }
}

fn mode_for(area: Rect) -> ChatLayoutMode {
    if area.height < SAFE_COMPACT_MIN_HEIGHT {
        ChatLayoutMode::Short
    } else if area.width >= WIDE_MIN_WIDTH {
        ChatLayoutMode::Wide
    } else if area.width >= MEDIUM_MIN_WIDTH {
        ChatLayoutMode::Medium
    } else {
        ChatLayoutMode::Compact
    }
}

fn centered_overlay(area: Rect) -> Rect {
    let [horizontal] = Layout::horizontal([Constraint::Percentage(80)])
        .flex(Flex::Center)
        .areas(area);
    let [centered] = Layout::vertical([Constraint::Percentage(80)])
        .flex(Flex::Center)
        .areas(horizontal);
    centered
}

fn non_empty(rect: Rect) -> Option<Rect> {
    (rect.width > 0 && rect.height > 0).then_some(rect)
}
