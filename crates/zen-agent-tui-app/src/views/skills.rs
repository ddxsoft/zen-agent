use ratatui::{layout::Rect, text::Line, widgets::Paragraph, Frame};

use crate::app::{AppState, LoadState, SkillsViewData};
use crate::theme::ThemeRole;
use crate::viewport::ensure_selected_visible;
use crate::widgets::{inner_width, panel, truncate_line, RenderContext};

pub(super) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    let width = inner_width(area);
    let capacity = usize::from(area.height.saturating_sub(2));
    let lines = match &state.skills_view.data {
        LoadState::Idle => vec![Line::from("not loaded")],
        LoadState::Loading { .. } => vec![Line::from("loading")],
        LoadState::Failed(_) => vec![Line::from("unavailable: operator_fetch_failed")],
        LoadState::Degraded { last_good, .. } => {
            let mut lines = vec![Line::from("degraded: operator_fetch_failed")];
            lines.extend(skill_lines(
                last_good,
                state,
                width,
                capacity.saturating_sub(1),
            ));
            lines
        }
        LoadState::Ready(data) => skill_lines(data, state, width, capacity),
    };
    frame.render_widget(
        Paragraph::new(lines)
            .style(
                context
                    .theme
                    .style(ThemeRole::Text, context.capabilities.color_depth),
            )
            .block(panel("Skills", context)),
        area,
    );
}

fn skill_lines(
    data: &SkillsViewData,
    state: &AppState,
    width: usize,
    capacity: usize,
) -> Vec<Line<'static>> {
    let mut lines = data
        .summary
        .iter()
        .map(|block| {
            Line::from(truncate_line(
                &format!("{}: {}", block.category, block.summary),
                width,
            ))
        })
        .collect::<Vec<_>>();
    if data.rows.is_empty() {
        lines.push(Line::from("no skills reported by service"));
        return lines;
    }
    let row_capacity = capacity.saturating_sub(lines.len());
    let window = ensure_selected_visible(
        data.rows.len(),
        Some(state.skills_view.selected),
        0,
        row_capacity,
    );
    lines.extend(
        data.rows[window.start..window.end]
            .iter()
            .enumerate()
            .map(|(offset, row)| {
                let index = window.start + offset;
                let marker = if index == state.skills_view.selected {
                    ">"
                } else {
                    " "
                };
                Line::from(truncate_line(
                    &format!("{marker} {} | {}", row.block.state, row.block.summary),
                    width,
                ))
            }),
    );
    if state.skills_view.detail_open {
        if let Some(row) = data.rows.get(state.skills_view.selected) {
            lines.push(Line::from("Skill Detail"));
            lines.extend(row.block.fields.iter().map(|field| {
                Line::from(truncate_line(
                    &format!("{}: {}", field.key, field.value),
                    width,
                ))
            }));
            lines.extend(
                row.intents
                    .iter()
                    .map(|pending| Line::from(pending.summary_code)),
            );
        }
    }
    lines
}
