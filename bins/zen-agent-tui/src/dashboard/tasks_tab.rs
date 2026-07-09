use super::{
    redact_dashboard_metadata, DashboardState, DashboardTab, DashboardTabPanel, TabAction,
};
use crate::client::TaskSnapshot;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct TasksTab {
    tasks: Vec<TaskSnapshot>,
    selected_index: usize,
    detail_open: bool,
    loaded: bool,
    focused: bool,
    refresh_interval: Duration,
    last_refresh_attempt: Option<Instant>,
    refresh_requested: bool,
}

impl TasksTab {
    pub fn new() -> Self {
        Self {
            tasks: Vec::new(),
            selected_index: 0,
            detail_open: false,
            loaded: false,
            focused: false,
            refresh_interval: Duration::from_secs(2),
            last_refresh_attempt: None,
            refresh_requested: false,
        }
    }

    pub fn with_tasks(tasks: Vec<TaskSnapshot>) -> Self {
        Self {
            tasks,
            selected_index: 0,
            detail_open: false,
            loaded: true,
            focused: false,
            refresh_interval: Duration::from_secs(2),
            last_refresh_attempt: Some(Instant::now()),
            refresh_requested: false,
        }
    }

    pub fn set_tasks(&mut self, tasks: Vec<TaskSnapshot>) {
        self.tasks = tasks;
        self.loaded = true;
        if self.tasks.is_empty() {
            self.selected_index = 0;
            self.detail_open = false;
        } else if self.selected_index >= self.tasks.len() {
            self.selected_index = self.tasks.len() - 1;
        }
    }

    pub fn tasks_loaded(&self) -> bool {
        self.loaded
    }

    pub fn refresh_requested(&self) -> bool {
        self.refresh_requested
            || (self.focused
                && (!self.loaded
                    || self
                        .last_refresh_attempt
                        .map(|last| last.elapsed() >= self.refresh_interval)
                        .unwrap_or(true)))
    }

    pub fn mark_refresh_attempted(&mut self) {
        self.last_refresh_attempt = Some(Instant::now());
        self.refresh_requested = false;
    }

    fn selected_task(&self) -> Option<&TaskSnapshot> {
        self.tasks.get(self.selected_index)
    }
}

impl Default for TasksTab {
    fn default() -> Self {
        Self::new()
    }
}

impl DashboardTabPanel for TasksTab {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn tab(&self) -> DashboardTab {
        DashboardTab::Tasks
    }

    fn draw_lines(&self, _state: &DashboardState) -> Vec<String> {
        render_tasks_tab_lines(&self.tasks, self.selected_index, self.detail_open)
    }

    fn handle_key(&mut self, key: KeyEvent) -> TabAction {
        if key.kind != KeyEventKind::Press {
            return TabAction::None;
        }

        match key.code {
            KeyCode::Char('r') => {
                self.refresh_requested = true;
                TabAction::Status("Tasks refresh requested".to_owned())
            }
            KeyCode::Down if !self.tasks.is_empty() => {
                self.selected_index = (self.selected_index + 1).min(self.tasks.len() - 1);
                selected_status(self.selected_task())
            }
            KeyCode::Up if !self.tasks.is_empty() => {
                self.selected_index = self.selected_index.saturating_sub(1);
                selected_status(self.selected_task())
            }
            KeyCode::Enter if self.selected_task().is_some() => {
                self.detail_open = true;
                TabAction::Status(format!(
                    "opened task detail {}",
                    self.selected_task().expect("checked").task_id
                ))
            }
            KeyCode::Esc if self.detail_open => {
                self.detail_open = false;
                TabAction::Status("closed task detail".to_owned())
            }
            _ => TabAction::None,
        }
    }

    fn on_focus(&mut self) {
        self.focused = true;
    }

    fn on_blur(&mut self) {
        self.focused = false;
    }
}

fn selected_status(task: Option<&TaskSnapshot>) -> TabAction {
    task.map(|task| TabAction::Status(format!("selected task {}", task.task_id)))
        .unwrap_or(TabAction::None)
}

pub fn render_tasks_tab_lines(
    tasks: &[TaskSnapshot],
    selected_index: usize,
    detail_open: bool,
) -> Vec<String> {
    let mut lines = vec![
        "Active: Tasks".to_owned(),
        "keys: Up/Down select | Enter: detail | Esc: close detail | r: refresh".to_owned(),
    ];

    if tasks.is_empty() {
        lines.push("no tasks reported by service".to_owned());
        return lines;
    }

    for (index, task) in tasks.iter().enumerate() {
        let marker = if index == selected_index { ">" } else { " " };
        lines.push(format!(
            "{marker} {} | approval={} | background={} | {} | {} | {}",
            task.lifecycle_state,
            task.latest_approval_request_state,
            task.latest_background_job_state,
            task.task_id,
            task.session_id,
            task.last_event_type
        ));
    }

    if detail_open {
        if let Some(task) = tasks.get(selected_index) {
            lines.extend([
                "Task Detail".to_owned(),
                format!("task_id: {}", task.task_id),
                format!("session_id: {}", task.session_id),
                format!("workspace_id: {}", task.workspace_id),
                format!("state: {}", task.lifecycle_state),
                format!("events: {}", task.task_event_count),
                format!("last_event_type: {}", task.last_event_type),
                format!(
                    "input: {}",
                    truncate_dashboard_value(&redact_dashboard_metadata(&task.input_text))
                ),
            ]);
        }
    }

    lines
}

fn truncate_dashboard_value(value: &str) -> String {
    const MAX_LEN: usize = 120;
    if value.chars().count() <= MAX_LEN {
        return value.to_owned();
    }

    let mut truncated = value.chars().take(MAX_LEN).collect::<String>();
    truncated.push_str("...");
    truncated
}
