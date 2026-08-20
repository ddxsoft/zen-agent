use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    scheduler::{SchedulerExecutionState, SchedulerFailureClass},
    AutonomyLevel, SessionId, TaskId,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StewardshipGoalId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FollowUpTaskId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WatchTriggerId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GoalMemoryLinkId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ScheduleIntentId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ScheduledAutomationRunId(pub Uuid);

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
pub enum SchedulerGatePolicy {
    Aggressive,
    Normal,
    Throttled,
    Paused,
}

impl SchedulerGatePolicy {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Aggressive => "AGGRESSIVE",
            Self::Normal => "NORMAL",
            Self::Throttled => "THROTTLED",
            Self::Paused => "PAUSED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchedulerGateReason {
    UserDisabled,
    SignedOut,
    HostPressure,
    Unknown,
}

impl SchedulerGateReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::UserDisabled => "USER_DISABLED",
            Self::SignedOut => "SIGNED_OUT",
            Self::HostPressure => "HOST_PRESSURE",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScheduleMissedRunPolicy {
    SkipMissed,
    RunLatestOnly,
    RequireOperatorReview,
}

impl ScheduleMissedRunPolicy {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SkipMissed => "SKIP_MISSED",
            Self::RunLatestOnly => "RUN_LATEST_ONLY",
            Self::RequireOperatorReview => "REQUIRE_OPERATOR_REVIEW",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "SKIP_MISSED" => Ok(Self::SkipMissed),
            "RUN_LATEST_ONLY" => Ok(Self::RunLatestOnly),
            "REQUIRE_OPERATOR_REVIEW" => Ok(Self::RequireOperatorReview),
            other => anyhow::bail!("unknown missed run policy: {other}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScheduleRetryPolicy {
    NoRetry,
    RetryWithBackoff,
    DegradeAfterLimit,
}

impl ScheduleRetryPolicy {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NoRetry => "NO_RETRY",
            Self::RetryWithBackoff => "RETRY_WITH_BACKOFF",
            Self::DegradeAfterLimit => "DEGRADE_AFTER_LIMIT",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "NO_RETRY" => Ok(Self::NoRetry),
            "RETRY_WITH_BACKOFF" => Ok(Self::RetryWithBackoff),
            "DEGRADE_AFTER_LIMIT" => Ok(Self::DegradeAfterLimit),
            other => anyhow::bail!("unknown schedule retry policy: {other}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScheduleRunReasonCode {
    AuthorizationRequired,
    AuthorizationApproved,
    PreviewReady,
    RunDue,
    RunDeduped,
    RunMissed,
    RunGated,
    RetryScheduled,
    RunDegraded,
    RunCompleted,
    RunBlocked,
}

impl ScheduleRunReasonCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AuthorizationRequired => "schedule.authorization.required",
            Self::AuthorizationApproved => "schedule.authorization.approved",
            Self::PreviewReady => "schedule.preview.ready",
            Self::RunDue => "schedule.run.due",
            Self::RunDeduped => "schedule.run.deduped",
            Self::RunMissed => "schedule.run.missed",
            Self::RunGated => "schedule.run.gated",
            Self::RetryScheduled => "schedule.run.retry_scheduled",
            Self::RunDegraded => "schedule.run.degraded",
            Self::RunCompleted => "schedule.run.completed",
            Self::RunBlocked => "schedule.run.blocked",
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
    ScheduleIntent,
    WatchTrigger,
    ScheduledAutomationRun,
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
            Self::ScheduleIntent => "SCHEDULE_INTENT",
            Self::WatchTrigger => "WATCH_TRIGGER",
            Self::ScheduledAutomationRun => "SCHEDULED_AUTOMATION_RUN",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScheduledAutomationRunKind {
    ObserveOnly,
    DraftOnly,
    ApprovalRequired,
    ScopedChannelSend,
    ScopedToolExecution,
}

impl ScheduledAutomationRunKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ObserveOnly => "OBSERVE_ONLY",
            Self::DraftOnly => "DRAFT_ONLY",
            Self::ApprovalRequired => "APPROVAL_REQUIRED",
            Self::ScopedChannelSend => "SCOPED_CHANNEL_SEND",
            Self::ScopedToolExecution => "SCOPED_TOOL_EXECUTION",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScheduledActionState {
    Reserved,
    Started,
    Completed,
    OutcomeUnknown,
}

impl ScheduledActionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reserved => "RESERVED",
            Self::Started => "STARTED",
            Self::Completed => "COMPLETED",
            Self::OutcomeUnknown => "OUTCOME_UNKNOWN",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "RESERVED" => Ok(Self::Reserved),
            "STARTED" => Ok(Self::Started),
            "COMPLETED" => Ok(Self::Completed),
            "OUTCOME_UNKNOWN" => Ok(Self::OutcomeUnknown),
            other => anyhow::bail!("unknown scheduled action state: {other}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledAutomationExecutionRecord {
    pub scheduled_automation_run_id: ScheduledAutomationRunId,
    pub execution_state: SchedulerExecutionState,
    pub action_state: ScheduledActionState,
    pub action_identity: String,
    pub attempt_count: u32,
    pub max_attempts: u32,
    pub next_attempt_at: Option<OffsetDateTime>,
    pub claimed_by: Option<String>,
    pub lease_expires_at: Option<OffsetDateTime>,
    pub last_heartbeat_at: Option<OffsetDateTime>,
    pub fencing_token: u64,
    pub execution_timeout_at: Option<OffsetDateTime>,
    pub last_error_code: Option<String>,
    pub failure_class: Option<SchedulerFailureClass>,
    pub dead_lettered_at: Option<OffsetDateTime>,
    pub recovery_note: Option<String>,
}

impl ScheduledAutomationExecutionRecord {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.action_identity.trim().is_empty(),
            "scheduled action identity is required"
        );
        ensure!(
            self.max_attempts > 0,
            "scheduled automation max attempts must be positive"
        );
        ensure!(
            self.attempt_count <= self.max_attempts,
            "scheduled automation attempt count exceeds max attempts"
        );
        if self.claimed_by.is_some() {
            ensure!(
                self.lease_expires_at.is_some()
                    && self.last_heartbeat_at.is_some()
                    && self.execution_timeout_at.is_some(),
                "claimed scheduled automation requires lease timestamps"
            );
        } else {
            ensure!(
                self.lease_expires_at.is_none()
                    && self.last_heartbeat_at.is_none()
                    && self.execution_timeout_at.is_none(),
                "unclaimed scheduled automation cannot retain lease timestamps"
            );
        }
        ensure!(
            self.action_state != ScheduledActionState::Completed
                || self.execution_state == SchedulerExecutionState::Succeeded,
            "completed scheduled action requires succeeded execution"
        );
        ensure!(
            self.execution_state != SchedulerExecutionState::Succeeded
                || self.action_state == ScheduledActionState::Completed,
            "succeeded scheduled execution requires completed action"
        );
        Ok(())
    }
}

