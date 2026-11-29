mod approval;
mod composer;
mod context;
mod conversation;
pub mod display_window;
mod header;
mod sessions;
mod status_bar;

use ratatui::layout::Rect;
use ratatui::symbols::border;
use ratatui::text::Line;
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;

use crate::app::{AppState, OverlayKind};
use crate::input::ActionRegistry;
use crate::layout::{ChatLayout, ChatLayoutMode, WorkLayout};
use crate::terminal::{BorderSet, TerminalCapabilities};
use crate::theme::{Theme, ThemeRole};

pub use header::safe_endpoint_label;

pub(crate) use approval::{approval_can_approve, approval_choice_at};
pub(crate) use context::max_scroll_offset as context_max_scroll_offset;

pub struct RenderContext<'a> {
    pub capabilities: TerminalCapabilities,
    pub theme: Theme,
    pub registry: &'a ActionRegistry,
    pub workspace_label: &'a str,
    pub endpoint_label: &'a str,
}

pub fn render_shell_regions(
    frame: &mut Frame<'_>,
    state: &AppState,
    layout: &ChatLayout,
    context: &RenderContext<'_>,
) {
    if let Some(area) = layout.header {
        header::render(frame, area, state, context);
    }
    if let Some(area) = layout.conversation {
        conversation::render(frame, area, state, context);
    }
    if let Some(area) = layout.composer {
        composer::render(frame, area, layout.mode, state, context);
    }
    if let Some(area) = layout.sessions {
        if layout.mode != ChatLayoutMode::Wide {
            frame.render_widget(Clear, area);
        }
        sessions::render(frame, area, state, context);
    }
    if let Some(area) = layout.context {
        if layout.mode != ChatLayoutMode::Wide {
            frame.render_widget(Clear, area);
        }
        self::context::render(frame, area, state, context);
    }
    if let Some(area) = layout.status_bar {
        status_bar::render(frame, area, state, context);
    }
    if let (Some(area), Some(overlay)) = (layout.overlay, state.overlay) {
        match overlay.kind {
            OverlayKind::Approval | OverlayKind::Confirmation => {
                approval::render(frame, area, state, context)
            }
            _ => render_registry_overlay(frame, area, overlay.kind, context),
        }
    }
}

pub fn render_work_shell_regions(
    frame: &mut Frame<'_>,
    state: &AppState,
    layout: &WorkLayout,
    context: &RenderContext<'_>,
) {
    if let Some(area) = layout.header {
        header::render(frame, area, state, context);
    }
    if let Some(area) = layout.work_view {
        crate::views::render(frame, area, state, context);
    }
    if let Some(area) = layout.status_bar {
        status_bar::render(frame, area, state, context);
    }
    if let (Some(area), Some(overlay)) = (layout.overlay, state.overlay) {
        match overlay.kind {
            OverlayKind::Approval | OverlayKind::Confirmation => {
                approval::render(frame, area, state, context)
            }
            _ => render_registry_overlay(frame, area, overlay.kind, context),
        }
    }
}

pub(crate) fn panel<'a>(title: &'a str, context: &RenderContext<'_>) -> Block<'a> {
    let border_set = match context.capabilities.border_set {
        BorderSet::Unicode => border::ROUNDED,
        BorderSet::Ascii => ASCII_BORDER,
    };
    Block::default()
        .borders(Borders::ALL)
        .border_set(border_set)
        .border_style(
            context
                .theme
                .style(ThemeRole::Border, context.capabilities.color_depth),
        )
        .title_style(
            context
                .theme
                .style(ThemeRole::Text, context.capabilities.color_depth),
        )
        .title(title)
}

pub(crate) fn inner_width(area: Rect) -> usize {
    usize::from(area.width.saturating_sub(2))
}

pub(crate) fn truncate_line(value: &str, width: usize) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(width)
        .collect()
}

fn render_registry_overlay(
    frame: &mut Frame<'_>,
    area: Rect,
    kind: OverlayKind,
    context: &RenderContext<'_>,
) {
    let (title, rows) = match kind {
        OverlayKind::Command => ("Commands", context.registry.command_rows()),
        OverlayKind::Help => ("Help", context.registry.help_rows()),
        OverlayKind::Sessions
        | OverlayKind::Context
        | OverlayKind::Approval
        | OverlayKind::Confirmation => return,
    };
    let width = inner_width(area);
    let lines = rows
        .into_iter()
        .map(|(key, label)| Line::from(truncate_line(&format!("{key}  {label}"), width)))
        .collect::<Vec<_>>();
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines)
            .style(
                context
                    .theme
                    .style(ThemeRole::Text, context.capabilities.color_depth),
            )
            .block(panel(title, context)),
        area,
    );
}

const ASCII_BORDER: border::Set = border::Set {
    top_left: "+",
    top_right: "+",
    bottom_left: "+",
    bottom_right: "+",
    vertical_left: "|",
    vertical_right: "|",
    horizontal_top: "-",
    horizontal_bottom: "-",
};

pub(crate) fn wrap_panel_line(text: &str, width: usize) -> Vec<String> {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;

    let mut rows = Vec::new();
    for logical_line in text.split('\n') {
        let mut row = String::new();
        let mut row_width = 0;
        for word in logical_line.split_inclusive(' ') {
            let word_width = UnicodeWidthStr::width(word);
            if row_width > 0 && row_width + word_width > width {
                rows.push(std::mem::take(&mut row));
                row_width = 0;
            }
            for grapheme in word.graphemes(true) {
                let grapheme_width = UnicodeWidthStr::width(grapheme);
                if row_width > 0 && row_width + grapheme_width > width {
                    rows.push(std::mem::take(&mut row));
                    row_width = 0;
                }
                row.push_str(grapheme);
                row_width += grapheme_width;
            }
        }
        rows.push(row);
    }
    rows
}
