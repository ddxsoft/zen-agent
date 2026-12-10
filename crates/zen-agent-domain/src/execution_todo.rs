use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionTodoStatus {
    Pending,
    InProgress,
    Completed,
}

impl ExecutionTodoStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExecutionTodoItem {
    pub id: String,
    pub text: String,
    pub status: ExecutionTodoStatus,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ExecutionTodo {
    pub revision: u64,
    pub items: Vec<ExecutionTodoItem>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TodoWriteInput {
    pub expected_revision: u64,
    pub items: Vec<ExecutionTodoItem>,
}

impl TodoWriteInput {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.items.len() <= 20, "todo.too_many_items");
        let mut ids = HashSet::new();
        for item in &self.items {
            ensure!(
                (1..=64).contains(&item.id.len())
                    && item
                        .id
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
                "todo.invalid_id"
            );
            ensure!(ids.insert(&item.id), "todo.duplicate_id");
            ensure!(
                item.text.len() <= 512 && !item.text.trim().is_empty(),
                "todo.invalid_text"
            );
        }
        Ok(())
    }
}

pub enum TodoWriteOutcome {
    Updated(ExecutionTodo),
    Conflict(ExecutionTodo),
}
