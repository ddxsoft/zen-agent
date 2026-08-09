use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use zen_agent_presentation::StatusBlock;

use crate::app::{AppState, LoadState};
use crate::theme::ThemeRole;
use crate::widgets::{inner_width, panel, truncate_line, RenderContext};

pub(super) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    let width = inner_width(area);
    let mut lines = vec![Line::from("Control Plane")];
    lines.extend(load_lines(&state.status_view.control_plane, width));
    lines.push(Line::from("Skill Catalog"));
    lines.extend(load_lines(&state.status_view.skill_catalog, width));
    frame.render_widget(
        Paragraph::new(lines)
            .style(
                context
                    .theme
                    .style(ThemeRole::Text, context.capabilities.color_depth),
            )
            .block(panel("Status", context)),
        area,
    );
}

fn load_lines(state: &LoadState<Vec<StatusBlock>>, width: usize) -> Vec<Line<'static>> {
    match state {
        LoadState::Idle => vec![Line::from("not loaded")],
        LoadState::Loading { .. } => vec![Line::from("loading")],
        LoadState::Failed(_) => vec![Line::from("unavailable: operator_fetch_failed")],
        LoadState::Ready(blocks) => block_lines(blocks, width),
        LoadState::Degraded { last_good, .. } => {
            let mut lines = vec![Line::from("degraded: operator_fetch_failed")];
            lines.extend(block_lines(last_good, width));
            lines
        }
    }
}

fn block_lines(blocks: &[StatusBlock], width: usize) -> Vec<Line<'static>> {
    if blocks.is_empty() {
        return vec![Line::from("no data")];
    }
    blocks
        .iter()
        .flat_map(|block| {
            let mut rows = vec![Line::from(truncate_line(
                &format!("{}: {} ({})", block.category, block.summary, block.state),
                width,
            ))];
            rows.extend(block.fields.iter().map(|field| {
                Line::from(truncate_line(
                    &format!("{}: {}", field.key, field.value),
                    width,
                ))
            }));
            rows
        })
        .collect()
}
