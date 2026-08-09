use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use zen_agent_presentation::TaskStatusBlock;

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
    let lines = match &state.tasks_view.data {
        LoadState::Idle => vec![Line::from("not loaded")],
        LoadState::Loading { .. } => vec![Line::from("loading")],
        LoadState::Failed(_) => vec![Line::from("unavailable: operator_fetch_failed")],
        LoadState::Degraded { last_good, .. } => {
            let mut lines = vec![Line::from("degraded: operator_fetch_failed")];
            lines.extend(task_lines(last_good, state, width));
            lines
        }
        LoadState::Ready(tasks) => task_lines(tasks, state, width),
    };
    frame.render_widget(
        Paragraph::new(lines)
            .style(
                context
                    .theme
                    .style(ThemeRole::Text, context.capabilities.color_depth),
            )
            .block(panel("Tasks", context)),
        area,
    );
}

fn task_lines(tasks: &[TaskStatusBlock], state: &AppState, width: usize) -> Vec<Line<'static>> {
    if tasks.is_empty() {
        return vec![Line::from("no tasks reported by service")];
    }
    let mut lines = tasks
        .iter()
        .enumerate()
        .map(|(index, task)| {
            let marker = if index == state.tasks_view.selected {
                ">"
            } else {
                " "
            };
            Line::from(truncate_line(
                &format!("{marker} {} | {}", task.state, task.task_id),
                width,
            ))
        })
        .collect::<Vec<_>>();
    if state.tasks_view.detail_open {
        if let Some(task) = tasks.get(state.tasks_view.selected) {
            lines.push(Line::from("Task Detail"));
            lines.push(Line::from(truncate_line(
                &format!("task_id: {}", task.task_id),
                width,
            )));
            lines.extend(task.fields.iter().map(|field| {
                Line::from(truncate_line(
                    &format!("{}: {}", field.key, field.value),
                    width,
                ))
            }));
            if is_cancelable(task) {
                lines.push(Line::from("Cancel task"));
            }
        }
    }
    lines
}

pub(crate) fn is_cancelable(task: &TaskStatusBlock) -> bool {
    !task.task_id.trim().is_empty()
        && !matches!(task.state.as_str(), "COMPLETED" | "FAILED" | "CANCELED")
}
