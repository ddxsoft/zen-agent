use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
use zen_agent_presentation::redact_operator_text;

use crate::app::AppState;
use crate::theme::ThemeRole;

use super::{inner_width, panel, RenderContext};

pub(crate) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    let width = usize::from(inner_width(area).max(1));
    let rows = wrapped_context_lines(state, width);
    let scroll_offset = state
        .context
        .scroll_offset
        .min(max_scroll_for_rows(rows.len(), area));
    let lines = rows
        .into_iter()
        .map(|(row, role)| {
            Line::styled(
                row,
                context.theme.style(role, context.capabilities.color_depth),
            )
        })
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(lines)
            .scroll((scroll_offset, 0))
            .block(panel("Context", context)),
        area,
    );
}

pub(crate) fn max_scroll_offset(state: &AppState, area: Rect) -> u16 {
    let width = usize::from(inner_width(area).max(1));
    max_scroll_for_rows(wrapped_context_lines(state, width).len(), area)
}

fn max_scroll_for_rows(row_count: usize, area: Rect) -> u16 {
    let visible_rows = usize::from(area.height.saturating_sub(2));
    row_count.saturating_sub(visible_rows).min(usize::from(
        u16::MAX.saturating_sub(area.height.saturating_sub(2)),
    )) as u16
}

fn wrapped_context_lines(state: &AppState, width: usize) -> Vec<(String, ThemeRole)> {
    context_lines(state)
        .into_iter()
        .flat_map(|(line, role)| {
            wrap_context_line(&line, width)
                .into_iter()
                .map(move |row| (row, role))
        })
        .collect()
}

fn context_lines(state: &AppState) -> Vec<(String, ThemeRole)> {
    let mut lines = Vec::new();
    if let Some(task) = &state.context.task {
        lines.push((
            format!("task: {} [{}]", task.task_id, task.state),
            ThemeRole::Task,
        ));
        lines.extend(task.fields.iter().filter_map(|field| {
            matches!(field.key, "from_state" | "reason").then(|| {
                let (safe, _) = redact_operator_text(&field.value);
                (format!("  {}: {safe}", field.key), ThemeRole::Text)
            })
        }));
    }
    if let Some(tool) = &state.context.tool {
        lines.push((
            format!("tool: {} [{}] {}", tool.tool_name, tool.state, tool.summary),
            ThemeRole::Tool,
        ));
    }
    lines.extend(state.context.skills.iter().map(|skill| {
        (
            format!("skill: {} [{}]", skill.name, skill.state),
            ThemeRole::Text,
        )
    }));
    if let Some(approval) = &state.context.approval {
        lines.push((
            format!("approval: [{}] {}", approval.state, approval.summary),
            ThemeRole::Approval,
        ));
        if let Some(reason_code) = approval.reason_code.as_ref().filter(|code| {
            !code.is_empty()
                && code
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
        }) {
            lines.push((format!("  reason: {reason_code}"), ThemeRole::Text));
        }
        lines.extend(approval.fields.iter().filter_map(|field| {
            matches!(
                field.key,
                "action"
                    | "target_kind"
                    | "target"
                    | "sandbox"
                    | "tool_units"
                    | "risk"
                    | "requested_tool"
                    | "command"
                    | "workspace"
                    | "operation_family"
                    | "risks"
                    | "policy_revision"
                    | "expires_at"
                    | "backend"
                    | "attestation"
                    | "resource_identity_changed"
                    | "mounts"
                    | "network"
                    | "environment_policy"
                    | "resource_ceilings"
                    | "requested_scope"
                    | "legal_scopes"
                    | "reusable_scope"
                    | "reusable_expires_at"
                    | "reusable_resource_ceilings"
            )
            .then(|| {
                let (safe, _) = redact_operator_text(&field.value);
                (format!("  {}: {safe}", field.key), ThemeRole::Text)
            })
        }));
    }
    if let Some(error) = &state.context.error {
        lines.push((format!("error: {}", error.code), ThemeRole::Error));
    }
    if lines.is_empty() {
        lines.push(("No active context".to_owned(), ThemeRole::Muted));
    }
    lines
}

fn wrap_context_line(text: &str, width: usize) -> Vec<String> {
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
