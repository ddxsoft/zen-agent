use crate::app::{AppState, LoadState, McpViewData};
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
    let lines = match &state.mcp_view.data {
        LoadState::Idle => vec![Line::from("not loaded")],
        LoadState::Loading { .. } => vec![Line::from("loading")],
        LoadState::Failed(_) => vec![Line::from("unavailable: operator_fetch_failed")],
        LoadState::Degraded { last_good, .. } => {
            let mut lines = vec![Line::from("degraded: operator_fetch_failed")];
            lines.extend(rows(last_good, state, width, capacity.saturating_sub(1)));
            lines
        }
        LoadState::Ready(data) => rows(data, state, width, capacity),
    };
    frame.render_widget(
        Paragraph::new(lines)
            .style(
                context
                    .theme
                    .style(ThemeRole::Text, context.capabilities.color_depth),
            )
            .block(panel("MCP", context)),
        area,
    );
}
fn rows(data: &McpViewData, state: &AppState, width: usize, capacity: usize) -> Vec<Line<'static>> {
    if data.rows.is_empty() {
        return vec![Line::from("no MCP servers reported by service")];
    }
    let window =
        ensure_selected_visible(data.rows.len(), Some(state.mcp_view.selected), 0, capacity);
    let mut lines = data.rows[window.start..window.end]
        .iter()
        .enumerate()
        .map(|(offset, row)| {
            let index = window.start + offset;
            Line::from(truncate_line(
                &format!(
                    "{} {} | {}",
                    if index == state.mcp_view.selected {
                        ">"
                    } else {
                        " "
                    },
                    row.block.state,
                    row.block.summary
                ),
                width,
            ))
        })
        .collect::<Vec<_>>();
    if state.mcp_view.detail_open {
        if let Some(row) = data.rows.get(state.mcp_view.selected) {
            lines.push(Line::from("MCP Detail"));
            lines.extend(row.block.fields.iter().map(|field| {
                Line::from(truncate_line(
                    &format!("{}: {}", field.key, field.value),
                    width,
                ))
            }));
            lines.extend(
                row.intents
                    .iter()
                    .map(|intent| Line::from(intent.summary_code)),
            );
        }
    }
    lines
}
