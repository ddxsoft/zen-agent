use crate::app::{AppState, ChannelsViewData, LoadState, OperatorRow};
use crate::theme::ThemeRole;
use crate::viewport::ensure_selected_visible;
use crate::widgets::{inner_width, panel, truncate_line, RenderContext};
use ratatui::{layout::Rect, text::Line, widgets::Paragraph, Frame};
use zen_agent_presentation::StatusBlock;

pub(super) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    let width = inner_width(area);
    let capacity = usize::from(area.height.saturating_sub(2));
    let lines = match &state.channels_view.data {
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
            .block(panel("Channels", context)),
        area,
    );
}

fn rows(
    data: &ChannelsViewData,
    state: &AppState,
    width: usize,
    capacity: usize,
) -> Vec<Line<'static>> {
    let visible = filtered_rows(data, &state.channel_filter);
    if visible.is_empty() {
        return vec![Line::from(if state.channel_filter.is_empty() {
            "no channel bindings reported by service"
        } else {
            "no channel bindings match filter"
        })];
    }
    let mut lines = vec![Line::from(truncate_line(
        &format!(
            "filter{}: {}",
            if state.channel_filter_mode { "*" } else { "" },
            state.channel_filter
        ),
        width,
    ))];
    let window = ensure_selected_visible(
        visible.len(),
        Some(state.channels_view.selected),
        0,
        capacity.saturating_sub(1),
    );
    lines.extend(
        visible[window.start..window.end]
            .iter()
            .enumerate()
            .map(|(offset, row)| {
                let index = window.start + offset;
                Line::from(truncate_line(
                    &format!(
                        "{} {} | {}",
                        if index == state.channels_view.selected {
                            ">"
                        } else {
                            " "
                        },
                        row.block.state,
                        row.block.summary
                    ),
                    width,
                ))
            }),
    );
    if state.channels_view.detail_open {
        if let Some(row) = visible.get(state.channels_view.selected) {
            lines.push(Line::from("Channel Detail"));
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

pub(crate) fn filtered_rows<'a>(
    data: &'a ChannelsViewData,
    filter: &str,
) -> Vec<&'a OperatorRow<StatusBlock>> {
    let filter = filter.to_ascii_lowercase();
    data.rows
        .iter()
        .filter(|row| {
            filter.is_empty()
                || row.block.summary.to_ascii_lowercase().contains(&filter)
                || row.block.state.to_ascii_lowercase().contains(&filter)
                || row.block.fields.iter().any(|field| {
                    field.key.to_ascii_lowercase().contains(&filter)
                        || field.value.to_ascii_lowercase().contains(&filter)
                })
        })
        .collect()
}
