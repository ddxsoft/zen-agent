use ratatui::{
    layout::Rect,
    text::Line,
    widgets::{Paragraph, Wrap},
    Frame,
};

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
    if let Some(review) = state.skill_review.as_ref() {
        let can_confirm = review
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.confirmation_available())
            && review.in_flight.is_none();
        let mut lines = vec![Line::from(if can_confirm {
            "Skill Review | Enter/y confirm | Esc/n close | x reject | arrows scroll"
        } else {
            "Skill Review | Esc/n close | arrows scroll | confirmation unavailable"
        })];
        lines.push(Line::from(format!(
            "{} | this session, from the next submitted turn",
            zen_agent_presentation::redact_operator_text(&review.skill_name).0
        )));
        if let Some(snapshot) = review.snapshot.as_ref() {
            let mut projection = zen_agent_presentation::ProjectionSession::new("tui:review");
            let document =
                zen_agent_presentation::project_skill_use_review(snapshot, &mut projection);
            lines.extend(
                zen_agent_presentation::format_skill_operator_document(&document)
                    .lines()
                    .map(|line| Line::from(line.to_owned())),
            );
        } else {
            lines.push(Line::from("preparing review"));
        }
        if review.in_flight.is_some() {
            lines.push(Line::from("request in progress; confirmation disabled"));
        }
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .scroll((review.scroll, 0))
                .block(panel("Skills", context)),
            area,
        );
        return;
    }
    let width = inner_width(area);
    let capacity = usize::from(area.height.saturating_sub(2));
    let mut lines = match &state.skills_view.data {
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
    if let Some(result) = &state.skill_use_result {
        lines.insert(
            0,
            Line::from(format!(
                "skill result: {} | {}",
                zen_agent_presentation::safe_skill_metadata(&result.skill_name),
                result.outcome.as_str()
            )),
        );
    }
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
    if !data
        .usage
        .as_ref()
        .is_some_and(|usage| usage.daily_use_ui_enabled)
    {
        lines.push(Line::from(
            "Read-only compatibility: update or enable the service skills UI to use/remove skills.",
        ));
    }
    if let Some(usage) = &data.usage {
        lines.push(Line::from(if usage.daily_use_ui_enabled {
            "Enter: use/remove | x: remove session attachment | d: details | r: refresh"
        } else if usage.catalog_available {
            "Enter: details | d: read-only details | r: refresh first page"
        } else {
            "Read-only compatibility | d: read-only details | r: refresh"
        }));
        if !usage.evidence_available {
            lines.push(Line::from(
                "Usage evidence unavailable; refresh when the service is ready.",
            ));
        }
        if usage.next_page_token.is_some() {
            lines.push(Line::from("More skills: p for next page"));
        }
        if usage.truncated {
            lines.push(Line::from(format!(
                "{} details omitted",
                usage.omitted_count
            )));
        }
    }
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
