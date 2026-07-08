use anyhow::Result;
use zen_agent_proto::control::{
    autonomy_control_client::AutonomyControlClient,
    compatibility_control_client::CompatibilityControlClient,
    memory_evidence_control_client::MemoryEvidenceControlClient,
    stewardship_control_client::StewardshipControlClient,
    ActivateScheduleIntentRequest,
    ApprovalRequestSnapshot as ProtoApprovalRequestSnapshot,
    ApproveScheduleIntentRequest,
    AutonomyAuditEventSnapshot as ProtoAutonomyAuditEventSnapshot,
    AutonomyDecisionSnapshot as ProtoAutonomyDecisionSnapshot,
    AutonomyLevelSnapshot as ProtoAutonomyLevelSnapshot,
    BackgroundJobSnapshot as ProtoBackgroundJobSnapshot,
    BudgetUsageSnapshot as ProtoBudgetUsageSnapshot,
    CancelFollowUpRequest, CancelRecurringTriggerRequest, CancelScheduleIntentRequest,
    CloseStewardshipGoalRequest, CommitMemoryImportanceRequest,
    CompatibilityEntry as ProtoCompatibilityEntry,
    CreateFollowUpRequest, CreateScheduleIntentRequest, CreateStewardshipGoalRequest,
    CreateWatchTriggerRequest, DecideAutonomyRequest,
    DelegationScopeSnapshot as ProtoDelegationScopeSnapshot,
    DraftFollowUpResumeSnapshot as ProtoDraftFollowUpResumeSnapshot, DraftResumeFollowUpRequest,
    EcosystemSourceSnapshot as ProtoEcosystemSourceSnapshot,
    EcosystemToolSnapshot as ProtoEcosystemToolSnapshot, EvaluateFollowUpTriggersRequest,
    ExecuteScheduledAutomationRunsRequest, ExplainFollowUpRequest,
    FollowUpTaskSnapshot as ProtoFollowUpTaskSnapshot,
    GetAutonomyLevelRequest,
    GetFollowUpRequest,
    GetMemoryQualityRequest,
    GetScheduleIntentRequest, GetStewardshipGoalRequest,
    GoalMemoryLinkSnapshot as ProtoGoalMemoryLinkSnapshot,
    GrantDelegationScopeRequest,
    ListAutonomyAuditEventsRequest,
    ListCompatibilityRequest,
    ListDelegationScopesRequest,
    ListFollowUpsRequest, ListGoalMemoryLinksRequest,
    ListMemoryEvidenceRequest,
    ListMemoryImportanceRequest,
    ListScheduleIntentsRequest, ListScheduledAutomationRunsRequest, ListStewardshipGoalsRequest,
    ListUpcomingSchedulesRequest, ListWatchTriggersRequest, LocalEcosystemSnapshot as ProtoLocalEcosystemSnapshot,
    ManagedRuntimeStatusSnapshot as ProtoManagedRuntimeStatusSnapshot, ManualResumeFollowUpRequest,
    McpResourceReadOutcomeSnapshot as ProtoMcpResourceReadOutcomeSnapshot,
    McpRuntimeDiagnosticsSnapshot as ProtoMcpRuntimeDiagnosticsSnapshot,
    McpServerDiagnosticsSnapshot as ProtoMcpServerDiagnosticsSnapshot,
    McpToolInvokeOutcomeSnapshot as ProtoMcpToolInvokeOutcomeSnapshot,
    MemoryDepositionDiagnosticsSnapshot as ProtoMemoryDepositionDiagnosticsSnapshot,
    MemoryEvidenceChunkSnapshot as ProtoMemoryEvidenceChunkSnapshot,
    MemoryEvidenceProvenanceSnapshot as ProtoMemoryEvidenceProvenanceSnapshot,
    MemoryImportanceSnapshot as ProtoMemoryImportanceSnapshot,
    MemoryQualitySnapshot as ProtoMemoryQualitySnapshot,
    MemoryRecallCitationSnapshot as ProtoMemoryRecallCitationSnapshot,
    MemoryRecallToolDiagnosticsSnapshot as ProtoMemoryRecallToolDiagnosticsSnapshot,
    OverrideMemoryImportanceRequest,
    PauseRecurringTriggerRequest,
    PreviewScheduleRequest,
    RecallMemoryOnDemandRequest,
    RejectScheduleIntentRequest,
    ResumeRecurringTriggerRequest,
    RevokeDelegationScopeRequest,
    RuntimeEventSnapshot as ProtoRuntimeEventSnapshot,
    ScheduleIntentSnapshot as ProtoScheduleIntentSnapshot,
    ScheduleRunPreviewSnapshot as ProtoScheduleRunPreviewSnapshot,
    ScheduledAutomationRunSnapshot as ProtoScheduledAutomationRunSnapshot, SetAutonomyLevelRequest,
    StewardshipGoalSnapshot as ProtoStewardshipGoalSnapshot,
    TaskEventSnapshot as ProtoTaskEventSnapshot,
    ToolCallSnapshot as ProtoToolCallSnapshot,
    ToolDiagnosticsEntrySnapshot as ProtoToolDiagnosticsEntrySnapshot,
    ToolDiagnosticsSnapshot as ProtoToolDiagnosticsSnapshot,
    ToolRegistryConflictSnapshot as ProtoToolRegistryConflictSnapshot,
    WatchTriggerSnapshot as ProtoWatchTriggerSnapshot,
};
use zen_agent_proto::control::{
    DependencyPreparationProposalSnapshot as ProtoDependencyPreparationProposalSnapshot,
    DependencyPreparationSnapshot as ProtoDependencyPreparationSnapshot,
    RuntimeCacheCleanupEvidenceSnapshot as ProtoRuntimeCacheCleanupEvidenceSnapshot,
    RuntimeCacheEntrySnapshot as ProtoRuntimeCacheEntrySnapshot,
    RuntimeCachePruneProposalSnapshot as ProtoRuntimeCachePruneProposalSnapshot,
    RuntimeSourcePolicySnapshot as ProtoRuntimeSourcePolicySnapshot,
};

pub use zen_agent_client::health::*;
pub use zen_agent_client::events::*;
pub use zen_agent_client::session::*;
pub use zen_agent_client::task::*;
pub use zen_agent_client::approval::*;
pub use zen_agent_client::channel::*;
pub use zen_agent_client::extension::*;
pub use zen_agent_client::mcp::*;
pub use zen_agent_client::provider::*;
pub use zen_agent_client::diagnostics::*;
pub use zen_agent_client::skill::*;
pub use zen_agent_client::profile::*;
pub use zen_agent_client::snapshots::*;

pub async fn create_stewardship_goal(
    endpoint: String,
    title: String,
    success_criteria: String,
    stewardship_scope: String,
) -> Result<Option<StewardshipGoalSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title,
            success_criteria,
            stewardship_scope,
        })
        .await?
        .into_inner();
    Ok(reply.goal.map(map_stewardship_goal_snapshot))
}

pub async fn list_stewardship_goals(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<StewardshipGoalSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_stewardship_goals(ListStewardshipGoalsRequest {
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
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
) -> Result<Option<StewardshipGoalSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .get_stewardship_goal(GetStewardshipGoalRequest { goal_id })
        .await?
        .into_inner();
    Ok(reply.goal.map(map_stewardship_goal_snapshot))
}

pub async fn close_stewardship_goal(
    endpoint: String,
    goal_id: String,
    reason: String,
) -> Result<Option<StewardshipGoalSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .close_stewardship_goal(CloseStewardshipGoalRequest { goal_id, reason })
        .await?
        .into_inner();
    Ok(reply.goal.map(map_stewardship_goal_snapshot))
}