pub fn scheduled_action_identity(
    run_id: &ScheduledAutomationRunId,
    kind: &ScheduledAutomationRunKind,
) -> String {
    format!("scheduled-action:{}:{}", run_id.0, kind.as_str())
}

pub fn scheduled_action_uuid(action_identity: &str, component: &str) -> Uuid {
    Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!("zen-agent:{action_identity}:{component}").as_bytes(),
    )
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScheduledAutomationRunState {
    Pending,
    Observed,
    DraftCreated,
    ApprovalPending,
    DeliveryQueued,
    ToolExecuted,
    Blocked,
    Degraded,
}

impl ScheduledAutomationRunState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Observed => "OBSERVED",
            Self::DraftCreated => "DRAFT_CREATED",
            Self::ApprovalPending => "APPROVAL_PENDING",
            Self::DeliveryQueued => "DELIVERY_QUEUED",
            Self::ToolExecuted => "TOOL_EXECUTED",
            Self::Blocked => "BLOCKED",
            Self::Degraded => "DEGRADED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledAutomationRun {
    pub scheduled_automation_run_id: ScheduledAutomationRunId,
    pub workspace_id: String,
    pub goal_id: StewardshipGoalId,
    pub follow_up_task_id: FollowUpTaskId,
    pub watch_trigger_id: WatchTriggerId,
    pub origin_schedule_intent_id: Option<ScheduleIntentId>,
    pub trigger_run_count: u32,
    pub kind: ScheduledAutomationRunKind,
    pub state: ScheduledAutomationRunState,
    pub dedupe_key: String,
    pub action_summary: String,
    pub autonomy_level: String,
    pub autonomy_decision_kind: String,
    pub scheduler_gate_policy: String,
    pub scheduler_gate_reason: String,
    pub prompt_guard_verdict: String,
    pub approval_request_id: Option<String>,
    pub delivery_attempt_id: Option<String>,
    pub tool_call_id: Option<String>,
    pub draft_task_id: Option<String>,
    pub audit_event_id: Option<String>,
    pub blocked_reason: String,
    pub degraded_reason: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ScheduledAutomationRun {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "scheduled automation run workspace id is required"
        );
        ensure!(
            self.trigger_run_count > 0,
            "scheduled automation run trigger run count must be greater than zero"
        );
        ensure!(
            !self.dedupe_key.trim().is_empty(),
            "scheduled automation run dedupe key is required"
        );
        ensure!(
            !self.action_summary.trim().is_empty(),
            "scheduled automation run action summary is required"
        );
        if self.state == ScheduledAutomationRunState::Blocked {
            ensure!(
                !self.blocked_reason.trim().is_empty(),
                "blocked scheduled automation run requires blocked reason"
            );
        }
        if self.state == ScheduledAutomationRunState::Degraded {
            ensure!(
                !self.degraded_reason.trim().is_empty(),
                "degraded scheduled automation run requires degraded reason"
            );
        }
        if self.state == ScheduledAutomationRunState::DeliveryQueued {
            ensure!(
                self.delivery_attempt_id
                    .as_deref()
                    .is_some_and(|value| !value.trim().is_empty()),
                "delivery queued scheduled automation run requires delivery attempt id"
            );
        }
        if self.state == ScheduledAutomationRunState::ToolExecuted {
            ensure!(
                self.tool_call_id
                    .as_deref()
                    .is_some_and(|value| !value.trim().is_empty()),
                "tool executed scheduled automation run requires tool call id"
            );
        }
        if self.state == ScheduledAutomationRunState::DraftCreated {
            ensure!(
                self.draft_task_id
                    .as_deref()
                    .is_some_and(|value| !value.trim().is_empty()),
                "draft created scheduled automation run requires draft task id"
            );
        }
        if self.state == ScheduledAutomationRunState::ApprovalPending {
            ensure!(
                self.approval_request_id
                    .as_deref()
                    .is_some_and(|value| !value.trim().is_empty()),
                "approval pending scheduled automation run requires approval request id"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScheduleIntentState {
    PendingReview,
    ReviewNeeded,
    ClarificationNeeded,
    Approved,
    Canceled,
    Blocked,
}

impl ScheduleIntentState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PendingReview => "PENDING_REVIEW",
            Self::ReviewNeeded => "REVIEW_NEEDED",
            Self::ClarificationNeeded => "CLARIFICATION_NEEDED",
            Self::Approved => "APPROVED",
            Self::Canceled => "CANCELED",
            Self::Blocked => "BLOCKED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScheduleIntentReviewState {
    PendingReview,
    Approved,
    Rejected,
}

impl ScheduleIntentReviewState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PendingReview => "PENDING_REVIEW",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScheduleIntentTargetAction {
    DraftReport,
    DraftFollowUp,
    ObserveOnly,
    ToolAudit,
}

impl ScheduleIntentTargetAction {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DraftReport => "DRAFT_REPORT",
            Self::DraftFollowUp => "DRAFT_FOLLOW_UP",
            Self::ObserveOnly => "OBSERVE_ONLY",
            Self::ToolAudit => "TOOL_AUDIT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScheduleIntentRecurrence {
    Daily {
        hour: u8,
        minute: u8,
    },
    Weekly {
        weekday: u8,
        hour: u8,
        minute: u8,
    },
    Monthly {
        day_of_month: u8,
        hour: u8,
        minute: u8,
    },
    Cron {
        expression: String,
    },
}

impl ScheduleIntentRecurrence {
    pub fn summary(&self) -> String {
        match self {
            Self::Daily { hour, minute } => format!("DAILY {hour:02}:{minute:02}"),
            Self::Weekly {
                weekday,
                hour,
                minute,
            } => format!("WEEKLY {weekday} {hour:02}:{minute:02}"),
            Self::Monthly {
                day_of_month,
                hour,
                minute,
            } => format!("MONTHLY {day_of_month} {hour:02}:{minute:02}"),
            Self::Cron { expression } => format!("CRON {}", expression.trim()),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Daily { .. } => "DAILY",
            Self::Weekly { .. } => "WEEKLY",
            Self::Monthly { .. } => "MONTHLY",
            Self::Cron { .. } => "CRON",
        }
    }

    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Daily { hour, minute } => validate_time_parts(*hour, *minute),
            Self::Weekly {
                weekday,
                hour,
                minute,
            } => {
                ensure!((1..=7).contains(weekday), "schedule weekday must be 1..=7");
                validate_time_parts(*hour, *minute)
            }
            Self::Monthly {
                day_of_month,
                hour,
                minute,
            } => {
                ensure!(
                    (1..=31).contains(day_of_month),
                    "schedule day_of_month must be 1..=31"
                );
                validate_time_parts(*hour, *minute)
            }
            Self::Cron { expression } => crate::validate_five_field_cron(expression),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleIntent {
    pub schedule_intent_id: ScheduleIntentId,
    pub workspace_id: String,
    pub goal_id: Option<StewardshipGoalId>,
    pub goal_proposal: String,
    pub action_summary: String,
    pub recurrence: ScheduleIntentRecurrence,
    pub timezone: String,
    pub next_due_at: OffsetDateTime,
    pub target_action: ScheduleIntentTargetAction,
    pub target_channel_id: Option<String>,
    pub allowed_tools: Vec<String>,
    pub required_autonomy_level: AutonomyLevel,
    pub missed_run_policy: ScheduleMissedRunPolicy,
    pub retry_policy: ScheduleRetryPolicy,
    pub source_text: String,
    pub prompt_guard_verdict: String,
    pub state: ScheduleIntentState,
    pub review_state: ScheduleIntentReviewState,
    pub review_note: String,
    pub blocked_reason: String,
    pub cancel_reason: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ScheduleIntent {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        schedule_intent_id: ScheduleIntentId,
        workspace_id: impl Into<String>,
        goal_id: Option<StewardshipGoalId>,
        goal_proposal: impl Into<String>,
        action_summary: impl Into<String>,
        recurrence: ScheduleIntentRecurrence,
        timezone: impl Into<String>,
        next_due_at: OffsetDateTime,
        target_action: ScheduleIntentTargetAction,
        target_channel_id: Option<String>,
        allowed_tools: Vec<String>,
        required_autonomy_level: AutonomyLevel,
        source_text: impl Into<String>,
        prompt_guard_verdict: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            schedule_intent_id,
            workspace_id: workspace_id.into(),
            goal_id,
            goal_proposal: goal_proposal.into(),
            action_summary: action_summary.into(),
            recurrence,
            timezone: timezone.into(),
            next_due_at,
            target_action,
            target_channel_id,
            allowed_tools,
            required_autonomy_level,
            missed_run_policy: ScheduleMissedRunPolicy::RunLatestOnly,
            retry_policy: ScheduleRetryPolicy::DegradeAfterLimit,
            source_text: source_text.into(),
            prompt_guard_verdict: prompt_guard_verdict.into(),
            state: ScheduleIntentState::PendingReview,
            review_state: ScheduleIntentReviewState::PendingReview,
            review_note: String::new(),
            blocked_reason: String::new(),
            cancel_reason: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "schedule intent workspace id is required"
        );
        ensure!(
            self.goal_id.is_some() ^ !self.goal_proposal.trim().is_empty(),
            "schedule intent requires exactly one of goal_id or goal_proposal"
        );
        ensure!(
            !self.action_summary.trim().is_empty(),
            "schedule intent action summary is required"
        );
        self.recurrence.validate()?;
        ensure!(
            valid_schedule_timezone(&self.timezone),
            "schedule intent timezone is unsupported"
        );
        ensure!(
            self.next_due_at > self.created_at,
            "schedule intent next_due_at must be after created_at"
        );
        ensure!(
            self.allowed_tools
                .iter()
                .all(|tool| !tool.trim().is_empty()),
            "schedule intent allowed tools must not contain empty names"
        );
        ensure!(
            !self.source_text.trim().is_empty(),
            "schedule intent source text is required"
        );
        ensure!(
            !self.prompt_guard_verdict.trim().is_empty(),
            "schedule intent prompt guard verdict is required"
        );
        if self.state == ScheduleIntentState::Blocked {
            ensure!(
                !self.blocked_reason.trim().is_empty(),
                "blocked schedule intent requires blocked reason"
            );
        }
        if self.state == ScheduleIntentState::Canceled {
            ensure!(
                !self.cancel_reason.trim().is_empty(),
                "canceled schedule intent requires cancel reason"
            );
        }
        if self.state == ScheduleIntentState::Approved {
            ensure!(
                self.review_state == ScheduleIntentReviewState::Approved,
                "approved schedule intent requires approved review state"
            );
        }
        Ok(())
    }

    pub fn block(&mut self, reason: impl Into<String>, now: OffsetDateTime) {
        self.state = ScheduleIntentState::Blocked;
        self.blocked_reason = reason.into();
        self.updated_at = now;
    }

    pub fn cancel(&mut self, reason: impl Into<String>, now: OffsetDateTime) {
        self.state = ScheduleIntentState::Canceled;
        self.cancel_reason = reason.into();
        self.updated_at = now;
    }

    pub fn approve(&mut self, note: impl Into<String>, now: OffsetDateTime) {
        self.state = ScheduleIntentState::Approved;
        self.review_state = ScheduleIntentReviewState::Approved;
        self.review_note = note.into();
        self.updated_at = now;
    }

    pub fn reject(&mut self, note: impl Into<String>, now: OffsetDateTime) {
        self.state = ScheduleIntentState::ReviewNeeded;
        self.review_state = ScheduleIntentReviewState::Rejected;
        self.review_note = note.into();
        self.updated_at = now;
    }

    pub fn require_review(&mut self, note: impl Into<String>, now: OffsetDateTime) {
        self.state = ScheduleIntentState::ReviewNeeded;
        self.review_note = note.into();
        self.updated_at = now;
    }

    pub fn require_clarification(&mut self, note: impl Into<String>, now: OffsetDateTime) {
        self.state = ScheduleIntentState::ClarificationNeeded;
        self.review_note = note.into();
        self.updated_at = now;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleAuthorizationSnapshot {
    pub schedule_intent_id: ScheduleIntentId,
    pub watch_trigger_id: Option<WatchTriggerId>,
    pub workspace_id: String,
    pub goal_id: Option<StewardshipGoalId>,
    pub action_summary: String,
    pub recurrence_summary: String,
    pub timezone: String,
    pub target_action: ScheduleIntentTargetAction,
    pub target_channel_id: Option<String>,
    pub allowed_tools: Vec<String>,
    pub required_autonomy_level: String,
    pub scheduler_gate_policy: SchedulerGatePolicy,
    pub missed_run_policy: ScheduleMissedRunPolicy,
    pub retry_policy: ScheduleRetryPolicy,
    pub operator_reason: String,
    pub approved_by: String,
    pub approved_at: Option<OffsetDateTime>,
    pub redaction_marker: String,
}

impl ScheduleAuthorizationSnapshot {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "schedule authorization workspace id is required"
        );
        ensure!(
            !self.action_summary.trim().is_empty(),
            "schedule authorization action summary is required"
        );
        ensure!(
            !self.recurrence_summary.trim().is_empty(),
            "schedule authorization recurrence summary is required"
        );
        ensure!(
            valid_schedule_timezone(&self.timezone),
            "schedule authorization timezone is unsupported"
        );
        ensure!(
            self.allowed_tools
                .iter()
                .all(|tool| !tool.trim().is_empty()),
            "schedule authorization allowed tools must not contain empty names"
        );
        ensure!(
            !self.required_autonomy_level.trim().is_empty(),
            "schedule authorization required autonomy level is required"
        );
        ensure!(
            !self.operator_reason.trim().is_empty(),
            "schedule authorization operator reason is required"
        );
        ensure!(
            !self.approved_by.trim().is_empty(),
            "schedule authorization approved_by is required"
        );
        ensure!(
            self.approved_at.is_some(),
            "schedule authorization approved_at is required"
        );
        ensure!(
            !self.redaction_marker.trim().is_empty(),
            "schedule authorization redaction marker is required"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleRunPreview {
    pub schedule_intent_id: ScheduleIntentId,
    pub watch_trigger_id: Option<WatchTriggerId>,
    pub workspace_id: String,
    pub goal_id: Option<StewardshipGoalId>,
    pub action_summary: String,
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: OffsetDateTime,
    pub upcoming_due_at: Vec<OffsetDateTime>,
    pub scheduler_gate_policy: SchedulerGatePolicy,
    pub scheduler_gate_reason: Option<SchedulerGateReason>,
    pub missed_run_policy: ScheduleMissedRunPolicy,
    pub missed_run_outcome: String,
    pub retry_policy: ScheduleRetryPolicy,
    pub retry_posture: String,
    pub reason_code: ScheduleRunReasonCode,
    pub blocked_reason: String,
    pub degraded_reason: String,
    pub side_effects: String,
    pub redaction_marker: String,
}

impl ScheduleRunPreview {
    pub fn validate(&self, now: OffsetDateTime) -> Result<()> {
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "schedule run preview workspace id is required"
        );
        ensure!(
            !self.action_summary.trim().is_empty(),
            "schedule run preview action summary is required"
        );
        ensure!(
            !self.recurrence_summary.trim().is_empty(),
            "schedule run preview recurrence summary is required"
        );
        ensure!(
            valid_schedule_timezone(&self.timezone),
            "schedule run preview timezone is unsupported"
        );
        ensure!(
            self.next_due_at > now,
            "schedule run preview next_due_at must be after now"
        );
        ensure!(
            !self.missed_run_outcome.trim().is_empty(),
            "schedule run preview missed run outcome is required"
        );
        ensure!(
            !self.retry_posture.trim().is_empty(),
            "schedule run preview retry posture is required"
        );
        ensure!(
            self.side_effects == "none",
            "schedule run preview side effects must be none"
        );
        ensure!(
            !self.redaction_marker.trim().is_empty(),
            "schedule run preview redaction marker is required"
        );
        Ok(())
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
    pub origin_schedule_intent_id: Option<ScheduleIntentId>,
    pub recurrence: Option<ScheduleIntentRecurrence>,
    pub timezone: String,
    pub next_due_at: Option<OffsetDateTime>,
    pub last_fired_at: Option<OffsetDateTime>,
    pub run_count: u32,
    pub failure_count: u32,
    pub scheduler_gate_policy: SchedulerGatePolicy,
    pub scheduler_gate_reason: Option<SchedulerGateReason>,
    pub pause_reason: String,
    pub degraded_reason: String,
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
            origin_schedule_intent_id: None,
            recurrence: None,
            timezone: String::new(),
            next_due_at: None,
            last_fired_at: None,
            run_count: 0,
            failure_count: 0,
            scheduler_gate_policy: SchedulerGatePolicy::Normal,
            scheduler_gate_reason: None,
            pause_reason: String::new(),
            degraded_reason: String::new(),
            channel_adapter_id: String::new(),
            external_thread_id: String::new(),
            task_id: None,
            fire_reason: String::new(),
            cancel_reason: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn recurring_time_due(
        watch_trigger_id: Uuid,
        goal_id: StewardshipGoalId,
        follow_up_task_id: FollowUpTaskId,
        origin_schedule_intent_id: ScheduleIntentId,
        recurrence: ScheduleIntentRecurrence,
        timezone: impl Into<String>,
        next_due_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            watch_trigger_id: WatchTriggerId(watch_trigger_id),
            goal_id,
            follow_up_task_id,
            kind: WatchTriggerKind::Time,
            state: WatchTriggerState::Active,
            due_at: Some(next_due_at),
            origin_schedule_intent_id: Some(origin_schedule_intent_id),
            recurrence: Some(recurrence),
            timezone: timezone.into(),
            next_due_at: Some(next_due_at),
            last_fired_at: None,
            run_count: 0,
            failure_count: 0,
            scheduler_gate_policy: SchedulerGatePolicy::Normal,
            scheduler_gate_reason: None,
            pause_reason: String::new(),
            degraded_reason: String::new(),
            channel_adapter_id: String::new(),
            external_thread_id: String::new(),
            task_id: None,
            fire_reason: String::new(),
            cancel_reason: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn is_recurring(&self) -> bool {
        self.recurrence.is_some()
    }

    pub fn fire(&mut self, reason: impl Into<String>, now: OffsetDateTime) {
        self.state = WatchTriggerState::Fired;
        self.fire_reason = reason.into();
        self.updated_at = now;
    }

    pub fn mark_recurring_fired(
        &mut self,
        reason: impl Into<String>,
        next_due_at: OffsetDateTime,
        now: OffsetDateTime,
    ) {
        self.state = WatchTriggerState::Active;
        self.fire_reason = reason.into();
        self.last_fired_at = Some(now);
        self.run_count = self.run_count.saturating_add(1);
        self.due_at = Some(next_due_at);
        self.next_due_at = Some(next_due_at);
        self.scheduler_gate_policy = SchedulerGatePolicy::Normal;
        self.scheduler_gate_reason = None;
        self.updated_at = now;
    }

    pub fn mark_gate_delayed(
        &mut self,
        policy: SchedulerGatePolicy,
        reason: SchedulerGateReason,
        degraded_reason: impl Into<String>,
        now: OffsetDateTime,
    ) {
        self.scheduler_gate_policy = policy;
        self.scheduler_gate_reason = Some(reason);
        self.degraded_reason = degraded_reason.into();
        self.updated_at = now;
    }

    pub fn pause(&mut self, reason: impl Into<String>, now: OffsetDateTime) {
        self.scheduler_gate_policy = SchedulerGatePolicy::Paused;
        self.scheduler_gate_reason = Some(SchedulerGateReason::UserDisabled);
        self.pause_reason = reason.into();
        self.updated_at = now;
    }

    pub fn resume(&mut self, now: OffsetDateTime) {
        self.scheduler_gate_policy = SchedulerGatePolicy::Normal;
        self.scheduler_gate_reason = None;
        self.pause_reason.clear();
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
        if self.is_recurring() {
            ensure!(
                self.kind == WatchTriggerKind::Time,
                "recurring watch trigger must be a TIME trigger"
            );
            ensure!(
                self.origin_schedule_intent_id.is_some(),
                "recurring watch trigger origin schedule intent is required"
            );
            ensure!(
                self.due_at.is_some(),
                "recurring watch trigger due_at is required"
            );
            ensure!(
                self.next_due_at.is_some(),
                "recurring watch trigger next_due_at is required"
            );
            ensure!(
                !self.timezone.trim().is_empty(),
                "recurring watch trigger timezone is required"
            );
            if self.state == WatchTriggerState::Fired {
                anyhow::bail!("recurring watch trigger must remain ACTIVE after firing");
            }
        }
        if self.scheduler_gate_policy == SchedulerGatePolicy::Paused {
            ensure!(
                self.scheduler_gate_reason.is_some() || !self.pause_reason.trim().is_empty(),
                "paused recurring trigger requires gate reason or pause reason"
            );
        }
        if self.scheduler_gate_policy == SchedulerGatePolicy::Throttled {
            ensure!(
                self.scheduler_gate_reason.is_some(),
                "throttled recurring trigger requires gate reason"
            );
        }
        if self.state == WatchTriggerState::Canceled {
            ensure!(
                !self.cancel_reason.trim().is_empty(),
                "canceled watch trigger cancel_reason is required"
            );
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
    #[allow(clippy::too_many_arguments)]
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

fn validate_time_parts(hour: u8, minute: u8) -> Result<()> {
    ensure!(hour <= 23, "schedule hour must be <= 23");
    ensure!(minute <= 59, "schedule minute must be <= 59");
    Ok(())
}

fn valid_schedule_timezone(value: &str) -> bool {
    crate::validate_schedule_timezone(value).is_ok()
}
