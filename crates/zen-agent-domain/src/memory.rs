use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SessionId, TaskId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryRuntimeState {
    Ok,
    Skipped,
    Degraded,
    Failed,
}

impl MemoryRuntimeState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Skipped => "SKIPPED",
            Self::Degraded => "DEGRADED",
            Self::Failed => "FAILED",
        }
    }

    pub fn as_note_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Skipped => "skipped",
            Self::Degraded => "degraded",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryFailureCategory {
    Store,
    Io,
    Validation,
    Unknown,
}

impl MemoryFailureCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Store => "store",
            Self::Io => "io",
            Self::Validation => "validation",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemoryId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryScope {
    User,
    Workspace,
    Session,
}

impl MemoryScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::User => "USER",
            Self::Workspace => "WORKSPACE",
            Self::Session => "SESSION",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryRecord {
    pub memory_id: MemoryId,
    pub workspace_id: Option<String>,
    pub scope: MemoryScope,
    pub session_id: Option<SessionId>,
    pub source_task_id: Option<TaskId>,
    pub title: String,
    pub content: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl MemoryRecord {
    pub fn new_user(title: String, content: String, now: OffsetDateTime) -> Self {
        Self {
            memory_id: MemoryId(Uuid::new_v4()),
            workspace_id: None,
            scope: MemoryScope::User,
            session_id: None,
            source_task_id: None,
            title,
            content,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn new_workspace(
        workspace_id: String,
        title: String,
        content: String,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            memory_id: MemoryId(Uuid::new_v4()),
            workspace_id: Some(workspace_id),
            scope: MemoryScope::Workspace,
            session_id: None,
            source_task_id: None,
            title,
            content,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn new_session(
        workspace_id: String,
        session_id: SessionId,
        source_task_id: Option<TaskId>,
        title: String,
        content: String,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            memory_id: MemoryId(Uuid::new_v4()),
            workspace_id: Some(workspace_id),
            scope: MemoryScope::Session,
            session_id: Some(session_id),
            source_task_id,
            title,
            content,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        match self.scope {
            MemoryScope::User => {
                if self.workspace_id.is_some() || self.session_id.is_some() {
                    return Err(anyhow!(
                        "USER memory must not carry workspace_id or session_id"
                    ));
                }
            }
            MemoryScope::Workspace => {
                if self.workspace_id.is_none() || self.session_id.is_some() {
                    return Err(anyhow!(
                        "WORKSPACE memory must carry workspace_id and must not carry session_id"
                    ));
                }
            }
            MemoryScope::Session => {
                if self.workspace_id.is_none() || self.session_id.is_none() {
                    return Err(anyhow!(
                        "SESSION memory must carry both workspace_id and session_id"
                    ));
                }
            }
        }

        Ok(())
    }
}