pub async fn create_follow_up(
    endpoint: String,
    goal_id: String,
    session_id: String,
    action_summary: String,
) -> Result<Option<FollowUpTaskSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .create_follow_up(CreateFollowUpRequest {
            goal_id,
            session_id,
            action_summary,
        })
        .await?
        .into_inner();
    Ok(reply.follow_up.map(map_follow_up_snapshot))
}

pub async fn list_follow_ups(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<FollowUpTaskSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_follow_ups(ListFollowUpsRequest {
            goal_id,
            limit: limit as u32,
        })
        .await?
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
) -> Result<Option<FollowUpTaskSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .get_follow_up(GetFollowUpRequest { follow_up_task_id })
        .await?
        .into_inner();
    Ok(reply.follow_up.map(map_follow_up_snapshot))
}

pub async fn cancel_follow_up(
    endpoint: String,
    follow_up_task_id: String,
    reason: String,
) -> Result<Option<FollowUpTaskSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .cancel_follow_up(CancelFollowUpRequest {
            follow_up_task_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.follow_up.map(map_follow_up_snapshot))
}

pub async fn explain_follow_up(endpoint: String, follow_up_task_id: String) -> Result<String> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .explain_follow_up(ExplainFollowUpRequest { follow_up_task_id })
        .await?
        .into_inner();
    Ok(reply.explanation)
}

pub async fn create_watch_trigger(
    endpoint: String,
    goal_id: String,
    follow_up_task_id: String,
    kind: String,
    due_at: String,
    channel_adapter_id: String,
    external_thread_id: String,
    task_id: String,
) -> Result<Option<WatchTriggerSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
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
        .await?
        .into_inner();
    Ok(reply.trigger.map(map_watch_trigger_snapshot))
}

pub async fn list_watch_triggers(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<WatchTriggerSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_watch_triggers(ListWatchTriggersRequest {
            goal_id,
            limit: limit as u32,
        })
        .await?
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
) -> Result<Option<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .create_schedule_intent(CreateScheduleIntentRequest {
            workspace_id,
            goal_id: goal_id.unwrap_or_default(),
            natural_language,
            target_channel_id: target_channel_id.unwrap_or_default(),
            allowed_tools,
            required_autonomy_level,
        })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn list_schedule_intents(
    endpoint: String,
    workspace_id: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_schedule_intents(ListScheduleIntentsRequest {
            workspace_id,
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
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
) -> Result<Option<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .get_schedule_intent(GetScheduleIntentRequest { schedule_intent_id })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn cancel_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
    reason: String,
) -> Result<Option<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .cancel_schedule_intent(CancelScheduleIntentRequest {
            schedule_intent_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn preview_schedule(
    endpoint: String,
    schedule_intent_id: String,
    now: String,
) -> Result<Option<ScheduleRunPreviewSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .preview_schedule(PreviewScheduleRequest {
            schedule_intent_id,
            now,
        })
        .await?
        .into_inner();
    Ok(reply.preview.map(map_schedule_run_preview_snapshot))
}

pub async fn approve_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
    review_note: String,
) -> Result<Option<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .approve_schedule_intent(ApproveScheduleIntentRequest {
            schedule_intent_id,
            review_note,
        })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn reject_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
    review_note: String,
) -> Result<Option<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .reject_schedule_intent(RejectScheduleIntentRequest {
            schedule_intent_id,
            review_note,
        })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn activate_schedule_intent(
    endpoint: String,
    schedule_intent_id: String,
    operator_note: String,
) -> Result<Option<ScheduleIntentSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .activate_schedule_intent(ActivateScheduleIntentRequest {
            schedule_intent_id,
            operator_note,
        })
        .await?
        .into_inner();
    Ok(reply.intent.map(map_schedule_intent_snapshot))
}

pub async fn pause_recurring_trigger(
    endpoint: String,
    watch_trigger_id: String,
    reason: String,
) -> Result<Option<WatchTriggerSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .pause_recurring_trigger(PauseRecurringTriggerRequest {
            watch_trigger_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.trigger.map(map_watch_trigger_snapshot))
}

pub async fn resume_recurring_trigger(
    endpoint: String,
    watch_trigger_id: String,
    reason: String,
) -> Result<Option<WatchTriggerSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .resume_recurring_trigger(ResumeRecurringTriggerRequest {
            watch_trigger_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.trigger.map(map_watch_trigger_snapshot))
}

pub async fn cancel_recurring_trigger(
    endpoint: String,
    watch_trigger_id: String,
    reason: String,
) -> Result<Option<WatchTriggerSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .cancel_recurring_trigger(CancelRecurringTriggerRequest {
            watch_trigger_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.trigger.map(map_watch_trigger_snapshot))
}

pub async fn list_upcoming_schedules(
    endpoint: String,
    workspace_id: String,
    now: String,
    limit: usize,
) -> Result<Vec<ScheduleRunPreviewSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_upcoming_schedules(ListUpcomingSchedulesRequest {
            workspace_id,
            now,
            limit: limit as u32,
        })
        .await?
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
) -> Result<TriggerEvaluationSnapshot> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .evaluate_follow_up_triggers(EvaluateFollowUpTriggersRequest {
            limit: limit as u32,
        })
        .await?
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
) -> Result<ScheduledAutomationTickResult> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id,
            limit: limit as u32,
        })
        .await?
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
) -> Result<Vec<ScheduledAutomationRunSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_scheduled_automation_runs(ListScheduledAutomationRunsRequest {
            goal_id,
            limit: limit as u32,
        })
        .await?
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
) -> Result<Option<FollowUpTaskSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .manual_resume_follow_up(ManualResumeFollowUpRequest {
            follow_up_task_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.follow_up.map(map_follow_up_snapshot))
}

pub async fn draft_resume_follow_up(
    endpoint: String,
    follow_up_task_id: String,
    operator_reason: String,
) -> Result<Option<DraftFollowUpResumeSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .draft_resume_follow_up(DraftResumeFollowUpRequest {
            follow_up_task_id,
            operator_reason,
        })
        .await?
        .into_inner();
    Ok(reply.draft.map(map_draft_follow_up_resume_snapshot))
}

