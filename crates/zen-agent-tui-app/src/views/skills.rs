use ratatui::{layout::Rect, text::Line, widgets::Paragraph, Frame};

use crate::app::{AppState, LoadState, SkillReviewState, SkillsViewData};
use crate::theme::ThemeRole;
use crate::viewport::ensure_selected_visible;
use crate::widgets::{inner_width, panel, truncate_line, wrap_panel_line, RenderContext};

pub(super) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    if let Some(review) = state.skill_review.as_ref() {
        let lines = review_lines(review, inner_width(area).max(1));
        let clamped_scroll = review.scroll.min(review_scroll_limit(lines.len(), area));
        frame.render_widget(
            Paragraph::new(lines)
                .scroll((clamped_scroll, 0))
                .block(panel("Skills", context)),
            area,
        );
        return;
    }
    let width = inner_width(area);
    let capacity = usize::from(area.height.saturating_sub(2))
        .saturating_sub(usize::from(state.skill_use_result.is_some()));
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

fn skill_header_lines(data: &SkillsViewData, state: &AppState, width: usize) -> Vec<Line<'static>> {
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
        lines.push(Line::from(if state.skills_view.detail_open {
            "Read-only compatibility | J/K: scroll details"
        } else {
            "Read-only compatibility: update or enable the service skills UI to use/remove skills."
        }));
    }
    if let Some(usage) = &data.usage {
        lines.push(Line::from(if usage.daily_use_ui_enabled {
            if state.skills_view.detail_open {
                "Enter: use/remove | x: remove | d: close details | J/K: scroll | r: refresh"
            } else {
                "Enter: use/remove | x: remove session attachment | d: details | r: refresh"
            }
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
        if usage.next_page_token.is_some() || !state.skill_page_history.is_empty() {
            let mut nav = Vec::new();
            if !state.skill_page_history.is_empty() {
                nav.push("P/[: prev page");
            }
            if usage.next_page_token.is_some() {
                nav.push("p/]: next page");
            }
            lines.push(Line::from(format!("Pagination: {}", nav.join(" | "))));
        }
        if usage.truncated {
            lines.push(Line::from(format!(
                "{} details omitted",
                usage.omitted_count
            )));
        }
    }
    lines
}

fn skill_lines(
    data: &SkillsViewData,
    state: &AppState,
    width: usize,
    capacity: usize,
) -> Vec<Line<'static>> {
    let mut lines = skill_header_lines(data, state, width);
    if data.rows.is_empty() {
        lines.push(Line::from("no skills reported by service"));
        return lines;
    }
    let remaining = capacity.saturating_sub(lines.len());
    let detail_lines = if state.skills_view.detail_open {
        data.rows.get(state.skills_view.selected).map(|row| {
            let mut detail = vec![Line::from("Skill Detail")];
            detail.extend(row.block.fields.iter().map(|field| {
                Line::from(truncate_line(
                    &format!("{}: {}", field.key, field.value),
                    width,
                ))
            }));
            detail.extend(
                row.intents
                    .iter()
                    .map(|pending| Line::from(pending.summary_code)),
            );
            detail
        })
    } else {
        None
    };
    let detail_capacity = detail_lines
        .as_ref()
        .map_or(0, |detail| skill_detail_capacity(remaining, detail.len()));
    let row_capacity = remaining.saturating_sub(detail_capacity);
    let window = ensure_selected_visible(
        data.rows.len(),
        Some(state.skills_view.selected),
        0,
        row_capacity.max(1),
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
    if let Some(detail) = detail_lines {
        if detail_capacity > 0 {
            let max_scroll = detail.len().saturating_sub(detail_capacity);
            let scroll = usize::from(state.skill_detail_scroll).min(max_scroll);
            lines.extend(detail.into_iter().skip(scroll).take(detail_capacity));
        }
    }
    lines
}

fn skill_detail_capacity(remaining: usize, line_count: usize) -> usize {
    if remaining <= 2 {
        remaining.saturating_sub(1)
    } else {
        line_count.min((remaining / 2).max(3)).min(remaining - 1)
    }
}

pub(crate) fn detail_scroll_limit(data: &SkillsViewData, state: &AppState) -> u16 {
    let Some(row) = data.rows.get(state.skills_view.selected) else {
        return 0;
    };
    let Some(area) = work_area(state) else {
        return 0;
    };
    let header = skill_header_lines(data, state, inner_width(area)).len();
    let remaining = usize::from(area.height.saturating_sub(2))
        .saturating_sub(header)
        .saturating_sub(usize::from(state.skill_use_result.is_some()))
        .saturating_sub(usize::from(matches!(
            state.skills_view.data,
            LoadState::Degraded { .. }
        )));
    let line_count = 1 + row.block.fields.len() + row.intents.len();
    let capacity = skill_detail_capacity(remaining, line_count);
    if capacity == 0 {
        return 0;
    }
    line_count
        .saturating_sub(capacity)
        .min(usize::from(u16::MAX)) as u16
}

fn work_area(state: &AppState) -> Option<Rect> {
    crate::layout::WorkLayout::compute(
        Rect::new(0, 0, state.terminal_columns, state.terminal_rows),
        &crate::layout::LayoutContext {
            overlay: state.overlay.map(|overlay| overlay.kind),
        },
    )
    .work_view
}

fn review_lines(review: &SkillReviewState, width: usize) -> Vec<Line<'static>> {
    let can_confirm = review
        .snapshot
        .as_ref()
        .is_some_and(|snapshot| snapshot.confirmation_available())
        && review.in_flight.is_none();
    let mut lines = vec![if can_confirm {
        "Skill Review | Enter/y confirm | Esc/n close | x reject | arrows scroll"
    } else {
        "Skill Review | Esc/n close | arrows scroll | confirmation unavailable"
    }
    .to_owned()];
    lines.push(format!(
        "{} | this session, from the next submitted turn",
        zen_agent_presentation::redact_operator_text(&review.skill_name).0
    ));
    if let Some(snapshot) = review.snapshot.as_ref() {
        let mut projection = zen_agent_presentation::ProjectionSession::new("tui:review");
        let document = zen_agent_presentation::project_skill_use_review(snapshot, &mut projection);
        lines.extend(
            zen_agent_presentation::format_skill_operator_document(&document)
                .lines()
                .map(str::to_owned),
        );
    } else {
        lines.push("preparing review".to_owned());
    }
    if review.in_flight.is_some() {
        lines.push("request in progress; confirmation disabled".to_owned());
    }
    lines
        .into_iter()
        .flat_map(|line| wrap_panel_line(&line, width))
        .map(Line::from)
        .collect()
}

fn review_scroll_limit(row_count: usize, area: Rect) -> u16 {
    let visible = area.height.saturating_sub(2);
    if visible == 0 {
        return 0;
    }
    row_count
        .saturating_sub(usize::from(visible))
        .min(usize::from(u16::MAX.saturating_sub(visible))) as u16
}

pub(crate) fn skill_review_scroll_limit(state: &AppState) -> u16 {
    match (state.skill_review.as_ref(), work_area(state)) {
        (Some(review), Some(area)) => {
            review_scroll_limit(review_lines(review, inner_width(area).max(1)).len(), area)
        }
        _ => 0,
    }
}
