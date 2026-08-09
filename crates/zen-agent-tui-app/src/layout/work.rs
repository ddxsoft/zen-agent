use ratatui::layout::{Constraint, Flex, Layout, Rect};

use super::LayoutContext;
use crate::app::OverlayKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkLayout {
    pub header: Option<Rect>,
    pub work_view: Option<Rect>,
    pub status_bar: Option<Rect>,
    pub overlay: Option<Rect>,
}

impl WorkLayout {
    pub fn compute(area: Rect, context: &LayoutContext) -> Self {
        if area.width == 0 || area.height == 0 {
            return Self {
                header: None,
                work_view: None,
                status_bar: None,
                overlay: None,
            };
        }
        let (header_height, status_height) = if area.height < 12 { (0, 1) } else { (3, 1) };
        let [header, work_view, status_bar] = Layout::vertical([
            Constraint::Length(header_height),
            Constraint::Min(0),
            Constraint::Length(status_height),
        ])
        .areas(area);
        let overlay = context.overlay.and_then(|kind| match kind {
            OverlayKind::Command
            | OverlayKind::Help
            | OverlayKind::Approval
            | OverlayKind::Confirmation => {
                let [horizontal] = Layout::horizontal([Constraint::Percentage(80)])
                    .flex(Flex::Center)
                    .areas(area);
                let [centered] = Layout::vertical([Constraint::Percentage(80)])
                    .flex(Flex::Center)
                    .areas(horizontal);
                non_empty(centered)
            }
            OverlayKind::Sessions | OverlayKind::Context => None,
        });
        Self {
            header: non_empty(header),
            work_view: non_empty(work_view),
            status_bar: non_empty(status_bar),
            overlay,
        }
    }
}

fn non_empty(rect: Rect) -> Option<Rect> {
    (rect.width > 0 && rect.height > 0).then_some(rect)
}
