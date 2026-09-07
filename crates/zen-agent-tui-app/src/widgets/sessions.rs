use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::{AppState, SessionLoading};
use crate::theme::ThemeRole;
use crate::viewport::ensure_selected_visible;

use super::{inner_width, panel, truncate_line, RenderContext};

pub(crate) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    let width = inner_width(area);
    let mut lines = Vec::new();
    match state.session.loading {
        SessionLoading::Listing => lines.push(Line::from("Loading sessions")),
        SessionLoading::LoadingSelected => lines.push(Line::from("Loading selected session")),
        SessionLoading::Idle => {}
    }
    if state.session.summaries.is_empty() && state.session.loading == SessionLoading::Idle {
        lines.push(Line::from("No sessions"));
    } else {
        let capacity = usize::from(area.height.saturating_sub(2)).saturating_sub(lines.len());
        let window = ensure_selected_visible(
            state.session.summaries.len(),
            state.session.highlighted_index,
            0,
            capacity,
        );
        lines.extend(
            state
                .session
                .summaries
                .get(window.start..window.end)
                .unwrap_or_default()
                .iter()
                .enumerate()
                .map(|(offset, summary)| {
                    let index = window.start + offset;
                    let highlighted = if state.session.highlighted_index == Some(index) {
                        '>'
                    } else {
                        ' '
                    };
                    let selected = if state.session.selected_session_id.as_deref()
                        == Some(summary.session_id.as_str())
                    {
                        '*'
                    } else {
                        ' '
                    };
                    let label = if summary.title.trim().is_empty() {
                        summary.session_id.as_str()
                    } else {
                        summary.title.as_str()
                    };
                    let line = Line::from(truncate_line(
                        &format!("{highlighted}{selected} {label}"),
                        width,
                    ));
                    if state.session.highlighted_index == Some(index) {
                        line.style(
                            context
                                .theme
                                .style(ThemeRole::Selection, context.capabilities.color_depth),
                        )
                    } else {
                        line.style(
                            context
                                .theme
                                .style(ThemeRole::Text, context.capabilities.color_depth),
                        )
                    }
                }),
        );
    }
    frame.render_widget(
        Paragraph::new(lines).block(panel("Sessions", context)),
        area,
    );
}