pub async fn list_goal_memory_links(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<GoalMemoryLinkSnapshot>> {
    let mut stewardship = StewardshipControlClient::connect(endpoint).await?;
    let reply = stewardship
        .list_goal_memory_links(ListGoalMemoryLinksRequest {
            goal_id,
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .links
        .into_iter()
        .map(map_goal_memory_link_snapshot)
        .collect())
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

pub async fn list_memory_evidence(
    endpoint: String,
    workspace_id: String,
    goal_id: Option<String>,
    session_id: Option<String>,
    scope: String,
    limit: usize,
) -> Result<Vec<MemoryEvidenceSnapshot>> {
    let mut memory_evidence = MemoryEvidenceControlClient::connect(endpoint).await?;
    let reply = memory_evidence
        .list_memory_evidence(ListMemoryEvidenceRequest {
            workspace_id,
            goal_id: goal_id.unwrap_or_default(),
            session_id: session_id.unwrap_or_default(),
            scope,
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .chunks
        .into_iter()
        .map(map_memory_evidence_snapshot)
        .collect())
}

pub async fn recall_memory_on_demand(
    endpoint: String,
    workspace_id: String,
    session_id: Option<String>,
    query_text: String,
    scopes: Vec<String>,
    limit: usize,
    min_score: Option<u32>,
    char_budget: Option<usize>,
) -> Result<MemoryRecallOnDemandSnapshot> {
    let mut memory = MemoryEvidenceControlClient::connect(endpoint).await?;
    let reply = memory
        .recall_memory_on_demand(RecallMemoryOnDemandRequest {
            workspace_id,
            session_id,
            query_text,
            scopes,
            limit: limit as u32,
            min_score,
            char_budget: char_budget.map(|value| value as u32),
        })
        .await?
        .into_inner();
    Ok(MemoryRecallOnDemandSnapshot {
        state: reply.state,
        reason: reply.reason,
        summary: reply.summary,
        citations: reply
            .citations
            .into_iter()
            .map(map_memory_recall_citation_snapshot)
            .collect(),
        rendered_chars: reply.rendered_chars,
        adapter_path: reply.adapter_path,
        candidate_count: reply.candidate_count,
        scored_count: reply.scored_count,
        post_min_score_count: reply.post_min_score_count,
        selected_count: reply.selected_count,
        zero_match_bucket: reply.zero_match_bucket,
        degraded_reason: reply.degraded_reason,
        top_result_breakdown: reply.top_result_breakdown,
    })
}

pub async fn list_memory_importance(
    endpoint: String,
    workspace_id: String,
    review_state: Option<String>,
    limit: usize,
) -> Result<Vec<MemoryImportanceSnapshot>> {
    let mut memory = MemoryEvidenceControlClient::connect(endpoint).await?;
    let reply = memory
        .list_memory_importance(ListMemoryImportanceRequest {
            workspace_id,
            review_state: review_state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .records
        .into_iter()
        .map(map_memory_importance_snapshot)
        .collect())
}

pub async fn get_memory_quality(
    endpoint: String,
    workspace_id: String,
) -> Result<MemoryQualitySnapshot> {
    let mut memory = MemoryEvidenceControlClient::connect(endpoint).await?;
    let snapshot = memory
        .get_memory_quality(GetMemoryQualityRequest { workspace_id })
        .await?
        .into_inner()
        .snapshot
        .ok_or_else(|| anyhow::anyhow!("missing memory quality snapshot"))?;
    Ok(map_memory_quality_snapshot(snapshot))
}

pub async fn commit_memory_importance(
    endpoint: String,
    workspace_id: String,
    memory_id: String,
    operator_note: String,
) -> Result<MemoryImportanceSnapshot> {
    let mut memory = MemoryEvidenceControlClient::connect(endpoint).await?;
    let record = memory
        .commit_memory_importance(CommitMemoryImportanceRequest {
            workspace_id,
            memory_id,
            operator_note,
        })
        .await?
        .into_inner()
        .record
        .ok_or_else(|| anyhow::anyhow!("missing memory importance record"))?;
    Ok(map_memory_importance_snapshot(record))
}

pub async fn override_memory_importance(
    endpoint: String,
    workspace_id: String,
    memory_id: String,
    tag: String,
    operator_note: String,
) -> Result<MemoryImportanceSnapshot> {
    let mut memory = MemoryEvidenceControlClient::connect(endpoint).await?;
    let record = memory
        .override_memory_importance(OverrideMemoryImportanceRequest {
            workspace_id,
            memory_id,
            tag,
            operator_note,
        })
        .await?
        .into_inner()
        .record
        .ok_or_else(|| anyhow::anyhow!("missing memory importance record"))?;
    Ok(map_memory_importance_snapshot(record))
}

pub async fn set_autonomy_level(
    endpoint: String,
    workspace_id: String,
    level: String,
) -> Result<AutonomyLevelSnapshot> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .set_autonomy_level(SetAutonomyLevelRequest {
            workspace_id,
            level,
        })
        .await?
        .into_inner();
    Ok(map_autonomy_level_snapshot(
        reply.level.expect("autonomy level should exist"),
    ))
}

pub async fn get_autonomy_level(
    endpoint: String,
    workspace_id: String,
) -> Result<AutonomyLevelSnapshot> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .get_autonomy_level(GetAutonomyLevelRequest { workspace_id })
        .await?
        .into_inner();
    Ok(map_autonomy_level_snapshot(
        reply.level.expect("autonomy level should exist"),
    ))
}

pub async fn grant_delegation_scope(
    endpoint: String,
    request: GrantDelegationScopeCommand,
) -> Result<DelegationScopeSnapshot> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .grant_delegation_scope(GrantDelegationScopeRequest {
            workspace_id: request.workspace_id,
            goal_id: request.goal_id,
            autonomy_level: request.autonomy_level,
            allowed_actions: request.allowed_actions,
            allowed_tools: request.allowed_tools,
            allowed_channels: request.allowed_channels,
            starts_at: request.starts_at,
            expires_at: request.expires_at,
            grant_reason: request.grant_reason,
        })
        .await?
        .into_inner();
    Ok(map_delegation_scope_snapshot(
        reply.scope.expect("delegation scope should exist"),
    ))
}

pub async fn list_delegation_scopes(
    endpoint: String,
    workspace_id: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<DelegationScopeSnapshot>> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .list_delegation_scopes(ListDelegationScopesRequest {
            workspace_id,
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .scopes
        .into_iter()
        .map(map_delegation_scope_snapshot)
        .collect())
}

pub async fn revoke_delegation_scope(
    endpoint: String,
    delegation_scope_id: String,
    reason: String,
) -> Result<Option<DelegationScopeSnapshot>> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .revoke_delegation_scope(RevokeDelegationScopeRequest {
            delegation_scope_id,
            reason,
        })
        .await?
        .into_inner();
    Ok(reply.scope.map(map_delegation_scope_snapshot))
}

pub async fn decide_autonomy(
    endpoint: String,
    request: DecideAutonomyCommand,
) -> Result<AutonomyDecisionSnapshot> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .decide_autonomy(DecideAutonomyRequest {
            workspace_id: request.workspace_id,
            action_kind: request.action_kind,
            goal_id: request.goal_id.unwrap_or_default(),
            session_id: request.session_id.unwrap_or_default(),
            channel_adapter_id: request.channel_adapter_id.unwrap_or_default(),
            tool_name: request.tool_name.unwrap_or_default(),
            reason: request.reason,
        })
        .await?
        .into_inner();
    Ok(map_autonomy_decision_snapshot(
        reply.decision.expect("autonomy decision should exist"),
    ))
}

pub async fn list_autonomy_audit_events(
    endpoint: String,
    workspace_id: String,
    limit: usize,
) -> Result<Vec<AutonomyAuditEventSnapshot>> {
    let mut autonomy = AutonomyControlClient::connect(endpoint).await?;
    let reply = autonomy
        .list_autonomy_audit_events(ListAutonomyAuditEventsRequest {
            workspace_id,
            limit: limit as u32,
        })
        .await?
        .into_inner();
    Ok(reply
        .events
        .into_iter()
        .map(map_autonomy_audit_event_snapshot)
        .collect())
}

pub async fn list_compatibility(endpoint: String) -> Result<Vec<CompatibilityEntrySnapshot>> {
    let mut compatibility = CompatibilityControlClient::connect(endpoint).await?;
    let reply = compatibility
        .list_compatibility(ListCompatibilityRequest {})
        .await?
        .into_inner();

    Ok(reply
        .entries
        .into_iter()
        .map(map_compatibility_entry_snapshot)
        .collect())
}

#[allow(dead_code)]
fn map_task_snapshot(task: zen_agent_proto::control::TaskSnapshot) -> TaskSnapshot {
    TaskSnapshot {
        task_id: task.task_id,
        session_id: task.session_id,
        lifecycle_state: task.lifecycle_state,
        workspace_id: task.workspace_id,
        input_text: task.input_text,
        task_event_count: task.task_event_count,
        last_event_type: task.last_event_type,
        latest_approval_request_id: task.latest_approval_request_id,
        latest_approval_request_state: task.latest_approval_request_state,
        latest_background_job_id: task.latest_background_job_id,
        latest_background_job_state: task.latest_background_job_state,
    }
}

#[allow(dead_code)]
fn map_session_snapshot(session: zen_agent_proto::control::GetSessionReply) -> SessionSnapshot {
    SessionSnapshot {
        session_id: session.session_id,
        lifecycle_state: session.lifecycle_state,
        workspace_id: session.workspace_id,
        runtime_event_count: session.runtime_event_count,
        last_event_type: session.last_event_type,
    }
}

#[allow(dead_code)]
fn map_budget_usage_snapshot(budget: ProtoBudgetUsageSnapshot) -> BudgetUsageSnapshot {
    BudgetUsageSnapshot {
        session_id: budget.session_id,
        consumed_tool_units: budget.consumed_tool_units,
        max_tool_units: budget.max_tool_units,
    }
}

#[allow(dead_code)]
fn map_approval_snapshot(approval: ProtoApprovalRequestSnapshot) -> ApprovalRequestSnapshot {
    ApprovalRequestSnapshot {
        approval_request_id: approval.approval_request_id,
        task_id: approval.task_id,
        approval_state: approval.approval_state,
        requested_action: approval.requested_action,
        reason: approval.reason,
        resolution_note: approval.resolution_note,
        command: approval.command,
        path: approval.path,
        workspace_root: approval.workspace_root,
        sandbox_profile_name: approval.sandbox_profile_name,
        estimated_tool_units: approval.estimated_tool_units,
        risk_reason: approval.risk_reason,
        pattern_key: approval.pattern_key,
        operator_explanation: approval.operator_explanation,
        remembered_decision_state: approval.remembered_decision_state,
    }
}

#[allow(dead_code)]
fn map_background_job_snapshot(job: ProtoBackgroundJobSnapshot) -> BackgroundJobSnapshot {
    BackgroundJobSnapshot {
        background_job_id: job.background_job_id,
        task_id: job.task_id,
        lifecycle_state: job.lifecycle_state,
        job_type: job.job_type,
        due_at: job.due_at,
        output_json: job.output_json,
    }
}

#[allow(dead_code)]
fn map_runtime_event_delta_snapshot(event: ProtoRuntimeEventSnapshot) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: String::new(),
        sequence_no: event.sequence_no,
        event_type: event.event_type,
        payload_json: event.payload_json,
        recorded_at: event.recorded_at,
        requested_after_sequence_no: 0,
        latest_sequence_no: event.sequence_no,
        replay_kind: String::new(),
        stream_terminal: false,
    }
}

