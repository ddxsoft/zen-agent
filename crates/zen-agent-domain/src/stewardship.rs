use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SessionId, TaskId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StewardshipGoalId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FollowUpTaskId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WatchTriggerId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GoalMemoryLinkId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StewardshipGoalState {
    Active,
    Closed,
    Canceled,
}

impl StewardshipGoalState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Closed => "CLOSED",
            Self::Canceled => "CANCELED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FollowUpTaskState {
    Pending,
    Ready,
    Running,
    Completed,
    Canceled,
    Blocked,
}

impl FollowUpTaskState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Ready => "READY",
            Self::Running => "RUNNING",
            Self::Completed => "COMPLETED",
            Self::Canceled => "CANCELED",
            Self::Blocked => "BLOCKED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WatchTriggerKind {
    Time,
    ChannelMessage,
    TaskOutcome,
    Manual,
}

impl WatchTriggerKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Time => "TIME",
            Self::ChannelMessage => "CHANNEL_MESSAGE",
            Self::TaskOutcome => "TASK_OUTCOME",
            Self::Manual => "MANUAL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WatchTriggerState {
    Active,
    Fired,
    Canceled,
}

impl WatchTriggerState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Fired => "FIRED",
            Self::Canceled => "CANCELED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GoalMemoryLinkKind {
    ExperienceRecord,
    ProfileFact,
    SkillVersion,
    Task,
    FollowUpTask,
    ChannelEvidence,
    LearningIntent,
    MemoryEvidenceChunk,
}

