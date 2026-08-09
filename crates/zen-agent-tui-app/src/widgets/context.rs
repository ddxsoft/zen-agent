use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::AppState;
use crate::theme::ThemeRole;

use super::{inner_width, panel, truncate_line, RenderContext};

pub(crate) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    let width = inner_width(area);
    let mut lines = Vec::new();
    if let Some(task) = &state.context.task {
        lines.push((
            format!("task: {} [{}]", task.task_id, task.state),
            ThemeRole::Task,
        ));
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
    }
    if let Some(error) = &state.context.error {
        lines.push((format!("error: {}", error.code), ThemeRole::Error));
    }
    if lines.is_empty() {
        lines.push(("No active context".to_owned(), ThemeRole::Muted));
    }
    let lines = lines
        .into_iter()
        .map(|(line, role)| {
            Line::styled(
                truncate_line(&line, width),
                context.theme.style(role, context.capabilities.color_depth),
            )
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(lines).block(panel("Context", context)), area);
}
