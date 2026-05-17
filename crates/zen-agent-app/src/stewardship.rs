use anyhow::Result;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use zen_agent_domain::{FollowUpTask, GoalMemoryLink, StewardshipGoal, WatchTrigger};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateStewardshipGoalRequest {
    pub title: String,
    pub success_criteria: String,
    pub stewardship_scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateFollowUpRequest {
    pub goal_id: String,
    pub session_id: String,
    pub action_summary: String,
}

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
pub struct AggregatedDiagnosticsRequest {
    pub session_id: Option<String>,
    pub goal_id: Option<String>,
    pub channel_adapter_id: Option<String>,
    pub limit: usize,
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
    pub degraded_sections: Vec<String>,
    pub goal_memory_links: Vec<GoalMemoryLinkSnapshot>,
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

fn format_rfc3339(value: OffsetDateTime) -> Result<String> {
    Ok(value.format(&Rfc3339)?)
}