impl GoalMemoryLinkKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ExperienceRecord => "EXPERIENCE_RECORD",
            Self::ProfileFact => "PROFILE_FACT",
            Self::SkillVersion => "SKILL_VERSION",
            Self::Task => "TASK",
            Self::FollowUpTask => "FOLLOW_UP_TASK",
            Self::ChannelEvidence => "CHANNEL_EVIDENCE",
            Self::LearningIntent => "LEARNING_INTENT",
            Self::MemoryEvidenceChunk => "MEMORY_EVIDENCE_CHUNK",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StewardshipGoal {
    pub goal_id: StewardshipGoalId,
    pub workspace_id: String,
    pub title: String,
    pub success_criteria: String,
    pub stewardship_scope: String,
    pub state: StewardshipGoalState,
    pub close_reason: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl StewardshipGoal {
    pub fn new(
        goal_id: StewardshipGoalId,
        workspace_id: impl Into<String>,
        title: impl Into<String>,
        success_criteria: impl Into<String>,
        stewardship_scope: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            goal_id,
            workspace_id: workspace_id.into(),
            title: title.into(),
            success_criteria: success_criteria.into(),
            stewardship_scope: stewardship_scope.into(),
            state: StewardshipGoalState::Active,
            close_reason: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn close(&mut self, reason: impl Into<String>, now: OffsetDateTime) {
        self.state = StewardshipGoalState::Closed;
        self.close_reason = reason.into();
        self.updated_at = now;
    }

    pub fn cancel(&mut self, reason: impl Into<String>, now: OffsetDateTime) {
        self.state = StewardshipGoalState::Canceled;
        self.close_reason = reason.into();
        self.updated_at = now;
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "workspace id is required"
        );
        ensure!(!self.title.trim().is_empty(), "goal title is required");
        ensure!(
            !self.success_criteria.trim().is_empty(),
            "goal success criteria is required"
        );
        ensure!(
            !self.stewardship_scope.trim().is_empty(),
            "goal stewardship scope is required"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowUpTask {
    pub follow_up_task_id: FollowUpTaskId,
    pub goal_id: StewardshipGoalId,
    pub session_id: SessionId,
    pub action_summary: String,
    pub state: FollowUpTaskState,
    pub ready_reason: String,
    pub cancel_reason: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl FollowUpTask {
    pub fn new(
        follow_up_task_id: FollowUpTaskId,
        goal_id: StewardshipGoalId,
        session_id: SessionId,
        action_summary: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            follow_up_task_id,
            goal_id,
            session_id,
            action_summary: action_summary.into(),
            state: FollowUpTaskState::Pending,
            ready_reason: String::new(),
            cancel_reason: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn mark_ready(&mut self, reason: impl Into<String>, now: OffsetDateTime) {
        self.state = FollowUpTaskState::Ready;
        self.ready_reason = reason.into();
        self.updated_at = now;
    }

    pub fn cancel(&mut self, reason: impl Into<String>, now: OffsetDateTime) {
        self.state = FollowUpTaskState::Canceled;
        self.cancel_reason = reason.into();
        self.updated_at = now;
    }

    pub fn complete(&mut self, now: OffsetDateTime) {
        self.state = FollowUpTaskState::Completed;
        self.updated_at = now;
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.action_summary.trim().is_empty(),
            "follow-up action summary is required"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchTrigger {
    pub watch_trigger_id: WatchTriggerId,
    pub goal_id: StewardshipGoalId,
    pub follow_up_task_id: FollowUpTaskId,
    pub kind: WatchTriggerKind,
    pub state: WatchTriggerState,
    pub due_at: Option<OffsetDateTime>,
    pub channel_adapter_id: String,
    pub external_thread_id: String,
    pub task_id: Option<TaskId>,
    pub fire_reason: String,
    pub cancel_reason: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl WatchTrigger {
    pub fn time_due(
        watch_trigger_id: Uuid,
        goal_id: StewardshipGoalId,
        follow_up_task_id: FollowUpTaskId,
        due_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            watch_trigger_id: WatchTriggerId(watch_trigger_id),
            goal_id,
            follow_up_task_id,
            kind: WatchTriggerKind::Time,
            state: WatchTriggerState::Active,
            due_at: Some(due_at),
            channel_adapter_id: String::new(),
            external_thread_id: String::new(),
            task_id: None,
            fire_reason: String::new(),
            cancel_reason: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn fire(&mut self, reason: impl Into<String>, now: OffsetDateTime) {
        self.state = WatchTriggerState::Fired;
        self.fire_reason = reason.into();
        self.updated_at = now;
    }

    pub fn cancel(&mut self, reason: impl Into<String>, now: OffsetDateTime) {
        self.state = WatchTriggerState::Canceled;
        self.cancel_reason = reason.into();
        self.updated_at = now;
    }

    pub fn validate(&self) -> Result<()> {
        match self.kind {
            WatchTriggerKind::Time => {
                ensure!(
                    self.due_at.is_some(),
                    "time watch trigger due_at is required"
                );
            }
            WatchTriggerKind::ChannelMessage => {
                ensure!(
                    !self.channel_adapter_id.trim().is_empty(),
                    "channel message watch trigger channel_adapter_id is required"
                );
                ensure!(
                    !self.external_thread_id.trim().is_empty(),
                    "channel message watch trigger external_thread_id is required"
                );
            }
            WatchTriggerKind::TaskOutcome => {
                ensure!(
                    self.task_id.is_some(),
                    "task outcome watch trigger task_id is required"
                );
            }
            WatchTriggerKind::Manual => {}
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalMemoryLink {
    pub goal_memory_link_id: GoalMemoryLinkId,
    pub goal_id: StewardshipGoalId,
    pub kind: GoalMemoryLinkKind,
    pub source_id: String,
    pub source_description: String,
    pub dedupe_key: String,
    pub confidence: u8,
    pub created_at: OffsetDateTime,
}

impl GoalMemoryLink {
    pub fn new(
        goal_memory_link_id: Uuid,
        goal_id: StewardshipGoalId,
        kind: GoalMemoryLinkKind,
        source_id: impl GoalMemorySourceId,
        source_description: impl Into<String>,
        dedupe_key: impl Into<String>,
        confidence: u8,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            goal_memory_link_id: GoalMemoryLinkId(goal_memory_link_id),
            goal_id,
            kind,
            source_id: source_id.source_string(),
            source_description: source_description.into(),
            dedupe_key: dedupe_key.into(),
            confidence,
            created_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.source_id.trim().is_empty(),
            "goal memory link source id is required"
        );
        ensure!(
            !self.source_description.trim().is_empty(),
            "goal memory link source description is required"
        );
        ensure!(
            !self.dedupe_key.trim().is_empty(),
            "goal memory link dedupe key is required"
        );
        ensure!(
            self.confidence <= 100,
            "goal memory link confidence must be <= 100"
        );
        Ok(())
    }
}

pub trait GoalMemorySourceId {
    fn source_string(self) -> String;
}

impl GoalMemorySourceId for Uuid {
    fn source_string(self) -> String {
        self.to_string()
    }
}

impl GoalMemorySourceId for TaskId {
    fn source_string(self) -> String {
        self.0.to_string()
    }
}

impl GoalMemorySourceId for String {
    fn source_string(self) -> String {
        self
    }
}

impl GoalMemorySourceId for &str {
    fn source_string(self) -> String {
        self.to_owned()
    }
}
