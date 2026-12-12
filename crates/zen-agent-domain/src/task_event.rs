use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::task::TaskId;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TaskEventId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskEventKind {
    TaskCreated,
    TaskTransitioned,
    SubagentSpawnRequested,
    SubagentSpawnDecided,
    SubagentStateChanged,
    SubagentDispatchCommitted,
}

impl TaskEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TaskCreated => "TaskCreated",
            Self::TaskTransitioned => "TaskTransitioned",
            Self::SubagentSpawnRequested => "subagent.spawn.requested",
            Self::SubagentSpawnDecided => "subagent.spawn.decided",
            Self::SubagentStateChanged => "subagent.state_changed",
            Self::SubagentDispatchCommitted => "subagent.dispatch.committed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskCreatedPayload {
    pub input_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTransitionedPayload {
    pub from_state: String,
    pub to_state: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskEventRecord {
    pub event_id: TaskEventId,
    pub task_id: TaskId,
    pub sequence_no: i64,
    pub event_kind: TaskEventKind,
    pub payload_json: String,
    pub recorded_at: OffsetDateTime,
}
