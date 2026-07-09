use crate::error::ClientError;
use crate::snapshots::*;

pub async fn fetch_status_snapshot(
    endpoint: String,
) -> Result<ControlPlaneStatusSnapshot, ClientError> {
    let mut snapshot = crate::health::fetch_status_snapshot(endpoint.clone()).await?;
    snapshot.skill_packages = crate::skill::list_skill_packages(endpoint.clone()).await?;
    snapshot.remote_registries = crate::mcp::list_remote_registries(endpoint.clone()).await?;
    snapshot.remote_staged_proposals =
        crate::mcp::list_remote_registry_staged_proposals(endpoint).await?;
    Ok(snapshot)
}

pub async fn fetch_tasks_snapshot(endpoint: String) -> Result<Vec<TaskSnapshot>, ClientError> {
    crate::task::list_tasks(endpoint).await
}

pub async fn fetch_task_graphs_snapshot(
    endpoint: String,
    limit: usize,
) -> Result<Vec<TaskGraphDiagnosticsSnapshot>, ClientError> {
    crate::task::list_task_graphs(endpoint, limit).await
}

pub async fn fetch_task_graph_snapshot(
    endpoint: String,
    task_id: String,
) -> Result<Option<TaskGraphDiagnosticsSnapshot>, ClientError> {
    crate::task::get_task_graph(endpoint, task_id).await
}

