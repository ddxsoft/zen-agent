use crate::error::ClientError;
use crate::mapping::{
    map_follow_up_snapshot, map_schedule_intent_snapshot, map_schedule_run_preview_snapshot,
    map_scheduled_automation_run_snapshot, map_stewardship_goal_snapshot,
    map_watch_trigger_snapshot,
};
use crate::snapshots::{
    DraftFollowUpResumeSnapshot, FollowUpTaskSnapshot, ScheduleIntentSnapshot,
    ScheduleRunPreviewSnapshot, ScheduledAutomationRunSnapshot, ScheduledAutomationTickResult,
    StewardshipGoalSnapshot, TriggerEvaluationSnapshot, WatchTriggerSnapshot,
};
use zen_agent_proto::control::{
    stewardship_control_client::StewardshipControlClient, ActivateScheduleIntentRequest,
    ApproveScheduleIntentRequest, CancelFollowUpRequest, CancelRecurringTriggerRequest,
    CancelScheduleIntentRequest, CloseStewardshipGoalRequest, CreateFollowUpRequest,
    CreateScheduleIntentRequest, CreateStewardshipGoalRequest, CreateWatchTriggerRequest,
    DraftFollowUpResumeSnapshot as ProtoDraftFollowUpResumeSnapshot, DraftResumeFollowUpRequest,
    EvaluateFollowUpTriggersRequest, ExecuteScheduledAutomationRunsRequest, ExplainFollowUpRequest,
    GetFollowUpRequest, GetScheduleIntentRequest, GetStewardshipGoalRequest, ListFollowUpsRequest,
    ListScheduleIntentsRequest, ListScheduledAutomationRunsRequest, ListStewardshipGoalsRequest,
    ListUpcomingSchedulesRequest, ListWatchTriggersRequest, ManualResumeFollowUpRequest,
    PauseRecurringTriggerRequest, PreviewScheduleRequest, RejectScheduleIntentRequest,
    ResumeRecurringTriggerRequest,
};

pub async fn create_stewardship_goal(
    endpoint: String,
    title: String,
    success_criteria: String,
    stewardship_scope: String,
) -> Result<Option<StewardshipGoalSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title,
            success_criteria,
            stewardship_scope,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.goal.map(map_stewardship_goal_snapshot))
}

pub async fn list_stewardship_goals(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<StewardshipGoalSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .list_stewardship_goals(ListStewardshipGoalsRequest {
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .goals
        .into_iter()
        .map(map_stewardship_goal_snapshot)
        .collect())
}

pub async fn get_stewardship_goal(
    endpoint: String,
    goal_id: String,
) -> Result<Option<StewardshipGoalSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .get_stewardship_goal(GetStewardshipGoalRequest { goal_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.goal.map(map_stewardship_goal_snapshot))
}

pub async fn close_stewardship_goal(
    endpoint: String,
    goal_id: String,
    reason: String,
) -> Result<Option<StewardshipGoalSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .close_stewardship_goal(CloseStewardshipGoalRequest { goal_id, reason })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.goal.map(map_stewardship_goal_snapshot))
}

pub async fn create_follow_up(
    endpoint: String,
    goal_id: String,
    session_id: String,
    action_summary: String,
) -> Result<Option<FollowUpTaskSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .create_follow_up(CreateFollowUpRequest {
            goal_id,
            session_id,
            action_summary,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.follow_up.map(map_follow_up_snapshot))
}

