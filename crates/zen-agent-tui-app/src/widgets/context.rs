use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::AppState;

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
        lines.push(format!("task: {} [{}]", task.task_id, task.state));
    }
    if let Some(tool) = &state.context.tool {
        lines.push(format!(
            "tool: {} [{}] {}",
            tool.tool_name, tool.state, tool.summary
        ));
    }
    lines.extend(
        state
            .context
            .skills
            .iter()
            .map(|skill| format!("skill: {} [{}]", skill.name, skill.state)),
    );
    if let Some(approval) = &state.context.approval {
        lines.push(format!(
            "approval: [{}] {}",
            approval.state, approval.summary
        ));
    }
    if lines.is_empty() {
        lines.push("No active context".to_owned());
    }
    let lines = lines
        .into_iter()
        .map(|line| Line::from(truncate_line(&line, width)))
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(lines).block(panel("Context", context.capabilities)),
        area,
    );
}