#[allow(dead_code)]
fn map_task_event_delta_snapshot(event: ProtoTaskEventSnapshot) -> TaskEventSnapshot {
    TaskEventSnapshot {
        task_id: String::new(),
        sequence_no: event.sequence_no,
        event_type: event.event_type,
        payload_json: event.payload_json,
        recorded_at: event.recorded_at,
    }
}

#[allow(dead_code)]
fn map_tool_call_snapshot(call: ProtoToolCallSnapshot) -> ToolCallSnapshot {
    ToolCallSnapshot {
        tool_call_id: call.tool_call_id,
        task_id: call.task_id,
        tool_name: call.tool_name,
        lifecycle_state: call.lifecycle_state,
        output_json: call.output_json,
    }
}

fn map_compatibility_entry_snapshot(entry: ProtoCompatibilityEntry) -> CompatibilityEntrySnapshot {
    CompatibilityEntrySnapshot {
        entry_id: entry.entry_id,
        legacy_surface: entry.legacy_surface,
        replacement_surface: entry.replacement_surface,
        status: entry.status,
        operator_action: entry.operator_action,
        evidence_ref: entry.evidence_ref,
    }
}

fn map_stewardship_goal_snapshot(goal: ProtoStewardshipGoalSnapshot) -> StewardshipGoalSnapshot {
    StewardshipGoalSnapshot {
        goal_id: goal.goal_id,
        title: goal.title,
        state: goal.state,
        success_criteria: goal.success_criteria,
        stewardship_scope: goal.stewardship_scope,
    }
}

fn map_follow_up_snapshot(follow_up: ProtoFollowUpTaskSnapshot) -> FollowUpTaskSnapshot {
    FollowUpTaskSnapshot {
        follow_up_task_id: follow_up.follow_up_task_id,
        goal_id: follow_up.goal_id,
        session_id: follow_up.session_id,
        action_summary: follow_up.action_summary,
        state: follow_up.state,
        ready_reason: follow_up.ready_reason,
        cancel_reason: follow_up.cancel_reason,
    }
}

fn map_watch_trigger_snapshot(trigger: ProtoWatchTriggerSnapshot) -> WatchTriggerSnapshot {
    WatchTriggerSnapshot {
        watch_trigger_id: trigger.watch_trigger_id,
        goal_id: trigger.goal_id,
        follow_up_task_id: trigger.follow_up_task_id,
        kind: trigger.kind,
        state: trigger.state,
        due_at: trigger.due_at,
        channel_adapter_id: trigger.channel_adapter_id,
        external_thread_id: trigger.external_thread_id,
        task_id: trigger.task_id,
        fire_reason: trigger.fire_reason,
        cancel_reason: trigger.cancel_reason,
        origin_schedule_intent_id: trigger.origin_schedule_intent_id,
        recurrence_summary: trigger.recurrence_summary,
        timezone: trigger.timezone,
        next_due_at: trigger.next_due_at,
        last_fired_at: trigger.last_fired_at,
        run_count: trigger.run_count,
        failure_count: trigger.failure_count,
        scheduler_gate_policy: trigger.scheduler_gate_policy,
        scheduler_gate_reason: trigger.scheduler_gate_reason,
        pause_reason: trigger.pause_reason,
        degraded_reason: trigger.degraded_reason,
    }
}

fn map_schedule_intent_snapshot(intent: ProtoScheduleIntentSnapshot) -> ScheduleIntentSnapshot {
    ScheduleIntentSnapshot {
        schedule_intent_id: intent.schedule_intent_id,
        workspace_id: intent.workspace_id,
        goal_id: intent.goal_id,
        goal_proposal: intent.goal_proposal,
        action_summary: intent.action_summary,
        recurrence_kind: intent.recurrence_kind,
        recurrence_summary: intent.recurrence_summary,
        timezone: intent.timezone,
        next_due_at: intent.next_due_at,
        target_action: intent.target_action,
        target_channel_id: intent.target_channel_id,
        allowed_tools: intent.allowed_tools,
        required_autonomy_level: intent.required_autonomy_level,
        source_text: intent.source_text,
        prompt_guard_verdict: intent.prompt_guard_verdict,
        state: intent.state,
        review_state: intent.review_state,
        review_note: intent.review_note,
        blocked_reason: intent.blocked_reason,
        cancel_reason: intent.cancel_reason,
        watch_trigger_created: intent.watch_trigger_created,
        created_at: intent.created_at,
        updated_at: intent.updated_at,
    }
}