pub async fn list_follow_ups(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<FollowUpTaskSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .list_follow_ups(ListFollowUpsRequest {
            goal_id,
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .follow_ups
        .into_iter()
        .map(map_follow_up_snapshot)
        .collect())
}

pub async fn get_follow_up(
    endpoint: String,
    follow_up_task_id: String,
) -> Result<Option<FollowUpTaskSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .get_follow_up(GetFollowUpRequest { follow_up_task_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.follow_up.map(map_follow_up_snapshot))
}

pub async fn cancel_follow_up(
    endpoint: String,
    follow_up_task_id: String,
    reason: String,
) -> Result<Option<FollowUpTaskSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .cancel_follow_up(CancelFollowUpRequest {
            follow_up_task_id,
            reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.follow_up.map(map_follow_up_snapshot))
}

pub async fn explain_follow_up(
    endpoint: String,
    follow_up_task_id: String,
) -> Result<String, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .explain_follow_up(ExplainFollowUpRequest { follow_up_task_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.explanation)
}

#[allow(clippy::too_many_arguments)] // Public RPC helper mirrors the wire request fields.
pub async fn create_watch_trigger(
    endpoint: String,
    goal_id: String,
    follow_up_task_id: String,
    kind: String,
    due_at: String,
    channel_adapter_id: String,
    external_thread_id: String,
    task_id: String,
) -> Result<Option<WatchTriggerSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .create_watch_trigger(CreateWatchTriggerRequest {
            goal_id,
            follow_up_task_id,
            kind,
            due_at,
            channel_adapter_id,
            external_thread_id,
            task_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.trigger.map(map_watch_trigger_snapshot))
}

pub async fn list_watch_triggers(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<WatchTriggerSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .list_watch_triggers(ListWatchTriggersRequest {
            goal_id,
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .triggers
        .into_iter()
        .map(map_watch_trigger_snapshot)
        .collect())
}

pub async fn create_schedule_intent(
    endpoint: String,
    workspace_id: String,
    goal_id: Option<String>,
    natural_language: String,
    target_channel_id: Option<String>,
    allowed_tools: Vec<String>,
    required_autonomy_level: String,
) -> Result<Option<ScheduleIntentSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .create_schedule_intent(CreateScheduleIntentRequest {
            workspace_id,
            goal_id: goal_id.unwrap_or_default(),
            natural_language,
            target_channel_id: target_channel_id.unwrap_or_default(),
            allowed_tools,
            required_autonomy_level,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn list_schedule_intents(
    endpoint: String,
    workspace_id: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<ScheduleIntentSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .list_schedule_intents(ListScheduleIntentsRequest {
            workspace_id,
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .intents
        .into_iter()
        .map(map_schedule_intent_snapshot)
        .collect())
}

pub async fn get_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
) -> Result<Option<ScheduleIntentSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .get_schedule_intent(GetScheduleIntentRequest { schedule_intent_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn cancel_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
    reason: String,
) -> Result<Option<ScheduleIntentSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .cancel_schedule_intent(CancelScheduleIntentRequest {
            schedule_intent_id,
            reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn preview_schedule(
    endpoint: String,
    schedule_intent_id: String,
    now: String,
) -> Result<Option<ScheduleRunPreviewSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .preview_schedule(PreviewScheduleRequest {
            schedule_intent_id,
            now,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.preview.map(map_schedule_run_preview_snapshot))
}

pub async fn approve_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
    review_note: String,
) -> Result<Option<ScheduleIntentSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .approve_schedule_intent(ApproveScheduleIntentRequest {
            schedule_intent_id,
            review_note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn reject_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
    review_note: String,
) -> Result<Option<ScheduleIntentSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .reject_schedule_intent(RejectScheduleIntentRequest {
            schedule_intent_id,
            review_note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn activate_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
    operator_note: String,
) -> Result<Option<ScheduleIntentSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .activate_schedule_intent(ActivateScheduleIntentRequest {
            schedule_intent_id,
            operator_note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn pause_recurring_trigger(
    endpoint: String,
    watch_trigger_id: String,
    reason: String,
) -> Result<Option<WatchTriggerSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .pause_recurring_trigger(PauseRecurringTriggerRequest {
            watch_trigger_id,
            reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.trigger.map(map_watch_trigger_snapshot))
}

pub async fn resume_recurring_trigger(
    endpoint: String,
    watch_trigger_id: String,
    reason: String,
) -> Result<Option<WatchTriggerSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .resume_recurring_trigger(ResumeRecurringTriggerRequest {
            watch_trigger_id,
            reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.trigger.map(map_watch_trigger_snapshot))
}

pub async fn cancel_recurring_trigger(
    endpoint: String,
    watch_trigger_id: String,
    reason: String,
) -> Result<Option<WatchTriggerSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .cancel_recurring_trigger(CancelRecurringTriggerRequest {
            watch_trigger_id,
            reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.trigger.map(map_watch_trigger_snapshot))
}

pub async fn list_upcoming_schedules(
    endpoint: String,
    workspace_id: String,
    now: String,
    limit: usize,
) -> Result<Vec<ScheduleRunPreviewSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .list_upcoming_schedules(ListUpcomingSchedulesRequest {
            workspace_id,
            now,
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .previews
        .into_iter()
        .map(map_schedule_run_preview_snapshot)
        .collect())
}

pub async fn evaluate_follow_up_triggers(
    endpoint: String,
    limit: usize,
) -> Result<TriggerEvaluationSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .evaluate_follow_up_triggers(EvaluateFollowUpTriggersRequest {
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(TriggerEvaluationSnapshot {
        fired_trigger_count: reply.fired_trigger_count,
        ready_follow_up_count: reply.ready_follow_up_count,
    })
}

pub async fn execute_scheduled_automation_runs(
    endpoint: String,
    workspace_id: String,
    limit: usize,
) -> Result<ScheduledAutomationTickResult, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id,
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(ScheduledAutomationTickResult {
        inspected_count: reply.inspected_count,
        observed_count: reply.observed_count,
        draft_created_count: reply.draft_created_count,
        approval_created_count: reply.approval_created_count,
        delivery_queued_count: reply.delivery_queued_count,
        tool_executed_count: reply.tool_executed_count,
        blocked_count: reply.blocked_count,
        degraded_count: reply.degraded_count,
        deduped_count: reply.deduped_count,
        missed_count: reply.missed_count,
        retry_scheduled_count: reply.retry_scheduled_count,
    })
}

pub async fn list_scheduled_automation_runs(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<ScheduledAutomationRunSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .list_scheduled_automation_runs(ListScheduledAutomationRunsRequest {
            goal_id,
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .runs
        .into_iter()
        .map(map_scheduled_automation_run_snapshot)
        .collect())
}

pub async fn manual_resume_follow_up(
    endpoint: String,
    follow_up_task_id: String,
    reason: String,
) -> Result<Option<FollowUpTaskSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .manual_resume_follow_up(ManualResumeFollowUpRequest {
            follow_up_task_id,
            reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.follow_up.map(map_follow_up_snapshot))
}

pub async fn draft_resume_follow_up(
    endpoint: String,
    follow_up_task_id: String,
    operator_reason: String,
) -> Result<Option<DraftFollowUpResumeSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .draft_resume_follow_up(DraftResumeFollowUpRequest {
            follow_up_task_id,
            operator_reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.draft.map(map_draft_follow_up_resume_snapshot))
}

fn map_draft_follow_up_resume_snapshot(
    snapshot: ProtoDraftFollowUpResumeSnapshot,
) -> DraftFollowUpResumeSnapshot {
    DraftFollowUpResumeSnapshot {
        follow_up_task_id: snapshot.follow_up_task_id,
        goal_id: snapshot.goal_id,
        source_session_id: snapshot.source_session_id,
        draft_task_id: snapshot.draft_task_id,
        status: snapshot.status,
        autonomy_decision_kind: snapshot.autonomy_decision_kind,
        blocked_reason: snapshot.blocked_reason,
        delegation_scope_id: snapshot.delegation_scope_id,
        channel_adapter_id: snapshot.channel_adapter_id,
        external_thread_id: snapshot.external_thread_id,
        source_channel_message_id: snapshot.source_channel_message_id,
        trigger_evidence: snapshot.trigger_evidence,
    }
}