pub async fn submit_prompt(
    endpoint: String,
    session_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<SubmitPromptSnapshot, ClientError> {
    crate::session::submit_prompt_with_skills(endpoint, session_id, prompt_text, skill_names).await
}

pub async fn respond_approval(
    endpoint: String,
    approval_request_id: String,
    decision: String,
    note: String,
) -> Result<ApprovalResponseSnapshot, ClientError> {
    crate::approval::respond_approval(endpoint, approval_request_id, decision, note, false).await
}

pub async fn fetch_session_diagnostics(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<SessionDiagnosticsSnapshot, ClientError> {
    crate::session::get_session_diagnostics(endpoint, session_id, after_sequence_no, limit).await
}

pub async fn fetch_task_diagnostics(
    endpoint: String,
    task_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<TaskDiagnosticsSnapshot, ClientError> {
    crate::task::get_task_diagnostics(endpoint, task_id, after_sequence_no, limit).await
}

pub async fn fetch_provider_status(
    endpoint: String,
) -> Result<ProviderStatusSnapshot, ClientError> {
    crate::provider::get_provider_status(endpoint).await
}

pub async fn fetch_mcp_authorization_status(
    endpoint: String,
    server_id: String,
) -> Result<Option<McpAuthorizationSnapshot>, ClientError> {
    crate::mcp::get_mcp_authorization_status(endpoint, server_id).await
}

pub async fn fetch_provider_profiles(
    endpoint: String,
) -> Result<Vec<ProviderProfileSnapshot>, ClientError> {
    let (_active_profile_name, profiles) =
        crate::provider::list_provider_profiles(endpoint).await?;
    Ok(profiles)
}

pub async fn fetch_external_source_trust_policies(
    endpoint: String,
) -> Result<Vec<ExternalSourceTrustPolicySnapshot>, ClientError> {
    crate::provider::list_external_source_trust_policies(endpoint).await
}

pub async fn fetch_channels(endpoint: String) -> Result<Vec<ChannelSnapshot>, ClientError> {
    crate::channel::list_channels(endpoint).await
}

pub async fn fetch_channel_thread_bindings(
    endpoint: String,
    adapter_id: Option<String>,
) -> Result<Vec<ChannelThreadBindingSnapshot>, ClientError> {
    crate::channel::list_channel_thread_bindings(endpoint, adapter_id).await
}

pub async fn fetch_channel_bindings(
    endpoint: String,
    adapter_id: Option<String>,
) -> Result<ChannelBindingsSnapshot, ClientError> {
    crate::channel::list_channel_bindings(endpoint, adapter_id).await
}

pub async fn fetch_channel_binding_decisions(
    endpoint: String,
    adapter_id: Option<String>,
    limit: usize,
) -> Result<Vec<ChannelBindingDecisionSnapshot>, ClientError> {
    crate::channel::list_channel_binding_decisions(endpoint, adapter_id, limit).await
}

pub async fn fetch_channel_ingress_diagnostics(
    endpoint: String,
    adapter_id: Option<String>,
    limit: usize,
) -> Result<Vec<ChannelIngressDiagnosticSnapshot>, ClientError> {
    crate::channel::list_channel_ingress_diagnostics(endpoint, adapter_id, limit).await
}

pub async fn fetch_channel_delivery_attempts(
    endpoint: String,
    limit: usize,
) -> Result<Vec<ChannelDeliveryAttemptSnapshot>, ClientError> {
    crate::channel::list_channel_delivery_attempts(endpoint, limit).await
}

pub async fn fetch_feishu_transport_check(
    endpoint: String,
    adapter_id: String,
) -> Result<FeishuCheckSnapshot, ClientError> {
    crate::channel::run_feishu_transport_check(endpoint, adapter_id).await
}

pub async fn fetch_autonomy_level(
    endpoint: String,
    workspace_id: String,
) -> Result<AutonomyLevelSnapshot, ClientError> {
    crate::autonomy::get_autonomy_level(endpoint, workspace_id).await
}

pub async fn fetch_delegation_scopes(
    endpoint: String,
    workspace_id: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<DelegationScopeSnapshot>, ClientError> {
    crate::autonomy::list_delegation_scopes(endpoint, workspace_id, state, limit).await
}

pub async fn fetch_autonomy_audit_events(
    endpoint: String,
    workspace_id: String,
    limit: usize,
) -> Result<Vec<AutonomyAuditEventSnapshot>, ClientError> {
    crate::autonomy::list_autonomy_audit_events(endpoint, workspace_id, limit).await
}

pub async fn fetch_stewardship_goals(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<StewardshipGoalSnapshot>, ClientError> {
    crate::stewardship::list_stewardship_goals(endpoint, state, limit).await
}

pub async fn fetch_follow_ups(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<FollowUpTaskSnapshot>, ClientError> {
    crate::stewardship::list_follow_ups(endpoint, goal_id, limit).await
}

pub async fn fetch_watch_triggers(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<WatchTriggerSnapshot>, ClientError> {
    crate::stewardship::list_watch_triggers(endpoint, goal_id, limit).await
}

pub async fn fetch_upcoming_schedules(
    endpoint: String,
    workspace_id: String,
    now: String,
    limit: usize,
) -> Result<Vec<ScheduleRunPreviewSnapshot>, ClientError> {
    crate::stewardship::list_upcoming_schedules(endpoint, workspace_id, now, limit).await
}

pub async fn fetch_goal_memory_links(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<GoalMemoryLinkSnapshot>, ClientError> {
    crate::memory::list_goal_memory_links(endpoint, goal_id, limit).await
}

pub async fn fetch_memory_evidence(
    endpoint: String,
    workspace_id: String,
    goal_id: Option<String>,
    session_id: Option<String>,
    scope: String,
    limit: usize,
) -> Result<Vec<MemoryEvidenceSnapshot>, ClientError> {
    crate::memory::list_memory_evidence(endpoint, workspace_id, goal_id, session_id, scope, limit)
        .await
}

pub async fn fetch_aggregated_diagnostics(
    endpoint: String,
    session_id: Option<String>,
    goal_id: Option<String>,
    channel_adapter_id: Option<String>,
    limit: usize,
) -> Result<AggregatedDiagnosticsSnapshot, ClientError> {
    crate::diagnostics::fetch_aggregated_diagnostics(
        endpoint,
        session_id,
        goal_id,
        channel_adapter_id,
        limit,
    )
    .await
}

pub async fn fetch_profile_facts(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<ProfileFactSnapshot>, ClientError> {
    crate::profile::list_profile_facts(endpoint, state, limit).await
}

pub async fn fetch_skill_candidates(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<SkillCandidateSnapshot>, ClientError> {
    crate::skill::list_skill_candidates(endpoint, state, limit).await
}

pub async fn fetch_learning_intents(
    endpoint: String,
    state_filter: Option<String>,
    limit: usize,
) -> Result<Vec<LearningIntentSnapshot>, ClientError> {
    crate::skill::list_learning_intents(endpoint, state_filter, limit).await
}

pub async fn fetch_skill_registry_entries(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<SkillRegistryEntrySnapshot>, ClientError> {
    crate::skill::list_skill_registry_entries(endpoint, state, limit).await
}

pub async fn watch_chat_runtime_events(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    limit: usize,
    max_batches: usize,
) -> Result<Vec<RuntimeEventSnapshot>, ClientError> {
    Ok(watch_chat_runtime_events_with_mode(
        endpoint,
        session_id,
        after_sequence_no,
        limit,
        max_batches,
        crate::chat_session::ChatEventMode::Poll,
    )
    .await?
    .events)
}

pub async fn chat_event_watcher(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    config: crate::chat_session::ChatEventLoopConfig,
) -> Result<crate::chat_session::ChatEventWatcher, ClientError> {
    crate::chat_session::ChatSessionDriver::new(endpoint, session_id)
        .watch_events(after_sequence_no, config)
        .await
}

pub async fn watch_chat_runtime_events_with_mode(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    limit: usize,
    max_batches: usize,
    event_mode: crate::chat_session::ChatEventMode,
) -> Result<crate::chat_session::ChatEventLoopBatch, ClientError> {
    let mut watcher = chat_event_watcher(
        endpoint,
        session_id,
        after_sequence_no,
        crate::chat_session::ChatEventLoopConfig {
            event_mode,
            replay_limit: limit as u32,
            batch_limit: max_batches,
            ..Default::default()
        },
    )
    .await?;
    watcher.next_batch().await
}

pub async fn fetch_chat_workflow_snapshot(
    endpoint: String,
    session_id: String,
) -> Result<ChatWorkflowSnapshot, ClientError> {
    let session =
        crate::session::fetch_session_snapshot(endpoint.clone(), session_id.clone()).await?;
    let transcript =
        crate::session::fetch_session_transcript(endpoint.clone(), session_id.clone()).await?;
    let diagnostics = crate::session::get_session_diagnostics(endpoint, session_id, 0, 64).await?;

    Ok(ChatWorkflowSnapshot {
        session,
        transcript,
        latest_task: diagnostics.latest_task,
        latest_approval: diagnostics.latest_approval,
        budget_usage: diagnostics.budget_usage,
        runtime_events: diagnostics.runtime_events,
        latest_context_pressure_state: diagnostics.latest_context_pressure_state,
        latest_context_used_units: diagnostics.latest_context_used_units,
        latest_context_max_units: diagnostics.latest_context_max_units,
        memory_recall_state: diagnostics.memory_recall_state,
        memory_recall_count: diagnostics.memory_recall_count,
        latest_memory_recall_summary: diagnostics.latest_memory_recall_summary,
        memory_recall_citations: diagnostics.memory_recall_citations,
        memory_write_state: diagnostics.memory_write_state,
        recovery_projection_state: diagnostics.recovery_projection_state,
        latest_compression_summary: diagnostics.latest_compression_summary,
        latest_provider_error_category: diagnostics.latest_provider_error_category,
        latest_provider_error_message: diagnostics.latest_provider_error_message,
        latest_provider_error_provider: diagnostics.latest_provider_error_provider,
        latest_provider_error_model: diagnostics.latest_provider_error_model,
        latest_provider_error_note: diagnostics.latest_provider_error_note,
        active_provider: diagnostics.active_provider,
        active_model: diagnostics.active_model,
        active_streaming_state: diagnostics.active_streaming_state,
        active_streaming_unsupported_reason: diagnostics.active_streaming_unsupported_reason,
        active_tool_calls_state: diagnostics.active_tool_calls_state,
        active_tool_calls_unsupported_reason: diagnostics.active_tool_calls_unsupported_reason,
        active_max_context_units: diagnostics.active_max_context_units,
        latest_tool_name: diagnostics.latest_tool_name,
        latest_tool_outcome: diagnostics.latest_tool_outcome,
        latest_tool_contract_kind: diagnostics.latest_tool_contract_kind,
        latest_tool_not_executed: diagnostics.latest_tool_not_executed,
        latest_tool_message: diagnostics.latest_tool_message,
        latest_failure_chain: diagnostics.latest_failure_chain,
        latest_stuck_reason: diagnostics.latest_stuck_reason,
        latest_recovery_path: diagnostics.latest_recovery_path,
        latest_replay_rebuild_source: diagnostics.latest_replay_rebuild_source,
        profile_context_state: diagnostics.profile_context_state,
        profile_context_count: diagnostics.profile_context_count,
    })
}