fn map_schedule_run_preview_snapshot(
    preview: ProtoScheduleRunPreviewSnapshot,
) -> ScheduleRunPreviewSnapshot {
    ScheduleRunPreviewSnapshot {
        schedule_intent_id: preview.schedule_intent_id,
        watch_trigger_id: preview.watch_trigger_id,
        workspace_id: preview.workspace_id,
        goal_id: preview.goal_id,
        action_summary: preview.action_summary,
        recurrence_summary: preview.recurrence_summary,
        timezone: preview.timezone,
        next_due_at: preview.next_due_at,
        upcoming_due_at: preview.upcoming_due_at,
        scheduler_gate_policy: preview.scheduler_gate_policy,
        scheduler_gate_reason: preview.scheduler_gate_reason,
        missed_run_policy: preview.missed_run_policy,
        missed_run_outcome: preview.missed_run_outcome,
        retry_policy: preview.retry_policy,
        retry_posture: preview.retry_posture,
        reason_code: preview.reason_code,
        blocked_reason: preview.blocked_reason,
        degraded_reason: preview.degraded_reason,
        side_effects: preview.side_effects,
        redaction_marker: preview.redaction_marker,
    }
}

fn map_goal_memory_link_snapshot(link: ProtoGoalMemoryLinkSnapshot) -> GoalMemoryLinkSnapshot {
    GoalMemoryLinkSnapshot {
        goal_memory_link_id: link.goal_memory_link_id,
        goal_id: link.goal_id,
        kind: link.kind,
        source_id: link.source_id,
        source_description: link.source_description,
    }
}

fn map_memory_evidence_snapshot(chunk: ProtoMemoryEvidenceChunkSnapshot) -> MemoryEvidenceSnapshot {
    MemoryEvidenceSnapshot {
        chunk_id: chunk.chunk_id,
        workspace_id: chunk.workspace_id,
        normalized_content: chunk.normalized_content,
        chunk_index: chunk.chunk_index,
        score: chunk.score,
        lifecycle_state: chunk.lifecycle_state,
        review_state: chunk.review_state,
        provenance: map_memory_evidence_provenance_snapshot(chunk.provenance.unwrap_or(
            ProtoMemoryEvidenceProvenanceSnapshot {
                source_kind: String::new(),
                source_identity: String::new(),
                source_session_id: String::new(),
                source_task_id: String::new(),
                source_goal_id: String::new(),
            },
        )),
    }
}

#[allow(dead_code)]
fn map_tool_diagnostics_snapshot(
    snapshot: ProtoToolDiagnosticsSnapshot,
) -> ToolDiagnosticsSnapshot {
    ToolDiagnosticsSnapshot {
        registered_tool_count: snapshot.registered_tool_count,
        visible_tool_count: snapshot.visible_tool_count,
        conflict_count: snapshot.conflict_count,
        toolsets: snapshot.toolsets,
        tools: snapshot
            .tools
            .into_iter()
            .map(map_tool_diagnostics_entry_snapshot)
            .collect(),
        conflicts: snapshot
            .conflicts
            .into_iter()
            .map(map_tool_registry_conflict_snapshot)
            .collect(),
        executable_sources: snapshot
            .executable_sources
            .into_iter()
            .map(map_executable_source_diagnostics_snapshot)
            .collect(),
        mcp_runtime: snapshot
            .mcp_runtime
            .map(map_mcp_runtime_diagnostics_snapshot),
    }
}

#[allow(dead_code)]
fn map_local_ecosystem_snapshot(snapshot: ProtoLocalEcosystemSnapshot) -> LocalEcosystemSnapshot {
    LocalEcosystemSnapshot {
        ecosystem_ready: snapshot.ecosystem_ready,
        source_count: snapshot.source_count,
        visible_tool_count: snapshot.visible_tool_count,
        hidden_tool_count: snapshot.hidden_tool_count,
        mcp_server_count: snapshot.mcp_server_count,
        skill_package_count: snapshot.skill_package_count,
        plugin_source_count: snapshot.plugin_source_count,
        invalid_count: snapshot.invalid_count,
        trust_blocked_count: snapshot.trust_blocked_count,
        credential_missing_count: snapshot.credential_missing_count,
        degraded_count: snapshot.degraded_count,
        conflicted_count: snapshot.conflicted_count,
        side_effects: snapshot.side_effects,
        next_actions: snapshot.next_actions,
        sources: snapshot
            .sources
            .into_iter()
            .map(map_ecosystem_source_snapshot)
            .collect(),
        tools: snapshot
            .tools
            .into_iter()
            .map(map_ecosystem_tool_snapshot)
            .collect(),
    }
}

#[allow(dead_code)]
fn map_ecosystem_source_snapshot(source: ProtoEcosystemSourceSnapshot) -> EcosystemSourceSnapshot {
    EcosystemSourceSnapshot {
        source_id: source.source_id,
        display_name: source.display_name,
        source_kind: source.source_kind,
        state: source.state,
        reason_code: source.reason_code,
        original_reason_code: source.original_reason_code,
        trust_state: source.trust_state,
        credential_refs: source.credential_refs,
        lifecycle_state: source.lifecycle_state,
        rollback_posture: source.rollback_posture,
        latest_evidence: source.latest_evidence,
        next_actions: source.next_actions,
        recoverable: source.recoverable,
    }
}

#[allow(dead_code)]
fn map_ecosystem_tool_snapshot(tool: ProtoEcosystemToolSnapshot) -> EcosystemToolSnapshot {
    EcosystemToolSnapshot {
        tool_name: tool.tool_name,
        source_id: tool.source_id,
        visibility: tool.visibility,
        reason_code: tool.reason_code,
        original_reason_code: tool.original_reason_code,
        requires_approval: tool.requires_approval,
        required_sandbox_capabilities: tool.required_sandbox_capabilities,
        next_actions: tool.next_actions,
    }
}

#[allow(dead_code)]
fn map_managed_runtime_status_snapshot(
    snapshot: ProtoManagedRuntimeStatusSnapshot,
) -> ManagedRuntimeStatusSnapshot {
    ManagedRuntimeStatusSnapshot {
        runtime_kind: snapshot.runtime_kind,
        enabled: snapshot.enabled,
        required_version: snapshot.required_version,
        resolution_state: snapshot.resolution_state,
        resolution_source: snapshot.resolution_source,
        reason_code: snapshot.reason_code,
        resolved_version: snapshot.resolved_version,
        path_label: snapshot.path_label,
        cache_key: snapshot.cache_key,
        checksum_state: snapshot.checksum_state,
        download_source_label: snapshot.download_source_label,
        operator_hint: snapshot.operator_hint,
        side_effects: snapshot.side_effects,
        latest_bootstrap_state: snapshot.latest_bootstrap_state,
        latest_bootstrap_reason_code: snapshot.latest_bootstrap_reason_code,
        latest_bootstrap_source: snapshot.latest_bootstrap_source,
        latest_bootstrap_cache_key: snapshot.latest_bootstrap_cache_key,
        latest_bootstrap_checksum_state: snapshot.latest_bootstrap_checksum_state,
        latest_bootstrap_download_source_label: snapshot.latest_bootstrap_download_source_label,
        latest_bootstrap_path_label: snapshot.latest_bootstrap_path_label,
    }
}

#[allow(dead_code)]
fn map_runtime_source_policy_snapshot(
    snapshot: ProtoRuntimeSourcePolicySnapshot,
) -> RuntimeSourcePolicySnapshot {
    RuntimeSourcePolicySnapshot {
        policy_id: snapshot.policy_id,
        enabled: snapshot.enabled,
        offline_mode: snapshot.offline_mode,
        rules: snapshot
            .rules
            .into_iter()
            .map(|rule| RuntimeSourcePolicyRuleSnapshot {
                source_label: rule.source_label,
                url_prefix: rule.url_prefix,
                required_checksum: rule.required_checksum,
                supported_platforms: rule.supported_platforms,
            })
            .collect(),
    }
}

