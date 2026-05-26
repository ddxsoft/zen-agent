use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::session::SessionId;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TaskId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TaskGraphEdgeId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskRelationshipKind {
    Root,
    DelegatedSubtask,
    FollowUp,
    Recovery,
}

impl TaskRelationshipKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::DelegatedSubtask => "delegated_subtask",
            Self::FollowUp => "follow_up",
            Self::Recovery => "recovery",
        }
    }

    pub fn parse(value: &str) -> anyhow::Result<Self> {
        match value {
            "root" => Ok(Self::Root),
            "delegated_subtask" => Ok(Self::DelegatedSubtask),
            "follow_up" => Ok(Self::FollowUp),
            "recovery" => Ok(Self::Recovery),
            other => Err(anyhow::anyhow!("unknown task relationship kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskGraphPropagationPolicy {
    NoAutoCancel,
    CancelChildrenOnParentCancel,
    BlockParentOnRequiredChildFailure,
    ContinueParentWithChildFailureEvidence,
}

impl TaskGraphPropagationPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoAutoCancel => "no_auto_cancel",
            Self::CancelChildrenOnParentCancel => "cancel_children_on_parent_cancel",
            Self::BlockParentOnRequiredChildFailure => "block_parent_on_required_child_failure",
            Self::ContinueParentWithChildFailureEvidence => {
                "continue_parent_with_child_failure_evidence"
            }
        }
    }

    pub fn parse(value: &str) -> anyhow::Result<Self> {
        match value {
            "no_auto_cancel" => Ok(Self::NoAutoCancel),
            "cancel_children_on_parent_cancel" => Ok(Self::CancelChildrenOnParentCancel),
            "block_parent_on_required_child_failure" => {
                Ok(Self::BlockParentOnRequiredChildFailure)
            }
            "continue_parent_with_child_failure_evidence" => {
                Ok(Self::ContinueParentWithChildFailureEvidence)
            }
            other => Err(anyhow::anyhow!(
                "unknown task graph propagation policy: {other}"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskGraphReasonCode {
    DelegationCreated,
    DelegationBlocked,
    ChildCompleted,
    ChildFailed,
    ChildCanceled,
    ParentBlocked,
    ParentResumed,
}

impl TaskGraphReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DelegationCreated => "task_graph.delegation.created",
            Self::DelegationBlocked => "task_graph.delegation.blocked",
            Self::ChildCompleted => "task_graph.child.completed",
            Self::ChildFailed => "task_graph.child.failed",
            Self::ChildCanceled => "task_graph.child.canceled",
            Self::ParentBlocked => "task_graph.parent.blocked",
            Self::ParentResumed => "task_graph.parent.resumed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegatedTaskScope {
    pub workspace_id: String,
    pub session_id: SessionId,
    pub goal: String,
    pub input_summary: String,
    pub allowed_toolsets: Vec<String>,
    pub denied_toolsets: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub sandbox_capabilities: Vec<String>,
    pub budget_cap_units: u32,
    pub approval_posture: String,
    pub skill_attachment_policy: String,
    pub memory_context_policy: String,
    pub operator_reason: String,
    pub redaction_marker: String,
}

impl DelegatedTaskScope {
    pub fn validate(&self) -> anyhow::Result<()> {
        if self.workspace_id.trim().is_empty() {
            return Err(anyhow::anyhow!("delegated task workspace_id is required"));
        }
        if self.goal.trim().is_empty() {
            return Err(anyhow::anyhow!("delegated task goal is required"));
        }
        if self.input_summary.trim().is_empty() {
            return Err(anyhow::anyhow!("delegated task input_summary is required"));
        }
        if self.budget_cap_units == 0 {
            return Err(anyhow::anyhow!(
                "delegated task budget_cap_units must be positive"
            ));
        }
        if self.approval_posture.trim().is_empty() {
            return Err(anyhow::anyhow!("delegated task approval_posture is required"));
        }
        if self.operator_reason.trim().is_empty() {
            return Err(anyhow::anyhow!("delegated task operator_reason is required"));
        }
        if self.redaction_marker.trim().is_empty() {
            return Err(anyhow::anyhow!("delegated task redaction_marker is required"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskGraphEdge {
    pub edge_id: TaskGraphEdgeId,
    pub parent_task_id: TaskId,
    pub child_task_id: TaskId,
    pub relationship_kind: TaskRelationshipKind,
    pub propagation_policy: TaskGraphPropagationPolicy,
    pub scope: DelegatedTaskScope,
    pub created_at: OffsetDateTime,
}

impl TaskGraphEdge {
    pub fn new(
        edge_id: TaskGraphEdgeId,
        parent_task_id: TaskId,
        child_task_id: TaskId,
        relationship_kind: TaskRelationshipKind,
        propagation_policy: TaskGraphPropagationPolicy,
        scope: DelegatedTaskScope,
        created_at: OffsetDateTime,
    ) -> anyhow::Result<Self> {
        if parent_task_id == child_task_id {
            return Err(anyhow::anyhow!("child task must differ from parent task"));
        }
        scope.validate()?;
        Ok(Self {
            edge_id,
            parent_task_id,
            child_task_id,
            relationship_kind,
            propagation_policy,
            scope,
            created_at,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskLifecycleState {
    Queued,
    Planned,
    Executing,
    WaitingTool,
    WaitingApproval,
    Completed,
    Failed,
    Canceled,
}

impl TaskLifecycleState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Planned => "PLANNED",
            Self::Executing => "EXECUTING",
            Self::WaitingTool => "WAITING_TOOL",
            Self::WaitingApproval => "WAITING_APPROVAL",
            Self::Completed => "COMPLETED",
            Self::Failed => "FAILED",
            Self::Canceled => "CANCELED",
        }
    }

    pub fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Queued, Self::Planned)
                | (Self::Queued, Self::Canceled)
                | (Self::Planned, Self::Executing)
                | (Self::Planned, Self::Canceled)
                | (Self::Planned, Self::Failed)
                | (Self::Executing, Self::WaitingTool)
                | (Self::Executing, Self::WaitingApproval)
                | (Self::Executing, Self::Completed)
                | (Self::Executing, Self::Failed)
                | (Self::Executing, Self::Canceled)
                | (Self::WaitingTool, Self::Executing)
                | (Self::WaitingTool, Self::Failed)
                | (Self::WaitingTool, Self::Canceled)
                | (Self::WaitingApproval, Self::Planned)
                | (Self::WaitingApproval, Self::Executing)
                | (Self::WaitingApproval, Self::Failed)
                | (Self::WaitingApproval, Self::Canceled)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRecord {
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub input_text: String,
    pub lifecycle_state: TaskLifecycleState,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}
