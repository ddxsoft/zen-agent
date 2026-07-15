use anyhow::Result;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use zen_agent_domain::{
    FollowUpTask, GoalMemoryLink, ScheduleIntent, ScheduleRunPreview, ScheduledAutomationRun,
    StewardshipGoal, WatchTrigger,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StewardshipGoalSnapshot {
    pub goal_id: String,
    pub workspace_id: String,
    pub title: String,
    pub success_criteria: String,
    pub stewardship_scope: String,
    pub state: String,
    pub close_reason: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUpTaskSnapshot {
    pub follow_up_task_id: String,
    pub goal_id: String,
    pub session_id: String,
    pub action_summary: String,
    pub state: String,
    pub ready_reason: String,
    pub cancel_reason: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchTriggerSnapshot {
    pub watch_trigger_id: String,
    pub goal_id: String,
    pub follow_up_task_id: String,
    pub kind: String,
    pub state: String,
    pub due_at: Option<String>,
    pub origin_schedule_intent_id: Option<String>,
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: Option<String>,
    pub last_fired_at: Option<String>,
    pub run_count: u32,
    pub failure_count: u32,
    pub scheduler_gate_policy: String,
    pub scheduler_gate_reason: Option<String>,
    pub pause_reason: String,
    pub degraded_reason: String,
    pub channel_adapter_id: String,
    pub external_thread_id: String,
    pub task_id: Option<String>,
    pub fire_reason: String,
    pub cancel_reason: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalMemoryLinkSnapshot {
    pub goal_memory_link_id: String,
    pub goal_id: String,
    pub kind: String,
    pub source_id: String,
    pub source_description: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledAutomationRunSnapshot {
    pub scheduled_automation_run_id: String,
    pub workspace_id: String,
    pub goal_id: String,
    pub follow_up_task_id: String,
    pub watch_trigger_id: String,
    pub origin_schedule_intent_id: String,
    pub trigger_run_count: u32,
    pub kind: String,
    pub state: String,
    pub dedupe_key: String,
    pub action_summary: String,
    pub autonomy_level: String,
    pub autonomy_decision_kind: String,
    pub scheduler_gate_policy: String,
    pub scheduler_gate_reason: String,
    pub prompt_guard_verdict: String,
    pub approval_request_id: String,
    pub delivery_attempt_id: String,
    pub tool_call_id: String,
    pub draft_task_id: String,
    pub audit_event_id: String,
    pub blocked_reason: String,
    pub degraded_reason: String,
    pub graph_evidence_pointer: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AggregatedDiagnosticsSnapshot {
    pub scope_kind: String,
    pub session_id: Option<String>,
    pub goal_id: Option<String>,
    pub channel_adapter_id: Option<String>,
    pub active_goal_id: Option<String>,
    pub latest_task_id: Option<String>,
    pub latest_channel_adapter_id: Option<String>,
    pub latest_channel_thread_id: Option<String>,
    pub latest_channel_message_id: Option<String>,
    pub latest_channel_delivery_state: Option<String>,
    pub latest_autonomy_decision_kind: Option<String>,
    pub latest_draft_status: Option<String>,
    pub latest_draft_task_id: Option<String>,
    pub follow_up_count: u32,
    pub ready_follow_up_count: u32,
    pub watch_trigger_count: u32,
    pub goal_memory_link_count: u32,
    pub memory_evidence_chunk_count: u32,
    pub memory_evidence_pending_review_count: u32,
    pub latest_memory_evidence_chunk_id: Option<String>,
    pub latest_memory_evidence_source_kind: Option<String>,
    pub latest_memory_evidence_lifecycle_state: Option<String>,
    pub memory_evidence_degraded_reason: Option<String>,
    pub learning_intent_count: u32,
    pub pending_learning_intent_count: u32,
    pub latest_learning_intent_kind: Option<String>,
    pub latest_learning_intent_state: Option<String>,
    pub latest_learning_route_target: Option<String>,
    pub learning_degraded_reason: Option<String>,
    pub latest_prompt_guard_verdict: Option<String>,
    pub latest_prompt_guard_reason_code: Option<String>,
    pub latest_tool_compaction_rule_id: Option<String>,
    pub latest_tool_compaction_original_bytes: Option<u32>,
    pub latest_tool_compaction_compacted_bytes: Option<u32>,
    pub latest_tool_compaction_reason: Option<String>,
    pub tool_compaction_degraded_reason: Option<String>,
    pub tool_registered_count: u32,
    pub tool_visible_count: u32,
    pub tool_conflict_count: u32,
    pub toolsets: Vec<String>,
    pub schedule_intent_count: u32,
    pub pending_schedule_intent_count: u32,
    pub latest_schedule_intent_id: Option<String>,
    pub latest_schedule_intent_state: Option<String>,
    pub latest_schedule_next_due_at: Option<String>,
    pub schedule_intent_degraded_reason: Option<String>,
    pub recurring_trigger_count: u32,
    pub due_recurring_trigger_count: u32,
    pub latest_recurring_trigger_id: Option<String>,
    pub latest_recurring_next_due_at: Option<String>,
    pub latest_recurring_last_fired_at: Option<String>,
    pub latest_scheduler_gate_policy: Option<String>,
    pub latest_scheduler_gate_reason: Option<String>,
    pub recurring_trigger_degraded_reason: Option<String>,
    pub scheduled_automation_run_count: u32,
    pub latest_scheduled_automation_run_id: Option<String>,
    pub latest_scheduled_automation_state: Option<String>,
    pub latest_scheduled_automation_kind: Option<String>,
    pub latest_scheduled_automation_autonomy_decision_kind: Option<String>,
    pub latest_scheduled_automation_delivery_attempt_id: Option<String>,
    pub latest_scheduled_automation_tool_call_id: Option<String>,
    pub latest_scheduled_automation_approval_request_id: Option<String>,
    pub scheduled_automation_degraded_reason: Option<String>,
    pub degraded_sections: Vec<String>,
    pub goal_memory_links: Vec<GoalMemoryLinkSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUpSchedulerTickResult {
    pub fired_trigger_count: usize,
    pub ready_follow_up_count: usize,
    pub rescheduled_trigger_count: usize,
    pub skipped_trigger_count: usize,
    pub gated_trigger_count: usize,
    pub degraded_trigger_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledAutomationTickResult {
    pub inspected_count: usize,
    pub observed_count: usize,
    pub draft_created_count: usize,
    pub approval_created_count: usize,
    pub delivery_queued_count: usize,
    pub tool_executed_count: usize,
    pub blocked_count: usize,
    pub degraded_count: usize,
    pub deduped_count: usize,
    pub missed_count: usize,
    pub claimed_count: usize,
    pub retry_scheduled_count: usize,
    pub dead_lettered_count: usize,
    pub recovery_required_count: usize,
    pub reconciled_count: usize,
    pub stale_fence_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleRunPreviewSnapshot {
    pub schedule_intent_id: String,
    pub watch_trigger_id: Option<String>,
    pub workspace_id: String,
    pub goal_id: String,
    pub action_summary: String,
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: String,
    pub upcoming_due_at: Vec<String>,
    pub scheduler_gate_policy: String,
    pub scheduler_gate_reason: Option<String>,
    pub missed_run_policy: String,
    pub missed_run_outcome: String,
    pub retry_policy: String,
    pub retry_posture: String,
    pub reason_code: String,
    pub blocked_reason: String,
    pub degraded_reason: String,
    pub side_effects: String,
    pub redaction_marker: String,
}

impl ScheduledAutomationTickResult {
    pub fn empty(inspected_count: usize) -> Self {
        Self {
            inspected_count,
            observed_count: 0,
            draft_created_count: 0,
            approval_created_count: 0,
            delivery_queued_count: 0,
            tool_executed_count: 0,
            blocked_count: 0,
            degraded_count: 0,
            deduped_count: 0,
            missed_count: 0,
            claimed_count: 0,
            retry_scheduled_count: 0,
            dead_lettered_count: 0,
            recovery_required_count: 0,
            reconciled_count: 0,
            stale_fence_count: 0,
        }
    }

    pub fn from_runs(inspected_count: usize, runs: &[ScheduledAutomationRun]) -> Self {
        let mut result = Self::empty(inspected_count);
        for run in runs {
            match run.state {
                zen_agent_domain::ScheduledAutomationRunState::Observed => {
                    result.observed_count += 1
                }
                zen_agent_domain::ScheduledAutomationRunState::DraftCreated => {
                    result.draft_created_count += 1
                }
                zen_agent_domain::ScheduledAutomationRunState::ApprovalPending => {
                    result.approval_created_count += 1;
                }
                zen_agent_domain::ScheduledAutomationRunState::DeliveryQueued => {
                    result.delivery_queued_count += 1
                }
                zen_agent_domain::ScheduledAutomationRunState::ToolExecuted => {
                    result.tool_executed_count += 1
                }
                zen_agent_domain::ScheduledAutomationRunState::Blocked => result.blocked_count += 1,
                zen_agent_domain::ScheduledAutomationRunState::Degraded => {
                    result.degraded_count += 1
                }
                zen_agent_domain::ScheduledAutomationRunState::Pending => {}
            }
        }
        result
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftFollowUpResumeSnapshot {
    pub follow_up_task_id: String,
    pub goal_id: String,
    pub source_session_id: String,
    pub draft_task_id: String,
    pub status: String,
    pub autonomy_decision_kind: String,
    pub blocked_reason: String,
    pub delegation_scope_id: String,
    pub channel_adapter_id: String,
    pub external_thread_id: String,
    pub source_channel_message_id: String,
    pub trigger_evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleIntentSnapshot {
    pub schedule_intent_id: String,
    pub workspace_id: String,
    pub goal_id: String,
    pub goal_proposal: String,
    pub action_summary: String,
    pub recurrence_kind: String,
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: String,
    pub target_action: String,
    pub target_channel_id: String,
    pub allowed_tools: Vec<String>,
    pub required_autonomy_level: String,
    pub source_text: String,
    pub prompt_guard_verdict: String,
    pub state: String,
    pub review_state: String,
    pub review_note: String,
    pub blocked_reason: String,
    pub cancel_reason: String,
    pub watch_trigger_created: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedScheduleIntent {
    pub recurrence: zen_agent_domain::ScheduleIntentRecurrence,
    pub recurrence_kind: String,
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: OffsetDateTime,
    pub action_summary: String,
    pub state: String,
    pub review_note: String,
    pub ambiguous_reason: String,
}

pub(crate) fn build_schedule_intent_snapshot(
    intent: ScheduleIntent,
) -> Result<ScheduleIntentSnapshot> {
    build_schedule_intent_snapshot_with_trigger_state(intent, false)
}

pub(crate) fn build_schedule_intent_snapshot_with_trigger_state(
    intent: ScheduleIntent,
    watch_trigger_created: bool,
) -> Result<ScheduleIntentSnapshot> {
    Ok(ScheduleIntentSnapshot {
        schedule_intent_id: intent.schedule_intent_id.0.to_string(),
        workspace_id: intent.workspace_id,
        goal_id: intent
            .goal_id
            .map(|goal_id| goal_id.0.to_string())
            .unwrap_or_default(),
        goal_proposal: intent.goal_proposal,
        action_summary: intent.action_summary,
        recurrence_kind: intent.recurrence.kind().to_owned(),
        recurrence_summary: intent.recurrence.summary(),
        timezone: intent.timezone,
        next_due_at: format_rfc3339(intent.next_due_at)?,
        target_action: intent.target_action.as_str().to_owned(),
        target_channel_id: intent.target_channel_id.unwrap_or_default(),
        allowed_tools: intent.allowed_tools,
        required_autonomy_level: intent.required_autonomy_level.as_str().to_owned(),
        source_text: intent.source_text,
        prompt_guard_verdict: intent.prompt_guard_verdict,
        state: intent.state.as_str().to_owned(),
        review_state: intent.review_state.as_str().to_owned(),
        review_note: intent.review_note,
        blocked_reason: intent.blocked_reason,
        cancel_reason: intent.cancel_reason,
        watch_trigger_created,
        created_at: format_rfc3339(intent.created_at)?,
        updated_at: format_rfc3339(intent.updated_at)?,
    })
}

pub(crate) fn build_stewardship_goal_snapshot(
    goal: StewardshipGoal,
) -> Result<StewardshipGoalSnapshot> {
    Ok(StewardshipGoalSnapshot {
        goal_id: goal.goal_id.0.to_string(),
        workspace_id: goal.workspace_id,
        title: goal.title,
        success_criteria: goal.success_criteria,
        stewardship_scope: goal.stewardship_scope,
        state: goal.state.as_str().to_owned(),
        close_reason: goal.close_reason,
        created_at: format_rfc3339(goal.created_at)?,
        updated_at: format_rfc3339(goal.updated_at)?,
    })
}

pub(crate) fn build_follow_up_snapshot(follow_up: FollowUpTask) -> Result<FollowUpTaskSnapshot> {
    Ok(FollowUpTaskSnapshot {
        follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
        goal_id: follow_up.goal_id.0.to_string(),
        session_id: follow_up.session_id.0.to_string(),
        action_summary: follow_up.action_summary,
        state: follow_up.state.as_str().to_owned(),
        ready_reason: follow_up.ready_reason,
        cancel_reason: follow_up.cancel_reason,
        created_at: format_rfc3339(follow_up.created_at)?,
        updated_at: format_rfc3339(follow_up.updated_at)?,
    })
}

pub(crate) fn build_watch_trigger_snapshot(trigger: WatchTrigger) -> Result<WatchTriggerSnapshot> {
    Ok(WatchTriggerSnapshot {
        watch_trigger_id: trigger.watch_trigger_id.0.to_string(),
        goal_id: trigger.goal_id.0.to_string(),
        follow_up_task_id: trigger.follow_up_task_id.0.to_string(),
        kind: trigger.kind.as_str().to_owned(),
        state: trigger.state.as_str().to_owned(),
        due_at: trigger.due_at.map(format_rfc3339).transpose()?,
        origin_schedule_intent_id: trigger.origin_schedule_intent_id.map(|id| id.0.to_string()),
        recurrence_summary: trigger
            .recurrence
            .as_ref()
            .map(|recurrence| recurrence.summary())
            .unwrap_or_default(),
        timezone: trigger.timezone,
        next_due_at: trigger.next_due_at.map(format_rfc3339).transpose()?,
        last_fired_at: trigger.last_fired_at.map(format_rfc3339).transpose()?,
        run_count: trigger.run_count,
        failure_count: trigger.failure_count,
        scheduler_gate_policy: trigger.scheduler_gate_policy.as_str().to_owned(),
        scheduler_gate_reason: trigger
            .scheduler_gate_reason
            .map(|reason| reason.as_str().to_owned()),
        pause_reason: trigger.pause_reason,
        degraded_reason: trigger.degraded_reason,
        channel_adapter_id: trigger.channel_adapter_id,
        external_thread_id: trigger.external_thread_id,
        task_id: trigger.task_id.map(|id| id.0.to_string()),
        fire_reason: trigger.fire_reason,
        cancel_reason: trigger.cancel_reason,
        created_at: format_rfc3339(trigger.created_at)?,
        updated_at: format_rfc3339(trigger.updated_at)?,
    })
}

pub(crate) fn build_goal_memory_link_snapshot(
    link: GoalMemoryLink,
) -> Result<GoalMemoryLinkSnapshot> {
    Ok(GoalMemoryLinkSnapshot {
        goal_memory_link_id: link.goal_memory_link_id.0.to_string(),
        goal_id: link.goal_id.0.to_string(),
        kind: link.kind.as_str().to_owned(),
        source_id: link.source_id.to_string(),
        source_description: link.source_description,
        created_at: format_rfc3339(link.created_at)?,
    })
}

pub fn build_scheduled_automation_run_snapshot(
    run: ScheduledAutomationRun,
) -> Result<ScheduledAutomationRunSnapshot> {
    Ok(ScheduledAutomationRunSnapshot {
        scheduled_automation_run_id: run.scheduled_automation_run_id.0.to_string(),
        workspace_id: run.workspace_id,
        goal_id: run.goal_id.0.to_string(),
        follow_up_task_id: run.follow_up_task_id.0.to_string(),
        watch_trigger_id: run.watch_trigger_id.0.to_string(),
        origin_schedule_intent_id: run
            .origin_schedule_intent_id
            .map(|id| id.0.to_string())
            .unwrap_or_default(),
        trigger_run_count: run.trigger_run_count,
        kind: run.kind.as_str().to_owned(),
        state: run.state.as_str().to_owned(),
        graph_evidence_pointer: format!("SCHEDULED_GRAPH_HANDOFF:{}", run.dedupe_key),
        dedupe_key: run.dedupe_key,
        action_summary: run.action_summary,
        autonomy_level: run.autonomy_level,
        autonomy_decision_kind: run.autonomy_decision_kind,
        scheduler_gate_policy: run.scheduler_gate_policy,
        scheduler_gate_reason: run.scheduler_gate_reason,
        prompt_guard_verdict: run.prompt_guard_verdict,
        approval_request_id: run.approval_request_id.unwrap_or_default(),
        delivery_attempt_id: run.delivery_attempt_id.unwrap_or_default(),
        tool_call_id: run.tool_call_id.unwrap_or_default(),
        draft_task_id: run.draft_task_id.unwrap_or_default(),
        audit_event_id: run.audit_event_id.unwrap_or_default(),
        blocked_reason: run.blocked_reason,
        degraded_reason: run.degraded_reason,
        created_at: format_rfc3339(run.created_at)?,
        updated_at: format_rfc3339(run.updated_at)?,
    })
}

pub(crate) fn build_schedule_run_preview_snapshot(
    preview: ScheduleRunPreview,
) -> Result<ScheduleRunPreviewSnapshot> {
    Ok(ScheduleRunPreviewSnapshot {
        schedule_intent_id: preview.schedule_intent_id.0.to_string(),
        watch_trigger_id: preview.watch_trigger_id.map(|id| id.0.to_string()),
        workspace_id: preview.workspace_id,
        goal_id: preview
            .goal_id
            .map(|id| id.0.to_string())
            .unwrap_or_default(),
        action_summary: preview.action_summary,
        recurrence_summary: preview.recurrence_summary,
        timezone: preview.timezone,
        next_due_at: format_rfc3339(preview.next_due_at)?,
        upcoming_due_at: preview
            .upcoming_due_at
            .into_iter()
            .map(format_rfc3339)
            .collect::<Result<Vec<_>>>()?,
        scheduler_gate_policy: preview.scheduler_gate_policy.as_str().to_owned(),
        scheduler_gate_reason: preview
            .scheduler_gate_reason
            .map(|reason| reason.as_str().to_owned()),
        missed_run_policy: preview.missed_run_policy.as_str().to_owned(),
        missed_run_outcome: preview.missed_run_outcome,
        retry_policy: preview.retry_policy.as_str().to_owned(),
        retry_posture: preview.retry_posture,
        reason_code: preview.reason_code.as_str().to_owned(),
        blocked_reason: preview.blocked_reason,
        degraded_reason: preview.degraded_reason,
        side_effects: preview.side_effects,
        redaction_marker: preview.redaction_marker,
    })
}

fn format_rfc3339(value: OffsetDateTime) -> Result<String> {
    Ok(value.format(&Rfc3339)?)
}