#[allow(dead_code)]
fn map_dependency_preparation_snapshot(
    snapshot: ProtoDependencyPreparationSnapshot,
) -> DependencyPreparationSnapshot {
    DependencyPreparationSnapshot {
        manager: snapshot.manager,
        state: snapshot.state,
        reason_code: snapshot.reason_code,
        manifest_path_label: snapshot.manifest_path_label,
        lockfile_path_label: snapshot.lockfile_path_label,
        dependency_root_label: snapshot.dependency_root_label,
        operator_hint: snapshot.operator_hint,
    }
}

#[allow(dead_code)]
fn map_dependency_preparation_proposal(
    proposal: ProtoDependencyPreparationProposalSnapshot,
) -> DependencyPreparationProposalSnapshot {
    DependencyPreparationProposalSnapshot {
        proposal_id: proposal.proposal_id,
        manager: proposal.manager,
        state: proposal.state,
        reason_code: proposal.reason_code,
        command: proposal
            .command
            .map(|command| DependencyPreparationCommandPreviewSnapshot {
                executable: command.executable,
                args: command.args,
                working_dir_label: command.working_dir_label,
            }),
        workspace_impact_summary: proposal.workspace_impact_summary,
        required_sandbox_capabilities: proposal.required_sandbox_capabilities,
        requires_approval: proposal.requires_approval,
        run_policy: proposal.run_policy,
        review_decision: proposal.review_decision,
    }
}

#[allow(dead_code)]
fn map_runtime_cache_entry(entry: ProtoRuntimeCacheEntrySnapshot) -> RuntimeCacheEntrySnapshot {
    RuntimeCacheEntrySnapshot {
        runtime_kind: entry.runtime_kind,
        cache_key: entry.cache_key,
        required_version: entry.required_version,
        resolved_version: entry.resolved_version,
        manifest_status: entry.manifest_status,
        verification_state: entry.verification_state,
        checksum_state: entry.checksum_state,
        source_label: entry.source_label,
        path_label: entry.path_label,
        reason_code: entry.reason_code,
        operator_hint: entry.operator_hint,
    }
}

#[allow(dead_code)]
fn map_runtime_cache_prune_proposal(
    proposal: ProtoRuntimeCachePruneProposalSnapshot,
) -> RuntimeCachePruneProposalSnapshot {
    RuntimeCachePruneProposalSnapshot {
        proposal_id: proposal.proposal_id,
        dry_run: proposal.dry_run,
        entries: proposal
            .entries
            .into_iter()
            .map(map_runtime_cache_entry)
            .collect(),
        reason_code: proposal.reason_code,
        requires_operator_intent: proposal.requires_operator_intent,
    }
}

#[allow(dead_code)]
fn map_runtime_cache_cleanup_evidence(
    evidence: ProtoRuntimeCacheCleanupEvidenceSnapshot,
) -> RuntimeCacheCleanupEvidenceSnapshot {
    RuntimeCacheCleanupEvidenceSnapshot {
        proposal_id: evidence.proposal_id,
        applied: evidence.applied,
        deleted_cache_keys: evidence.deleted_cache_keys,
        skipped_cache_keys: evidence.skipped_cache_keys,
        reason_code: evidence.reason_code,
        operator_hint: evidence.operator_hint,
    }
}

#[allow(dead_code)]
fn proto_runtime_cache_prune_proposal(
    proposal: RuntimeCachePruneProposalSnapshot,
) -> ProtoRuntimeCachePruneProposalSnapshot {
    ProtoRuntimeCachePruneProposalSnapshot {
        proposal_id: proposal.proposal_id,
        dry_run: proposal.dry_run,
        entries: proposal
            .entries
            .into_iter()
            .map(proto_runtime_cache_entry)
            .collect(),
        reason_code: proposal.reason_code,
        requires_operator_intent: proposal.requires_operator_intent,
    }
}

#[allow(dead_code)]
fn proto_runtime_cache_entry(entry: RuntimeCacheEntrySnapshot) -> ProtoRuntimeCacheEntrySnapshot {
    ProtoRuntimeCacheEntrySnapshot {
        runtime_kind: entry.runtime_kind,
        cache_key: entry.cache_key,
        required_version: entry.required_version,
        resolved_version: entry.resolved_version,
        manifest_status: entry.manifest_status,
        verification_state: entry.verification_state,
        checksum_state: entry.checksum_state,
        source_label: entry.source_label,
        path_label: entry.path_label,
        reason_code: entry.reason_code,
        operator_hint: entry.operator_hint,
    }
}

#[allow(dead_code)]
fn map_executable_source_diagnostics_snapshot(
    source: zen_agent_proto::control::ExecutableSourceDiagnosticsSnapshot,
) -> ExecutableSourceDiagnosticsSnapshot {
    ExecutableSourceDiagnosticsSnapshot {
        source_kind: source.source_kind,
        source_id: source.source_id,
        source_version: source.source_version,
        display_name: source.display_name,
        enabled: source.enabled,
        state: source.state,
        reason_code: source.reason_code,
        trust_policy_ref: source.trust_policy_ref,
        required_sandbox_capabilities: source.required_sandbox_capabilities,
        requires_approval_count: source.requires_approval_count,
        tool_count: source.tool_count,
        normalized_tool_names: source.normalized_tool_names,
        required_env_names: source.required_env_names,
        required_config_keys: source.required_config_keys,
        conflict_tool_names: source.conflict_tool_names,
        conflict_source_names: source.conflict_source_names,
        next_action: source.next_action,
        lifecycle_state: source.lifecycle_state,
        latest_lifecycle_reason_code: source.latest_lifecycle_reason_code,
        latest_lifecycle_reason: source.latest_lifecycle_reason,
        recoverable: source.recoverable,
        rollback_posture: source.rollback_posture,
        latest_runtime_kind: source.latest_runtime_kind,
        latest_runtime_source: source.latest_runtime_source,
        latest_runtime_state: source.latest_runtime_state,
        latest_runtime_version: source.latest_runtime_version,
        latest_runtime_path_label: source.latest_runtime_path_label,
        latest_runtime_reason_code: source.latest_runtime_reason_code,
    }
}

#[allow(dead_code)]
fn map_mcp_runtime_diagnostics_snapshot(
    snapshot: ProtoMcpRuntimeDiagnosticsSnapshot,
) -> McpRuntimeDiagnosticsSnapshot {
    McpRuntimeDiagnosticsSnapshot {
        configured_server_count: snapshot.configured_server_count,
        active_connection_count: snapshot.active_connection_count,
        degraded_connection_count: snapshot.degraded_connection_count,
        conflict_count: snapshot.conflict_count,
        servers: snapshot
            .servers
            .into_iter()
            .map(map_mcp_server_diagnostics_snapshot)
            .collect(),
        latest_resource_read: snapshot
            .latest_resource_read
            .map(map_mcp_resource_read_outcome_snapshot),
        latest_tool_invoke: snapshot
            .latest_tool_invoke
            .map(map_mcp_tool_invoke_outcome_snapshot),
    }
}

