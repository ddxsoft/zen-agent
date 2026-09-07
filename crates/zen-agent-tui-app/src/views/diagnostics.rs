use crate::app::{AppState, DiagnosticsViewData, LoadState};
use crate::theme::ThemeRole;
use crate::viewport::ensure_selected_visible;
use crate::widgets::{inner_width, panel, truncate_line, RenderContext};
use ratatui::{layout::Rect, text::Line, widgets::Paragraph, Frame};

pub(super) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    let width = inner_width(area);
    let capacity = usize::from(area.height.saturating_sub(2));
    let lines = match &state.diagnostics_view.data {
        LoadState::Idle => vec![Line::from("not loaded")],
        LoadState::Loading { .. } => vec![Line::from("loading")],
        LoadState::Failed(_) => vec![Line::from("unavailable: operator_fetch_failed")],
        LoadState::Degraded { last_good, .. } => {
            let mut lines = vec![Line::from("degraded: operator_fetch_failed")];
            lines.extend(blocks(last_good, state, width, capacity.saturating_sub(1)));
            lines
        }
        LoadState::Ready(data) => blocks(data, state, width, capacity),
    };
    frame.render_widget(
        Paragraph::new(lines)
            .style(
                context
                    .theme
                    .style(ThemeRole::Text, context.capabilities.color_depth),
            )
            .block(panel("Diagnostics", context)),
        area,
    );
}

fn blocks(
    data: &DiagnosticsViewData,
    state: &AppState,
    width: usize,
    capacity: usize,
) -> Vec<Line<'static>> {
    if data.blocks.is_empty() {
        return vec![Line::from("no diagnostics reported by service")];
    }
    let window = ensure_selected_visible(
        data.blocks.len(),
        Some(state.diagnostics_view.selected),
        0,
        capacity,
    );
    let mut lines = data.blocks[window.start..window.end]
        .iter()
        .enumerate()
        .map(|(offset, block)| {
            let index = window.start + offset;
            let label = block.codes.first().map(String::as_str).unwrap_or("healthy");
            Line::from(truncate_line(
                &format!(
                    "{} {}",
                    if index == state.diagnostics_view.selected {
                        ">"
                    } else {
                        " "
                    },
                    label
                ),
                width,
            ))
        })
        .collect::<Vec<_>>();
    if state.diagnostics_view.detail_open {
        if let Some(block) = data.blocks.get(state.diagnostics_view.selected) {
            lines.push(Line::from("Diagnostics Detail"));
            lines.extend(block.fields.iter().map(|field| {
                Line::from(truncate_line(
                    &format!("{}: {}", field.key, field.value),
                    width,
                ))
            }));
        }
    }
    lines
}
