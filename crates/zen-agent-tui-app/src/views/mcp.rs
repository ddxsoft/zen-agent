use crate::app::{AppState, LoadState, McpViewData};
use crate::theme::ThemeRole;
use crate::widgets::{inner_width, panel, truncate_line, RenderContext};
use ratatui::{layout::Rect, text::Line, widgets::Paragraph, Frame};
pub(super) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    let width = inner_width(area);
    let lines = match &state.mcp_view.data {
        LoadState::Idle => vec![Line::from("not loaded")],
        LoadState::Loading { .. } => vec![Line::from("loading")],
        LoadState::Failed(_) => vec![Line::from("unavailable: operator_fetch_failed")],
        LoadState::Degraded { last_good, .. } => {
            let mut lines = vec![Line::from("degraded: operator_fetch_failed")];
            lines.extend(rows(last_good, state, width));
            lines
        }
        LoadState::Ready(data) => rows(data, state, width),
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
fn rows(data: &McpViewData, state: &AppState, width: usize) -> Vec<Line<'static>> {
    if data.rows.is_empty() {
        return vec![Line::from("no MCP servers reported by service")];
    }
    let mut lines = data
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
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