#[allow(dead_code)]
fn map_mcp_server_diagnostics_snapshot(
    snapshot: ProtoMcpServerDiagnosticsSnapshot,
) -> McpServerDiagnosticsSnapshot {
    McpServerDiagnosticsSnapshot {
        server_id: snapshot.server_id,
        transport: snapshot.transport,
        endpoint_summary: snapshot.endpoint_summary,
        network_egress_posture: snapshot.network_egress_posture,
        tls_policy: snapshot.tls_policy,
        connection_state: snapshot.connection_state,
        catalog_state: snapshot.catalog_state,
        trust_state: snapshot.trust_state,
        read_only: snapshot.read_only,
        tool_count: snapshot.tool_count,
        resource_count: snapshot.resource_count,
        conflict_owners: snapshot.conflict_owners,
        reason_code: snapshot.reason_code,
        degraded_reason: snapshot.degraded_reason,
        latest_check_reason_code: snapshot.latest_check_reason_code,
        latest_check_message: snapshot.latest_check_message,
        latest_check_checked_at: snapshot.latest_check_checked_at,
        latest_check_transport: snapshot.latest_check_transport,
        latest_check_network_egress_posture: snapshot.latest_check_network_egress_posture,
        latest_check_tls_policy: snapshot.latest_check_tls_policy,
        latest_runtime_kind: snapshot.latest_runtime_kind,
        latest_runtime_source: snapshot.latest_runtime_source,
        latest_runtime_state: snapshot.latest_runtime_state,
        latest_runtime_version: snapshot.latest_runtime_version,
        latest_runtime_path_label: snapshot.latest_runtime_path_label,
        latest_runtime_reason_code: snapshot.latest_runtime_reason_code,
    }
}

#[allow(dead_code)]
fn map_mcp_resource_read_outcome_snapshot(
    snapshot: ProtoMcpResourceReadOutcomeSnapshot,
) -> McpResourceReadOutcomeSnapshot {
    McpResourceReadOutcomeSnapshot {
        server_id: snapshot.server_id,
        transport: snapshot.transport,
        normalized_resource_uri: snapshot.normalized_resource_uri,
        outcome: snapshot.outcome,
        original_bytes: snapshot.original_bytes,
        returned_bytes: snapshot.returned_bytes,
        truncated: snapshot.truncated,
        reason_code: snapshot.reason_code,
        truncation_reason_code: snapshot.truncation_reason_code,
    }
}

#[allow(dead_code)]
fn map_mcp_tool_invoke_outcome_snapshot(
    snapshot: ProtoMcpToolInvokeOutcomeSnapshot,
) -> McpToolInvokeOutcomeSnapshot {
    McpToolInvokeOutcomeSnapshot {
        server_id: snapshot.server_id,
        transport: snapshot.transport,
        normalized_tool_name: snapshot.normalized_tool_name,
        raw_tool_name: snapshot.raw_tool_name,
        outcome: snapshot.outcome,
        original_bytes: snapshot.original_bytes,
        returned_bytes: snapshot.returned_bytes,
        truncated: snapshot.truncated,
        reason_code: snapshot.reason_code,
        truncation_reason_code: snapshot.truncation_reason_code,
    }
}

#[allow(dead_code)]
fn map_tool_diagnostics_entry_snapshot(
    tool: ProtoToolDiagnosticsEntrySnapshot,
) -> ToolDiagnosticsEntrySnapshot {
    ToolDiagnosticsEntrySnapshot {
        name: tool.name,
        description: tool.description,
        source: tool.source,
        category: tool.category,
        scope: tool.scope,
        permission_level: tool.permission_level,
        toolset: tool.toolset,
        required_sandbox_capabilities: tool.required_sandbox_capabilities,
        requires_approval_hint: tool.requires_approval_hint,
        availability: tool.availability,
        is_high_frequency: tool.is_high_frequency,
        max_result_bytes: non_zero(tool.max_result_bytes),
        default_compaction_rule: tool.default_compaction_rule,
        concurrency_safe: tool.concurrency_safe,
        model_visible: tool.model_visible,
        visibility_reason_code: tool.visibility_reason_code,
        visibility_reason: tool.visibility_reason,
    }
}

#[allow(dead_code)]
fn map_tool_registry_conflict_snapshot(
    conflict: ProtoToolRegistryConflictSnapshot,
) -> ToolRegistryConflictSnapshot {
    ToolRegistryConflictSnapshot {
        tool_name: conflict.tool_name,
        source_names: conflict.source_names,
        reason: conflict.reason,
    }
}

fn map_memory_evidence_provenance_snapshot(
    provenance: ProtoMemoryEvidenceProvenanceSnapshot,
) -> MemoryEvidenceProvenanceSnapshot {
    MemoryEvidenceProvenanceSnapshot {
        source_kind: provenance.source_kind,
        source_identity: provenance.source_identity,
        source_session_id: provenance.source_session_id,
        source_task_id: provenance.source_task_id,
        source_goal_id: provenance.source_goal_id,
    }
}

fn map_memory_recall_citation_snapshot(
    citation: ProtoMemoryRecallCitationSnapshot,
) -> MemoryRecallCitationSnapshot {
    MemoryRecallCitationSnapshot {
        memory_id: citation.memory_id,
        scope: citation.scope,
        score: citation.score,
        reason: citation.reason,
        matched_terms: citation.matched_terms,
        title: citation.title,
        updated_at: citation.updated_at,
        degraded_reason: citation.degraded_reason,
    }
}

fn map_memory_importance_snapshot(
    record: ProtoMemoryImportanceSnapshot,
) -> MemoryImportanceSnapshot {
    MemoryImportanceSnapshot {
        workspace_id: record.workspace_id,
        memory_id: record.memory_id,
        tag: record.tag,
        signal: record.signal,
        source: record.source,
        review_state: record.review_state,
        operator_note: non_empty(record.operator_note),
        updated_at: record.updated_at,
    }
}

fn map_memory_quality_snapshot(snapshot: ProtoMemoryQualitySnapshot) -> MemoryQualitySnapshot {
    MemoryQualitySnapshot {
        workspace_id: snapshot.workspace_id,
        active_memory_count: snapshot.active_memory_count,
        archived_memory_count: snapshot.archived_memory_count,
        deposition_pending_count: snapshot.deposition_pending_count,
        deposition_accepted_count: snapshot.deposition_accepted_count,
        deposition_skipped_count: snapshot.deposition_skipped_count,
        deposition_rejected_count: snapshot.deposition_rejected_count,
        committed_importance_count: snapshot.committed_importance_count,
        skipped_deposition_rate_basis_points: memory_quality_basis_points(
            snapshot.skipped_deposition_rate,
        ),
        recall_zero_match_rate_basis_points: memory_quality_basis_points(
            snapshot.recall_zero_match_rate,
        ),
        recall_degraded_rate_basis_points: memory_quality_basis_points(
            snapshot.recall_degraded_rate,
        ),
        recall_keyword_fallback_rate_basis_points: memory_quality_basis_points(
            snapshot.recall_keyword_fallback_rate,
        ),
        recall_high_confidence_rate_basis_points: memory_quality_basis_points(
            snapshot.recall_high_confidence_rate,
        ),
        vector_candidate_readiness: snapshot.vector_candidate_readiness,
        advisory_notes: snapshot.advisory_notes,
        degraded_reason: snapshot.degraded_reason,
    }
}

fn memory_quality_basis_points(
    rate: Option<zen_agent_proto::control::MemoryQualityRateSnapshot>,
) -> u32 {
    rate.map(|rate| rate.basis_points).unwrap_or_default()
}

#[allow(dead_code)]
fn map_memory_deposition_diagnostics_snapshot(
    snapshot: ProtoMemoryDepositionDiagnosticsSnapshot,
) -> MemoryDepositionDiagnosticsSnapshot {
    MemoryDepositionDiagnosticsSnapshot {
        policy_enabled: snapshot.policy_enabled,
        archivist_mode: snapshot.archivist_mode,
        archivist_trigger: snapshot.archivist_trigger,
        archivist_preset: snapshot.archivist_preset,
        threshold_opt_in_effective: snapshot.threshold_opt_in_effective,
        threshold_turn_count: snapshot.threshold_turn_count,
        threshold_tool_call_count: snapshot.threshold_tool_call_count,
        threshold_context_pressure_basis_points: snapshot.threshold_context_pressure_basis_points,
        latest_threshold_outcome: snapshot.latest_threshold_outcome,
        latest_run_trigger: snapshot.latest_run_trigger,
        latest_run_source_sequence_start: snapshot.latest_run_source_sequence_start,
        latest_run_source_sequence_end: snapshot.latest_run_source_sequence_end,
        proposed_count: snapshot.proposed_count,
        skipped_count: snapshot.skipped_count,
        accepted_count: snapshot.accepted_count,
        degraded_count: snapshot.degraded_count,
        duplicate_count: snapshot.duplicate_count,
        latest_candidate_kind: snapshot.latest_candidate_kind,
        latest_candidate_state: snapshot.latest_candidate_state,
        latest_skip_reason: snapshot.latest_skip_reason,
        latest_degraded_reason: snapshot.latest_degraded_reason,
        latest_confidence_label: snapshot.latest_confidence_label,
        accepted_write_count: snapshot.accepted_write_count,
        accepted_write_sanitization_posture: snapshot.accepted_write_sanitization_posture,
        confidence_vs_recall_score_note: snapshot.confidence_vs_recall_score_note,
        diagnostics_degraded_reason: snapshot.diagnostics_degraded_reason,
        hygiene: snapshot.hygiene.map(map_memory_deposition_hygiene_snapshot),
    }
}

#[allow(dead_code)]
fn map_memory_deposition_hygiene_snapshot(
    snapshot: zen_agent_proto::control::MemoryDepositionHygieneSnapshot,
) -> MemoryDepositionHygieneSnapshot {
    MemoryDepositionHygieneSnapshot {
        run_retention_limit: snapshot.run_retention_limit,
        candidate_retention_limit: snapshot.candidate_retention_limit,
        duplicate_window: snapshot.duplicate_window,
        observed_run_count: snapshot.observed_run_count,
        observed_candidate_count: snapshot.observed_candidate_count,
        duplicate_count: snapshot.duplicate_count,
        latest_duplicate_reason: snapshot.latest_duplicate_reason,
        accepted_count: snapshot.accepted_count,
        accepted_sanitized_count: snapshot.accepted_sanitized_count,
        zero_accepted_run_streak: snapshot.zero_accepted_run_streak,
        misconfiguration_hints: snapshot.misconfiguration_hints,
        degraded_reason: snapshot.degraded_reason,
    }
}

#[allow(dead_code)]
fn map_memory_recall_tool_diagnostics_snapshot(
    snapshot: ProtoMemoryRecallToolDiagnosticsSnapshot,
) -> MemoryRecallToolDiagnosticsSnapshot {
    MemoryRecallToolDiagnosticsSnapshot {
        state: snapshot.state,
        reason: snapshot.reason,
        citation_count: snapshot.citation_count,
        summary: snapshot.summary,
        rendered_chars: snapshot.rendered_chars,
        diagnostics_degraded_reason: snapshot.diagnostics_degraded_reason,
        adapter_path: snapshot.adapter_path,
        candidate_count: snapshot.candidate_count,
        scored_count: snapshot.scored_count,
        post_min_score_count: snapshot.post_min_score_count,
        selected_count: snapshot.selected_count,
        zero_match_bucket: snapshot.zero_match_bucket,
        degraded_reason: snapshot.degraded_reason,
        top_result_breakdown: snapshot.top_result_breakdown,
    }
}

fn map_scheduled_automation_run_snapshot(
    run: ProtoScheduledAutomationRunSnapshot,
) -> ScheduledAutomationRunSnapshot {
    ScheduledAutomationRunSnapshot {
        scheduled_automation_run_id: run.scheduled_automation_run_id,
        workspace_id: run.workspace_id,
        goal_id: run.goal_id,
        follow_up_task_id: run.follow_up_task_id,
        watch_trigger_id: run.watch_trigger_id,
        origin_schedule_intent_id: run.origin_schedule_intent_id,
        trigger_run_count: run.trigger_run_count,
        kind: run.kind,
        state: run.state,
        dedupe_key: run.dedupe_key,
        action_summary: run.action_summary,
        autonomy_level: run.autonomy_level,
        autonomy_decision_kind: run.autonomy_decision_kind,
        scheduler_gate_policy: run.scheduler_gate_policy,
        scheduler_gate_reason: run.scheduler_gate_reason,
        prompt_guard_verdict: run.prompt_guard_verdict,
        approval_request_id: run.approval_request_id,
        delivery_attempt_id: run.delivery_attempt_id,
        tool_call_id: run.tool_call_id,
        draft_task_id: run.draft_task_id,
        audit_event_id: run.audit_event_id,
        blocked_reason: run.blocked_reason,
        degraded_reason: run.degraded_reason,
        graph_evidence_pointer: run.graph_evidence_pointer,
        created_at: run.created_at,
        updated_at: run.updated_at,
    }
}

fn map_autonomy_level_snapshot(level: ProtoAutonomyLevelSnapshot) -> AutonomyLevelSnapshot {
    AutonomyLevelSnapshot {
        workspace_id: level.workspace_id,
        level: level.level,
    }
}

fn map_delegation_scope_snapshot(scope: ProtoDelegationScopeSnapshot) -> DelegationScopeSnapshot {
    DelegationScopeSnapshot {
        delegation_scope_id: scope.delegation_scope_id,
        workspace_id: scope.workspace_id,
        goal_id: scope.goal_id,
        autonomy_level: scope.autonomy_level,
        allowed_actions: scope.allowed_actions,
        allowed_tools: scope.allowed_tools,
        allowed_channels: scope.allowed_channels,
        state: scope.state,
        grant_reason: scope.grant_reason,
        revoke_reason: scope.revoke_reason,
    }
}

fn map_autonomy_decision_snapshot(
    decision: ProtoAutonomyDecisionSnapshot,
) -> AutonomyDecisionSnapshot {
    AutonomyDecisionSnapshot {
        decision_kind: decision.decision_kind,
        action_kind: decision.action_kind,
        reason: decision.reason,
    }
}

fn map_autonomy_audit_event_snapshot(
    event: ProtoAutonomyAuditEventSnapshot,
) -> AutonomyAuditEventSnapshot {
    AutonomyAuditEventSnapshot {
        autonomy_audit_event_id: event.autonomy_audit_event_id,
        workspace_id: event.workspace_id,
        event_kind: event.event_kind,
        delegation_scope_id: event.delegation_scope_id,
        decision_kind: event.decision_kind,
        action_kind: event.action_kind,
        reason: event.reason,
        evidence: event.evidence,
    }
}

fn non_empty(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

fn non_zero(value: u32) -> Option<u32> {
    if value == 0 {
        None
    } else {
        Some(value)
    }
}

#[allow(dead_code)]
fn non_zero_i64(value: i64) -> Option<i64> {
    if value == 0 {
        None
    } else {
        Some(value)
    }
}

