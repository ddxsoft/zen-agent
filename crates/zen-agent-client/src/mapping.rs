#![allow(dead_code, unused_imports)]

use crate::error::ClientError;
use crate::snapshots::*;
use crate::util::{non_empty, non_zero, non_zero_i64};

use zen_agent_proto::control::{
    approval_control_client::ApprovalControlClient, autonomy_control_client::AutonomyControlClient,
    channel_control_client::ChannelControlClient,
    compatibility_control_client::CompatibilityControlClient,
    diagnostics_control_client::DiagnosticsControlClient,
    extension_control_client::ExtensionControlClient, health_control_client::HealthControlClient,
    learning_intent_control_client::LearningIntentControlClient,
    memory_evidence_control_client::MemoryEvidenceControlClient,
    profile_control_client::ProfileControlClient, provider_control_client::ProviderControlClient,
    runtime_control_client::RuntimeControlClient, session_control_client::SessionControlClient,
    skill_candidate_control_client::SkillCandidateControlClient,
    skill_lifecycle_control_client::SkillLifecycleControlClient,
    stewardship_control_client::StewardshipControlClient, task_control_client::TaskControlClient,
    ActivateScheduleIntentRequest, ActivateSkillVersionRequest,
    AggregatedDiagnosticsSnapshot as ProtoAggregatedDiagnosticsSnapshot,
    ApplyMcpRegistryDraftRequest, ApprovalRequestSnapshot as ProtoApprovalRequestSnapshot,
    ApproveChannelBindingRequest, ApproveRemoteRegistryReviewRequest, ApproveScheduleIntentRequest,
    AutonomyAuditEventSnapshot as ProtoAutonomyAuditEventSnapshot,
    AutonomyDecisionSnapshot as ProtoAutonomyDecisionSnapshot,
    AutonomyLevelSnapshot as ProtoAutonomyLevelSnapshot,
    BackgroundJobSnapshot as ProtoBackgroundJobSnapshot, BootstrapManagedRuntimeRequest,
    BudgetUsageSnapshot as ProtoBudgetUsageSnapshot,
    CanaryPromotionRecordSnapshot as ProtoCanaryPromotionRecordSnapshot, CancelChildTaskRequest,
    CancelFollowUpRequest, CancelRecurringTriggerRequest, CancelScheduleIntentRequest,
    CancelTaskGraphRequest, CancelTaskRequest,
    ChannelBindingDecisionSnapshot as ProtoChannelBindingDecisionSnapshot,
    ChannelDeliveryWorkerStatusSnapshot as ProtoChannelDeliveryWorkerStatusSnapshot,
    ChannelIdentityBindingSnapshot as ProtoChannelIdentityBindingSnapshot,
    ChannelIngressDiagnosticSnapshot as ProtoChannelIngressDiagnosticSnapshot,
    ChannelPairingChallengeSnapshot as ProtoChannelPairingChallengeSnapshot,
    ChannelSnapshot as ProtoChannelSnapshot,
    ChannelThreadBindingSnapshot as ProtoChannelThreadBindingSnapshot,
    ChannelTraceListItemSnapshot as ProtoChannelTraceListItemSnapshot,
    ChannelTraceSnapshot as ProtoChannelTraceSnapshot, CheckProviderProfileRequest,
    CloseStewardshipGoalRequest, CommitMemoryImportanceRequest,
    CompatibilityEntry as ProtoCompatibilityEntry, CreateDelegatedTaskPlanRequest,
    CreateFollowUpRequest, CreateScheduleIntentRequest, CreateStewardshipGoalRequest,
    CreateWatchTriggerRequest, DecideAutonomyRequest,
    DelegationScopeSnapshot as ProtoDelegationScopeSnapshot,
    DeliveryAttemptSnapshot as ProtoDeliveryAttemptSnapshot, DisableProfileFactRequest,
    DisableSkillRegistryEntryRequest,
    DraftFollowUpResumeSnapshot as ProtoDraftFollowUpResumeSnapshot, DraftResumeFollowUpRequest,
    EcosystemSourceSnapshot as ProtoEcosystemSourceSnapshot,
    EcosystemToolSnapshot as ProtoEcosystemToolSnapshot, EvaluateFollowUpTriggersRequest,
    ExecutableSourceLifecycleEvidence as ProtoExecutableSourceLifecycleEvidence,
    ExecutableSourceLifecycleSnapshot as ProtoExecutableSourceLifecycleSnapshot,
    ExecuteScheduledAutomationRunsRequest, ExplainFollowUpRequest,
    ExplainProfileFactReply as ProtoExplainProfileFactReply, ExplainProfileFactRequest,
    ExplainSkillPackageReply as ProtoExplainSkillPackageReply, ExplainSkillPackageRequest,
    ExportSkillPackageRequest,
    ExternalSourceTrustPolicySnapshot as ProtoExternalSourceTrustPolicySnapshot,
    FollowUpTaskSnapshot as ProtoFollowUpTaskSnapshot, GetAggregatedDiagnosticsRequest,
    GetAutonomyLevelRequest, GetCanaryPromotionAssessmentRequest,
    GetChannelDeliveryWorkerStatusRequest, GetFollowUpRequest, GetMcpAuthorizationStatusRequest,
    GetMemoryQualityRequest, GetProfileFactRequest, GetProviderStatusRequest, GetReadinessRequest,
    GetScheduleIntentRequest, GetSessionDiagnosticsRequest, GetSessionRequest,
    GetSessionShellRequest, GetSessionTranscriptRequest, GetSkillCandidateRequest,
    GetStewardshipGoalRequest, GetTaskDiagnosticsRequest, GetTaskGraphRequest, GetTaskRequest,
    GetVersionRequest, GetWorkspaceReductionMetricsRequest,
    GoalMemoryLinkSnapshot as ProtoGoalMemoryLinkSnapshot, GrantDelegationScopeRequest,
    HealthCheckRequest, ImportSkillCandidateRequest, ImportSkillPackageRequest,
    InspectExecutableSourceLifecycleRequest, InspectMcpServerRequest,
    InspectRemoteCatalogEntryRequest, InspectRemoteRegistryRequest, InspectSkillPackageRequest,
    InterruptSessionRequest,
    LearningIntentRouteResultSnapshot as ProtoLearningIntentRouteResultSnapshot,
    LearningIntentSnapshot as ProtoLearningIntentSnapshot,
    LearningIntentSourceSnapshot as ProtoLearningIntentSourceSnapshot,
    ListAutonomyAuditEventsRequest, ListCanaryPromotionAssessmentsRequest,
    ListChannelBindingDecisionsRequest, ListChannelBindingsRequest,
    ListChannelDeliveryAttemptsRequest, ListChannelIngressDiagnosticsRequest,
    ListChannelThreadBindingsRequest, ListChannelsRequest, ListCompatibilityRequest,
    ListDelegationScopesRequest, ListExtensionsRequest, ListExternalSourceTrustPoliciesRequest,
    ListFollowUpsRequest, ListGoalMemoryLinksRequest, ListLearningIntentsRequest,
    ListManagedRuntimesRequest, ListMcpServersRequest, ListMemoryEvidenceRequest,
    ListMemoryImportanceRequest, ListModelsRequest, ListProfileFactsRequest,
    ListProviderProfilesRequest, ListRememberedApprovalsRequest, ListRemoteCatalogEntriesRequest,
    ListRemoteRegistriesRequest, ListRemoteRegistryStagedProposalsRequest,
    ListScheduleIntentsRequest, ListScheduledAutomationRunsRequest, ListSkillCandidatesRequest,
    ListSkillPackagesRequest, ListSkillRegistryEntriesRequest, ListStewardshipGoalsRequest,
    ListTaskGraphsRequest, ListTasksRequest, ListUpcomingSchedulesRequest,
    ListWatchTriggersRequest, LocalEcosystemSnapshot as ProtoLocalEcosystemSnapshot,
    ManagedRuntimeStatusSnapshot as ProtoManagedRuntimeStatusSnapshot, ManualResumeFollowUpRequest,
    McpAuthorizationSnapshot as ProtoMcpAuthorizationSnapshot,
    McpResourceReadOutcomeSnapshot as ProtoMcpResourceReadOutcomeSnapshot,
    McpRuntimeDiagnosticsSnapshot as ProtoMcpRuntimeDiagnosticsSnapshot,
    McpServerAuthorizationStartSnapshot as ProtoMcpServerAuthorizationStartSnapshot,
    McpServerCheckEvidence as ProtoMcpServerCheckEvidence,
    McpServerDiagnosticsSnapshot as ProtoMcpServerDiagnosticsSnapshot,
    McpServerOperatorSnapshot as ProtoMcpServerOperatorSnapshot,
    McpToolInvokeOutcomeSnapshot as ProtoMcpToolInvokeOutcomeSnapshot,
    MemoryDepositionDiagnosticsSnapshot as ProtoMemoryDepositionDiagnosticsSnapshot,
    MemoryEvidenceChunkSnapshot as ProtoMemoryEvidenceChunkSnapshot,
    MemoryEvidenceProvenanceSnapshot as ProtoMemoryEvidenceProvenanceSnapshot,
    MemoryImportanceSnapshot as ProtoMemoryImportanceSnapshot,
    MemoryQualitySnapshot as ProtoMemoryQualitySnapshot,
    MemoryRecallCitationSnapshot as ProtoMemoryRecallCitationSnapshot,
    MemoryRecallToolDiagnosticsSnapshot as ProtoMemoryRecallToolDiagnosticsSnapshot,
    ModelDescriptor as ProtoModelDescriptor, OverrideMemoryImportanceRequest,
    PauseRecurringTriggerRequest, PollChannelTransportReply, PollChannelTransportRequest,
    PreviewScheduleRequest, ProfileFactSnapshot as ProtoProfileFactSnapshot,
    ProviderCheckEvidenceSnapshot as ProtoProviderCheckEvidenceSnapshot,
    ProviderProfileSnapshot as ProtoProviderProfileSnapshot,
    ProviderStatusSnapshot as ProtoProviderStatusSnapshot,
    ReadinessCheckSnapshot as ProtoReadinessCheckSnapshot,
    ReadinessSnapshot as ProtoReadinessSnapshot,
    ReadinessSummarySnapshot as ProtoReadinessSummarySnapshot, RebindChannelThreadRequest,
    RecallMemoryOnDemandRequest, RecordCanaryPromotionAssessmentRequest,
    ReductionMetricsRollup as ProtoReductionMetricsRollup, ReductionMetricsRollupKey,
    RefreshRemoteRegistryRequest, RejectChannelBindingRequest, RejectRemoteRegistryReviewRequest,
    RejectScheduleIntentRequest,
    RememberedApprovalDecisionSnapshot as ProtoRememberedApprovalDecisionSnapshot,
    RemoteCatalogEntryOperatorSnapshot as ProtoRemoteCatalogEntryOperatorSnapshot,
    RemoteRegistryInstallReviewSnapshot as ProtoRemoteRegistryInstallReviewSnapshot,
    RemoteRegistryRefreshSnapshot as ProtoRemoteRegistryRefreshSnapshot,
    RemoteRegistrySourceOperatorSnapshot as ProtoRemoteRegistrySourceOperatorSnapshot,
    RemoteRegistryStagedProposalSnapshot as ProtoRemoteRegistryStagedProposalSnapshot,
    ResetChannelBindingRequest, ResetProfileFactsRequest, RespondApprovalRequest,
    ResumeParentFromTaskGraphRequest, ResumeRecurringTriggerRequest, ResumeSessionRequest,
    RetireSkillRegistryEntryRequest, ReviewDelegatedTaskPlanRequest, ReviewLearningIntentRequest,
    ReviewRemoteCatalogEntryRequest, ReviewSkillCandidateRequest, RevokeDelegationScopeRequest,
    RevokeMcpAuthorizationRequest, RevokeRememberedApprovalRequest,
    RollbackSkillRegistryEntryRequest, RouteLearningIntentRequest, RunFeishuTransportCheckRequest,
    RuntimeEventSnapshot as ProtoRuntimeEventSnapshot,
    ScheduleIntentSnapshot as ProtoScheduleIntentSnapshot,
    ScheduleRunPreviewSnapshot as ProtoScheduleRunPreviewSnapshot,
    ScheduledAutomationRunSnapshot as ProtoScheduledAutomationRunSnapshot, SetAutonomyLevelRequest,
    SetChannelEnabledRequest, SetExecutableSourceLifecycleRequest, SetMcpServerEnabledRequest,
    SetSkillPackageStateReply as ProtoSetSkillPackageStateReply, SetSkillPackageStateRequest,
    SkillAuthoringDiagnosticIssue as ProtoSkillAuthoringDiagnosticIssue,
    SkillAuthoringDiagnostics as ProtoSkillAuthoringDiagnostics,
    SkillCandidateSnapshot as ProtoSkillCandidateSnapshot,
    SkillPackageExportSnapshot as ProtoSkillPackageExportSnapshot,
    SkillPackageInspectSnapshot as ProtoSkillPackageInspectSnapshot,
    SkillPackageLinkedFile as ProtoSkillPackageLinkedFile,
    SkillPackageSummary as ProtoSkillPackageSummary,
    SkillRegistryEntrySnapshot as ProtoSkillRegistryEntrySnapshot,
    SkillVersionSnapshot as ProtoSkillVersionSnapshot, StartMcpAuthorizationRequest,
    StartSessionRequest, StewardshipGoalSnapshot as ProtoStewardshipGoalSnapshot,
    SubmitChannelIngressRequest, SubmitGatewayPromptRequest, SubmitPromptRequest,
    SwitchModelRequest, SwitchProviderProfileRequest, TaskEventSnapshot as ProtoTaskEventSnapshot,
    TaskGraphChildDiagnosticsSnapshot as ProtoTaskGraphChildDiagnosticsSnapshot,
    TaskGraphDiagnosticsSnapshot as ProtoTaskGraphDiagnosticsSnapshot,
    TaskGraphResumeProjectionSnapshot as ProtoTaskGraphResumeProjectionSnapshot,
    TestChannelRequest, TestChannelTransportReply, TestChannelTransportRequest,
    TickChannelDeliveryReply, TickChannelDeliveryRequest, TickChannelTransportDeliveryReply,
    TickChannelTransportDeliveryRequest, ToolCallSnapshot as ProtoToolCallSnapshot,
    ToolDiagnosticsEntrySnapshot as ProtoToolDiagnosticsEntrySnapshot,
    ToolDiagnosticsSnapshot as ProtoToolDiagnosticsSnapshot,
    ToolRegistryConflictSnapshot as ProtoToolRegistryConflictSnapshot,
    UpsertExternalSourceTrustPolicyRequest,
    ViewSkillPackageFileReply as ProtoViewSkillPackageFileReply, ViewSkillPackageFileRequest,
    WatchSessionEventsRequest, WatchTaskEventsRequest,
    WatchTriggerSnapshot as ProtoWatchTriggerSnapshot,
};

use zen_agent_proto::control::{
    ApplyRuntimeCacheCleanupRequest, CreateDependencyPreparationProposalRequest,
    CreateRuntimeCachePruneProposalRequest,
    DependencyPreparationProposalSnapshot as ProtoDependencyPreparationProposalSnapshot,
    DependencyPreparationSnapshot as ProtoDependencyPreparationSnapshot,
    InspectDependencyPreparationRequest, InspectRuntimeCacheEntryRequest,
    ListRuntimeCacheEntriesRequest, ListRuntimeSourcePoliciesRequest,
    ReviewDependencyPreparationProposalRequest, RunDependencyPreparationProposalRequest,
    RuntimeCacheCleanupEvidenceSnapshot as ProtoRuntimeCacheCleanupEvidenceSnapshot,
    RuntimeCacheEntrySnapshot as ProtoRuntimeCacheEntrySnapshot,
    RuntimeCachePruneProposalSnapshot as ProtoRuntimeCachePruneProposalSnapshot,
    RuntimeSourcePolicySnapshot as ProtoRuntimeSourcePolicySnapshot,
    VerifyRuntimeCacheEntryRequest,
};

pub(crate) fn map_task_snapshot(task: zen_agent_proto::control::TaskSnapshot) -> TaskSnapshot {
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

pub(crate) fn map_session_snapshot(
    session: zen_agent_proto::control::GetSessionReply,
) -> SessionSnapshot {
    SessionSnapshot {
        session_id: session.session_id,
        lifecycle_state: session.lifecycle_state,
        workspace_id: session.workspace_id,
        runtime_event_count: session.runtime_event_count,
        last_event_type: session.last_event_type,
        authorization_root: session.authorization_root.into(),
        working_directory: session.working_directory.into(),
    }
}

pub(crate) fn map_session_list_item(
    item: zen_agent_proto::control::ListSessionItem,
) -> crate::snapshots::SessionListItemSnapshot {
    crate::snapshots::SessionListItemSnapshot {
        session_id: item.session_id,
        lifecycle_state: item.lifecycle_state,
        workspace_id: item.workspace_id,
        runtime_event_count: item.runtime_event_count,
        last_event_type: crate::util::non_empty(item.last_event_type),
        last_activity_at: item.last_activity_at,
        title_summary: item.title_summary,
        authorization_root: item.authorization_root.into(),
        working_directory: item.working_directory.into(),
    }
}

pub(crate) fn map_budget_usage_snapshot(budget: ProtoBudgetUsageSnapshot) -> BudgetUsageSnapshot {
    BudgetUsageSnapshot {
        session_id: budget.session_id,
        consumed_tool_units: budget.consumed_tool_units,
        max_tool_units: budget.max_tool_units,
    }
}

pub(crate) fn map_approval_snapshot(
    approval: ProtoApprovalRequestSnapshot,
) -> ApprovalRequestSnapshot {
    let sandbox_approval = map_sandbox_approval_protocol(&approval);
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
        authorization_root: approval.authorization_root,
        working_directory: approval.working_directory,
        sandbox_profile_name: approval.sandbox_profile_name,
        estimated_tool_units: approval.estimated_tool_units,
        risk_reason: approval.risk_reason,
        pattern_key: approval.pattern_key,
        operator_explanation: approval.operator_explanation,
        remembered_decision_state: approval.remembered_decision_state,
        sandbox_approval,
    }
}

fn map_sandbox_approval_protocol(
    approval: &ProtoApprovalRequestSnapshot,
) -> Option<SandboxApprovalProtocolSnapshot> {
    let present = approval.execution_summary.is_some()
        || approval.reusable_scope_summary.is_some()
        || !approval.legal_scopes.is_empty()
        || approval.requested_scope != 0
        || approval.effective_scope != 0
        || !approval.origin.is_empty()
        || approval.sandbox_readiness.is_some();
    present.then(|| SandboxApprovalProtocolSnapshot {
        execution_summary: approval
            .execution_summary
            .clone()
            .map(map_typed_approval_summary),
        reusable_scope_summary: approval
            .reusable_scope_summary
            .clone()
            .map(map_typed_approval_summary),
        legal_scopes: approval
            .legal_scopes
            .iter()
            .copied()
            .map(crate::approval::approval_scope_from_proto)
            .collect(),
        requested_scope: crate::approval::approval_scope_from_proto(approval.requested_scope),
        effective_scope: crate::approval::approval_scope_from_proto(approval.effective_scope),
        origin: approval.origin.clone(),
        sandbox_readiness: approval.sandbox_readiness.clone().map(|readiness| {
            SandboxReadinessSnapshot {
                state: readiness.state,
                blocking_reasons: readiness.blocking_reasons,
                backend: readiness.backend,
                attestation: readiness.attestation,
                authority_store_state: readiness.authority_store_state,
                audit_breaker_state: readiness.audit_breaker_state,
            }
        }),
    })
}

fn map_typed_approval_summary(
    summary: zen_agent_proto::control::TypedApprovalSummarySnapshot,
) -> TypedApprovalSummarySnapshot {
    TypedApprovalSummarySnapshot {
        safe_action: summary.safe_action,
        target: summary.target,
        workspace_id: summary.workspace_id,
        operation_family: summary.operation_family,
        risks: summary.risks,
        policy_revision: summary.policy_revision,
        backend: summary.backend,
        bounded_attestation: summary.bounded_attestation,
        resource_identity_changed: summary.resource_identity_changed,
        mounts: summary
            .mounts
            .into_iter()
            .map(|mount| ApprovalMountSnapshot {
                target: mount.target,
                access: mount.access,
            })
            .collect(),
        network_mode: summary.network_mode,
        environment_policy: summary.environment_policy.map(|policy| {
            ApprovalEnvironmentPolicySnapshot {
                name: policy.name,
                digest: policy.digest,
            }
        }),
        resource_ceilings: summary.resource_ceilings.map(|resources| {
            ApprovalResourceCeilingsSnapshot {
                memory_bytes: resources.memory_bytes,
                cpu_millis: resources.cpu_millis,
                process_count: resources.process_count,
                timeout_millis: resources.timeout_millis,
            }
        }),
        expires_at: summary.expires_at,
        execution_state: summary.execution_state,
        breaker_state: summary.breaker_state,
    }
}

pub(crate) fn map_background_job_snapshot(
    job: ProtoBackgroundJobSnapshot,
) -> BackgroundJobSnapshot {
    BackgroundJobSnapshot {
        background_job_id: job.background_job_id,
        task_id: job.task_id,
        lifecycle_state: job.lifecycle_state,
        job_type: job.job_type,
        due_at: job.due_at,
        output_json: job.output_json,
    }
}

pub(crate) fn map_runtime_event_delta_snapshot(
    event: ProtoRuntimeEventSnapshot,
) -> RuntimeEventSnapshot {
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

pub(crate) fn map_provider_status_snapshot(
    status: ProtoProviderStatusSnapshot,
) -> ProviderStatusSnapshot {
    ProviderStatusSnapshot {
        provider: status.provider,
        api_format: status.api_format,
        configured_tool_name_policy: status.configured_tool_name_policy,
        effective_tool_name_policy: status.effective_tool_name_policy,
        provider_family: status.provider_family,
        api_version: status.api_version,
        active_model: status.active_model,
        base_url: status.base_url,
        api_key_env: status.api_key_env,
        timeout_secs: status.timeout_secs,
        streaming: status.streaming,
        tool_calls: status.tool_calls,
        max_context_units: status.max_context_units,
        unsupported_feature_reason: status.unsupported_feature_reason,
        streaming_state: status.streaming_state,
        streaming_unsupported_reason: status.streaming_unsupported_reason,
        tool_calls_state: status.tool_calls_state,
        tool_calls_unsupported_reason: status.tool_calls_unsupported_reason,
        runtime_implementation: status.runtime_implementation,
        active_route_summary: status.active_route_summary,
        fallback_routes: status
            .fallback_routes
            .into_iter()
            .map(|route| ProviderRouteSummarySnapshot {
                provider: route.provider,
                model: route.model,
                route_id: route.route_id,
                api_format: route.api_format,
                streaming_state: route.streaming_state,
            })
            .collect(),
        streaming_mode: status.streaming_mode,
        catalog_validation_state: status.catalog_validation_state,
        rollback_hint: status.rollback_hint,
        latest_provider_check_status: status.latest_provider_check_status,
        latest_provider_check_reason: status.latest_provider_check_reason,
        latest_provider_fallback_summary: status.latest_provider_fallback_summary,
        latest_provider_error_category: status.latest_provider_error_category,
        latest_provider_error_message: status.latest_provider_error_message,
    }
}

pub(crate) fn map_provider_profile_snapshot(
    profile: ProtoProviderProfileSnapshot,
) -> ProviderProfileSnapshot {
    ProviderProfileSnapshot {
        profile_id: profile.profile_id,
        profile_name: profile.profile_name,
        provider: profile.provider,
        provider_family: profile.provider_family,
        api_format: profile.api_format,
        api_version: profile.api_version,
        endpoint_posture: profile.endpoint_posture,
        auth_source: profile.auth_source,
        credential_ref: profile.credential_ref,
        base_url_host_summary: profile.base_url_host_summary,
        default_model: profile.default_model,
        active_model: profile.active_model,
        allowed_model_count: profile.allowed_model_count,
        tool_calls_state: profile.tool_calls_state,
        tool_calls_unsupported_reason: profile.tool_calls_unsupported_reason,
        streaming_state: profile.streaming_state,
        streaming_unsupported_reason: profile.streaming_unsupported_reason,
        max_context_units: profile.max_context_units,
        auto_compact_threshold: profile.auto_compact_threshold,
        readiness_state: profile.readiness_state,
        trust_policy_ref: profile.trust_policy_ref,
        latest_check: profile
            .latest_check
            .map(map_provider_check_evidence_snapshot),
    }
}

pub(crate) fn map_provider_check_evidence_snapshot(
    evidence: ProtoProviderCheckEvidenceSnapshot,
) -> ProviderCheckEvidenceSnapshot {
    ProviderCheckEvidenceSnapshot {
        provider: evidence.provider,
        provider_family: evidence.provider_family,
        profile_name: evidence.profile_name,
        profile_id: evidence.profile_id,
        active_model: evidence.active_model,
        api_format: evidence.api_format,
        api_version: evidence.api_version,
        base_url_host_summary: evidence.base_url_host_summary,
        transport: evidence.transport,
        credential_ref: evidence.credential_ref,
        trust_state: evidence.trust_state,
        endpoint_posture: evidence.endpoint_posture,
        redaction_marker: evidence.redaction_marker,
        checked_at: evidence.checked_at,
        status: evidence.status,
        reason_code: evidence.reason_code,
        message: evidence.message,
    }
}

pub(crate) fn map_external_source_trust_policy_snapshot(
    policy: ProtoExternalSourceTrustPolicySnapshot,
) -> ExternalSourceTrustPolicySnapshot {
    ExternalSourceTrustPolicySnapshot {
        source_kind: policy.source_kind,
        source_id: policy.source_id,
        allowed_credential_scopes: policy.allowed_credential_scopes,
        allowed_tool_permission_levels: policy.allowed_tool_permission_levels,
        allowed_transports: policy.allowed_transports,
        allow_network_egress: policy.allow_network_egress,
        allow_local_process: policy.allow_local_process,
        secret_injection_mode: policy.secret_injection_mode,
        diagnostics_visibility: policy.diagnostics_visibility,
        approval_requirement_override: policy.approval_requirement_override,
        redaction_policy_ref: policy.redaction_policy_ref,
        readiness_state: policy.readiness_state,
    }
}

pub(crate) fn map_model_descriptor_snapshot(
    model: ProtoModelDescriptor,
) -> ModelDescriptorSnapshot {
    ModelDescriptorSnapshot {
        model: model.model,
        display_name: model.display_name,
        max_context_units: model.max_context_units,
        supports_tools: model.supports_tools,
        supports_streaming: model.supports_streaming,
        streaming_state: model.streaming_state,
        streaming_unsupported_reason: model.streaming_unsupported_reason,
        tool_calls_state: model.tool_calls_state,
        tool_calls_unsupported_reason: model.tool_calls_unsupported_reason,
    }
}

pub(crate) fn map_task_event_delta_snapshot(event: ProtoTaskEventSnapshot) -> TaskEventSnapshot {
    TaskEventSnapshot {
        task_id: String::new(),
        sequence_no: event.sequence_no,
        event_type: event.event_type,
        payload_json: event.payload_json,
        recorded_at: event.recorded_at,
    }
}

pub(crate) fn map_tool_call_snapshot(call: ProtoToolCallSnapshot) -> ToolCallSnapshot {
    ToolCallSnapshot {
        tool_call_id: call.tool_call_id,
        task_id: call.task_id,
        tool_name: call.tool_name,
        lifecycle_state: call.lifecycle_state,
        output_json: call.output_json,
    }
}

pub(crate) fn map_compatibility_entry_snapshot(
    entry: ProtoCompatibilityEntry,
) -> CompatibilityEntrySnapshot {
    CompatibilityEntrySnapshot {
        entry_id: entry.entry_id,
        legacy_surface: entry.legacy_surface,
        replacement_surface: entry.replacement_surface,
        status: entry.status,
        operator_action: entry.operator_action,
        evidence_ref: entry.evidence_ref,
    }
}

pub(crate) fn map_channel_snapshot(channel: ProtoChannelSnapshot) -> ChannelSnapshot {
    ChannelSnapshot {
        adapter_id: channel.adapter_id,
        kind: channel.kind,
        state: channel.state,
        risk_class: channel.risk_class,
        capabilities: channel.capabilities,
        channel_trace_id: channel.channel_trace_id,
        governance_decision: channel.governance_decision,
        governance_reason_code: channel.governance_reason_code,
        next_eligible_at: channel.next_eligible_at,
    }
}

pub(crate) fn map_channel_identity_binding_snapshot(
    binding: ProtoChannelIdentityBindingSnapshot,
) -> ChannelIdentityBindingSnapshot {
    ChannelIdentityBindingSnapshot {
        identity_binding_id: binding.identity_binding_id,
        adapter_id: binding.adapter_id,
        external_user_id: binding.external_user_id,
        workspace_id: binding.workspace_id,
        state: binding.state,
    }
}

pub(crate) fn map_channel_thread_binding_snapshot(
    binding: ProtoChannelThreadBindingSnapshot,
) -> ChannelThreadBindingSnapshot {
    ChannelThreadBindingSnapshot {
        thread_binding_id: binding.thread_binding_id,
        adapter_id: binding.adapter_id,
        external_thread_id: binding.external_thread_id,
        session_id: binding.session_id,
        state: binding.state,
    }
}

pub(crate) fn map_channel_binding_decision_snapshot(
    decision: ProtoChannelBindingDecisionSnapshot,
) -> ChannelBindingDecisionSnapshot {
    ChannelBindingDecisionSnapshot {
        binding_decision_id: decision.binding_decision_id,
        adapter_id: decision.adapter_id,
        external_user_id: decision.external_user_id,
        external_thread_id: decision.external_thread_id,
        decision_kind: decision.decision_kind,
        reason: decision.reason,
        operator_id: decision.operator_id,
        created_at: decision.created_at,
    }
}

pub(crate) fn map_channel_ingress_diagnostic_snapshot(
    diagnostic: ProtoChannelIngressDiagnosticSnapshot,
) -> ChannelIngressDiagnosticSnapshot {
    ChannelIngressDiagnosticSnapshot {
        ingress_diagnostic_id: diagnostic.ingress_diagnostic_id,
        adapter_id: diagnostic.adapter_id,
        external_message_id: diagnostic.external_message_id,
        external_thread_id: diagnostic.external_thread_id,
        external_user_id: diagnostic.external_user_id,
        binding_state: diagnostic.binding_state,
        duplicate_reason: diagnostic.duplicate_reason,
        out_of_order_reason: diagnostic.out_of_order_reason,
        attachment_skipped_reason: diagnostic.attachment_skipped_reason,
        payload_hash: diagnostic.payload_hash,
        cursor: diagnostic.cursor,
        received_at: diagnostic.received_at,
        normalized_at: diagnostic.normalized_at,
        binding_decision_id: diagnostic.binding_decision_id,
    }
}

pub(crate) fn map_channel_delivery_attempt_snapshot(
    attempt: ProtoDeliveryAttemptSnapshot,
) -> ChannelDeliveryAttemptSnapshot {
    ChannelDeliveryAttemptSnapshot {
        delivery_attempt_id: attempt.delivery_attempt_id,
        egress_event_id: attempt.egress_event_id,
        state: attempt.state,
        details: attempt.details,
        retry_count: attempt.retry_count,
        max_attempts: attempt.max_attempts,
        next_attempt_at: attempt.next_attempt_at,
        last_error: attempt.last_error,
        terminal_reason: attempt.terminal_reason,
        adapter_payload_hash: attempt.adapter_payload_hash,
        channel_trace_id: attempt.channel_trace_id,
        governance_decision: attempt.governance_decision,
        governance_reason_code: attempt.governance_reason_code,
        next_eligible_at: attempt.next_eligible_at,
    }
}

pub(crate) fn map_channel_pairing_challenge_snapshot(
    snapshot: ProtoChannelPairingChallengeSnapshot,
) -> ChannelPairingChallengeSnapshot {
    ChannelPairingChallengeSnapshot {
        pairing_challenge_id: snapshot.pairing_challenge_id,
        channel_trace_id: snapshot.channel_trace_id,
        adapter_id: snapshot.adapter_id,
        external_user_summary: snapshot.external_user_summary,
        external_thread_summary: snapshot.external_thread_summary,
        state: snapshot.state,
        attempt_count: snapshot.attempt_count,
        max_attempts: snapshot.max_attempts,
        expires_at: snapshot.expires_at,
        disposition: snapshot.disposition,
        reason_code: snapshot.reason_code,
    }
}

pub(crate) fn map_channel_trace_snapshot(
    snapshot: ProtoChannelTraceSnapshot,
) -> ChannelTraceSnapshot {
    ChannelTraceSnapshot {
        trace_state: snapshot.trace_state,
        channel_trace_id: snapshot.channel_trace_id,
        adapter_id: snapshot.adapter_id,
        ingress_disposition: snapshot.ingress_disposition,
        delivery_state: snapshot.delivery_state,
        governance_reason_code: snapshot.governance_reason_code,
        provider_message_id_summary: snapshot.provider_message_id_summary,
        adapter_payload_hash: snapshot.adapter_payload_hash,
    }
}

pub(crate) fn map_channel_trace_list_item_snapshot(
    snapshot: ProtoChannelTraceListItemSnapshot,
) -> ChannelTraceListItemSnapshot {
    ChannelTraceListItemSnapshot {
        channel_trace_id: snapshot.channel_trace_id,
        adapter_id: snapshot.adapter_id,
        channel_kind: snapshot.channel_kind,
        ingress_disposition: snapshot.ingress_disposition,
        delivery_state: snapshot.delivery_state,
        created_at: snapshot.created_at,
        updated_at: snapshot.updated_at,
    }
}
pub(crate) fn map_channel_delivery_tick_snapshot(
    reply: TickChannelDeliveryReply,
) -> ChannelDeliveryTickSnapshot {
    ChannelDeliveryTickSnapshot {
        processed_attempts: reply.processed_attempts,
        sent: reply.sent,
        retry_scheduled: reply.retry_scheduled,
        degraded: reply.degraded,
        failed: reply.failed,
    }
}

pub(crate) fn map_channel_delivery_worker_status_snapshot(
    status: ProtoChannelDeliveryWorkerStatusSnapshot,
) -> ChannelDeliveryWorkerStatusSnapshot {
    ChannelDeliveryWorkerStatusSnapshot {
        enabled: status.enabled,
        lease_name: status.lease_name,
        lease_acquired: status.lease_acquired,
        holder_summary: status.holder_summary,
        held_by_current_process: status.held_by_current_process,
        heartbeat_at: status.heartbeat_at,
        expires_at: status.expires_at,
        last_tick_started_at: status.last_tick_started_at,
        last_tick_finished_at: status.last_tick_finished_at,
        last_tick_result_summary: status.last_tick_result_summary,
        contention_state: status.contention_state,
        backoff_reason: status.backoff_reason,
    }
}

pub(crate) fn map_channel_transport_test_snapshot(
    reply: TestChannelTransportReply,
) -> ChannelTransportTestResultSnapshot {
    ChannelTransportTestResultSnapshot {
        adapter_id: reply.adapter_id,
        status: reply.status,
        details: reply.details,
        checked_at: reply.checked_at,
    }
}

pub(crate) fn map_channel_transport_poll_snapshot(
    reply: PollChannelTransportReply,
) -> ChannelTransportPollSnapshot {
    ChannelTransportPollSnapshot {
        adapter_id: reply.adapter_id,
        cursor: reply.cursor,
        next_cursor: reply.next_cursor,
        polled_messages: reply.polled_messages,
        accepted_messages: reply.accepted_messages,
        review_needed: reply.review_needed,
        duplicate_messages: reply.duplicate_messages,
        degraded_reason: reply.degraded_reason,
    }
}

pub(crate) fn map_channel_transport_delivery_tick_snapshot(
    reply: TickChannelTransportDeliveryReply,
) -> ChannelDeliveryTickSnapshot {
    ChannelDeliveryTickSnapshot {
        processed_attempts: reply.processed_attempts,
        sent: reply.sent,
        retry_scheduled: reply.retry_scheduled,
        degraded: reply.degraded,
        failed: reply.failed,
    }
}

pub(crate) fn map_stewardship_goal_snapshot(
    goal: ProtoStewardshipGoalSnapshot,
) -> StewardshipGoalSnapshot {
    StewardshipGoalSnapshot {
        goal_id: goal.goal_id,
        title: goal.title,
        state: goal.state,
        success_criteria: goal.success_criteria,
        stewardship_scope: goal.stewardship_scope,
    }
}

pub(crate) fn map_follow_up_snapshot(follow_up: ProtoFollowUpTaskSnapshot) -> FollowUpTaskSnapshot {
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

pub(crate) fn map_watch_trigger_snapshot(
    trigger: ProtoWatchTriggerSnapshot,
) -> WatchTriggerSnapshot {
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

pub(crate) fn map_schedule_intent_snapshot(
    intent: ProtoScheduleIntentSnapshot,
) -> ScheduleIntentSnapshot {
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

pub(crate) fn map_schedule_run_preview_snapshot(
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

pub(crate) fn map_goal_memory_link_snapshot(
    link: ProtoGoalMemoryLinkSnapshot,
) -> GoalMemoryLinkSnapshot {
    GoalMemoryLinkSnapshot {
        goal_memory_link_id: link.goal_memory_link_id,
        goal_id: link.goal_id,
        kind: link.kind,
        source_id: link.source_id,
        source_description: link.source_description,
    }
}

pub(crate) fn map_memory_evidence_snapshot(
    chunk: ProtoMemoryEvidenceChunkSnapshot,
) -> MemoryEvidenceSnapshot {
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

pub(crate) fn map_tool_diagnostics_snapshot(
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

pub(crate) fn map_local_ecosystem_snapshot(
    snapshot: ProtoLocalEcosystemSnapshot,
) -> LocalEcosystemSnapshot {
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

pub(crate) fn map_ecosystem_source_snapshot(
    source: ProtoEcosystemSourceSnapshot,
) -> EcosystemSourceSnapshot {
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

pub(crate) fn map_ecosystem_tool_snapshot(
    tool: ProtoEcosystemToolSnapshot,
) -> EcosystemToolSnapshot {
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

pub(crate) fn map_managed_runtime_status_snapshot(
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

pub(crate) fn map_runtime_source_policy_snapshot(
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

pub(crate) fn map_dependency_preparation_snapshot(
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

pub(crate) fn map_dependency_preparation_proposal(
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

pub(crate) fn map_runtime_cache_entry(
    entry: ProtoRuntimeCacheEntrySnapshot,
) -> RuntimeCacheEntrySnapshot {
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

pub(crate) fn map_runtime_cache_prune_proposal(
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

pub(crate) fn map_runtime_cache_cleanup_evidence(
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

pub(crate) fn proto_runtime_cache_prune_proposal(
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

pub(crate) fn map_executable_source_diagnostics_snapshot(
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

pub(crate) fn map_mcp_runtime_diagnostics_snapshot(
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

pub(crate) fn map_mcp_server_diagnostics_snapshot(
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

pub(crate) fn map_mcp_server_check_evidence(
    evidence: ProtoMcpServerCheckEvidence,
) -> McpServerCheckEvidenceSnapshot {
    McpServerCheckEvidenceSnapshot {
        evidence_id: evidence.evidence_id,
        workspace_id: evidence.workspace_id,
        server_id: evidence.server_id,
        config_digest: evidence.config_digest,
        runtime_state: evidence.runtime_state,
        reason_code: evidence.reason_code,
        message: evidence.message,
        credential_refs: evidence.credential_refs,
        trust_state: evidence.trust_state,
        startup_result: evidence.startup_result,
        timeout_ms: evidence.timeout_ms,
        tool_count: evidence.tool_count,
        resource_count: evidence.resource_count,
        degraded_resource_count: evidence.degraded_resource_count,
        degraded_tool_count: evidence.degraded_tool_count,
        transport: evidence.transport,
        endpoint_summary: evidence.endpoint_summary,
        network_egress_posture: evidence.network_egress_posture,
        tls_policy: evidence.tls_policy,
        response_byte_bound: evidence.response_byte_bound,
        transport_error_category: evidence.transport_error_category,
        redaction_marker: evidence.redaction_marker,
        checked_at: evidence.checked_at,
        runtime_kind: evidence.runtime_kind,
        runtime_source: evidence.runtime_source,
        runtime_resolution_state: evidence.runtime_resolution_state,
        runtime_version: evidence.runtime_version,
        runtime_path_label: evidence.runtime_path_label,
        runtime_reason_code: evidence.runtime_reason_code,
    }
}

pub(crate) fn map_mcp_server_operator_snapshot(
    snapshot: ProtoMcpServerOperatorSnapshot,
) -> McpServerOperatorSnapshot {
    McpServerOperatorSnapshot {
        server_id: snapshot.server_id,
        display_name: snapshot.display_name,
        enabled: snapshot.enabled,
        transport: snapshot.transport,
        endpoint_summary: snapshot.endpoint_summary,
        network_egress_posture: snapshot.network_egress_posture,
        tls_policy: snapshot.tls_policy,
        runtime_state: snapshot.runtime_state,
        reason_code: snapshot.reason_code,
        config_digest: snapshot.config_digest,
        startup_policy: snapshot.startup_policy,
        read_only: snapshot.read_only,
        operator_attest_read_only: snapshot.operator_attest_read_only,
        read_only_source: snapshot.read_only_source,
        credential_refs: snapshot.credential_refs,
        trust_state: snapshot.trust_state,
        allowed_tool_name_prefixes: snapshot.allowed_tool_name_prefixes,
        allowed_resource_uri_prefixes: snapshot.allowed_resource_uri_prefixes,
        latest_check: snapshot.latest_check.map(map_mcp_server_check_evidence),
        next_action: snapshot.next_action,
        runtime_kind: snapshot.runtime_kind,
        runtime_source: snapshot.runtime_source,
        runtime_resolution_state: snapshot.runtime_resolution_state,
        runtime_version: snapshot.runtime_version,
        runtime_path_label: snapshot.runtime_path_label,
        runtime_reason_code: snapshot.runtime_reason_code,
        authorization_state: snapshot.authorization_state,
        authorization_reason_code: snapshot.authorization_reason_code,
        authorization_expiry: snapshot.authorization_expiry,
        authorization_redaction_marker: snapshot.authorization_redaction_marker,
    }
}

pub(crate) fn map_mcp_authorization_start(
    snapshot: ProtoMcpServerAuthorizationStartSnapshot,
) -> McpServerAuthorizationStartSnapshot {
    McpServerAuthorizationStartSnapshot {
        server_id: snapshot.server_id,
        job_id: snapshot.job_id,
        verification_uri: snapshot.verification_uri,
        user_code: snapshot.user_code,
        expires_at: snapshot.expires_at,
        poll_interval_secs: snapshot.poll_interval_secs,
        state: snapshot.state,
        reason_code: snapshot.reason_code,
        redaction_marker: snapshot.redaction_marker,
        grant_type: snapshot.grant_type,
        authorization_url: snapshot.authorization_url,
        redirect_uri: snapshot.redirect_uri,
        callback_address: snapshot.callback_address,
        binding_digest: snapshot.binding_digest,
    }
}

pub(crate) fn map_mcp_authorization_status(
    snapshot: ProtoMcpAuthorizationSnapshot,
) -> McpAuthorizationSnapshot {
    McpAuthorizationSnapshot {
        server_id: snapshot.server_id,
        state: snapshot.state,
        reason_code: snapshot.reason_code,
        job_id: snapshot.job_id,
        job_state: snapshot.job_state,
        next_action: snapshot.next_action,
        redaction_marker: snapshot.redaction_marker,
        grant_type: snapshot.grant_type,
        binding_digest: snapshot.binding_digest,
    }
}

pub(crate) fn map_remote_registry_refresh_snapshot(
    snapshot: ProtoRemoteRegistryRefreshSnapshot,
) -> RemoteRegistryRefreshSnapshot {
    RemoteRegistryRefreshSnapshot {
        evidence_id: snapshot.evidence_id,
        registry_id: snapshot.registry_id,
        transport: snapshot.transport,
        reason_code: snapshot.reason_code,
        index_url_summary: snapshot.index_url_summary,
        entry_count: snapshot.entry_count,
        blocked_entry_count: snapshot.blocked_entry_count,
        degraded_entry_count: snapshot.degraded_entry_count,
        redaction_marker: snapshot.redaction_marker,
        refreshed_at: snapshot.refreshed_at,
    }
}

pub(crate) fn map_remote_registry_source_operator_snapshot(
    snapshot: ProtoRemoteRegistrySourceOperatorSnapshot,
) -> RemoteRegistrySourceOperatorSnapshot {
    RemoteRegistrySourceOperatorSnapshot {
        registry_id: snapshot.registry_id,
        display_name: snapshot.display_name,
        enabled: snapshot.enabled,
        transport: snapshot.transport,
        index_url_summary: snapshot.index_url_summary,
        trust_policy_ref: snapshot.trust_policy_ref,
        credential_ref: snapshot.credential_ref,
        latest_refresh_reason_code: snapshot.latest_refresh_reason_code,
        latest_refresh_entry_count: snapshot.latest_refresh_entry_count,
        latest_refresh_blocked_entry_count: snapshot.latest_refresh_blocked_entry_count,
        redaction_marker: snapshot.redaction_marker,
        next_action: snapshot.next_action,
    }
}

pub(crate) fn map_remote_catalog_entry_operator_snapshot(
    snapshot: ProtoRemoteCatalogEntryOperatorSnapshot,
) -> RemoteCatalogEntryOperatorSnapshot {
    RemoteCatalogEntryOperatorSnapshot {
        registry_id: snapshot.registry_id,
        entry_id: snapshot.entry_id,
        kind: snapshot.kind,
        state: snapshot.state,
        name: snapshot.name,
        summary: snapshot.summary,
        publisher: snapshot.publisher,
        version: snapshot.version,
        digest_algorithm: snapshot.digest_algorithm,
        digest: snapshot.digest,
        license: snapshot.license,
        capability_declarations: snapshot.capability_declarations,
        required_credentials: snapshot.required_credentials,
        required_transports: snapshot.required_transports,
        declared_tools: snapshot.declared_tools,
        declared_resources: snapshot.declared_resources,
        sandbox_projection: snapshot.sandbox_projection,
        approval_projection: snapshot.approval_projection,
        budget_projection: snapshot.budget_projection,
        compatibility_warnings: snapshot.compatibility_warnings,
        reason_code: snapshot.reason_code,
        redaction_marker: snapshot.redaction_marker,
    }
}

pub(crate) fn map_remote_registry_install_review_snapshot(
    snapshot: ProtoRemoteRegistryInstallReviewSnapshot,
) -> RemoteRegistryInstallReviewSnapshot {
    RemoteRegistryInstallReviewSnapshot {
        review_id: snapshot.review_id,
        registry_id: snapshot.registry_id,
        entry_id: snapshot.entry_id,
        entry_kind: snapshot.entry_kind,
        entry_name: snapshot.entry_name,
        entry_version: snapshot.entry_version,
        publisher: snapshot.publisher,
        digest_algorithm: snapshot.digest_algorithm,
        digest: snapshot.digest,
        license: snapshot.license,
        capability_declarations: snapshot.capability_declarations,
        required_credentials: snapshot.required_credentials,
        required_transports: snapshot.required_transports,
        sandbox_projection: snapshot.sandbox_projection,
        approval_projection: snapshot.approval_projection,
        budget_projection: snapshot.budget_projection,
        compatibility_warnings: snapshot.compatibility_warnings,
        target_kind: snapshot.target_kind,
        target_summary: snapshot.target_summary,
        stageable: snapshot.stageable,
        decision: snapshot.decision,
        reason_code: snapshot.reason_code,
        reviewed_by: snapshot.reviewed_by,
        review_note: snapshot.review_note,
        created_at: snapshot.created_at,
        decided_at: snapshot.decided_at,
        redaction_marker: snapshot.redaction_marker,
    }
}

pub(crate) fn map_remote_registry_staged_proposal_snapshot(
    snapshot: ProtoRemoteRegistryStagedProposalSnapshot,
) -> RemoteRegistryStagedProposalSnapshot {
    RemoteRegistryStagedProposalSnapshot {
        proposal_id: snapshot.proposal_id,
        review_id: snapshot.review_id,
        registry_id: snapshot.registry_id,
        entry_id: snapshot.entry_id,
        source_digest_algorithm: snapshot.source_digest_algorithm,
        source_digest: snapshot.source_digest,
        target_kind: snapshot.target_kind,
        target_summary: snapshot.target_summary,
        state: snapshot.state,
        next_action: snapshot.next_action,
        created_at: snapshot.created_at,
        redaction_marker: snapshot.redaction_marker,
    }
}

pub(crate) fn map_executable_source_lifecycle_evidence(
    evidence: ProtoExecutableSourceLifecycleEvidence,
) -> ExecutableSourceLifecycleEvidenceSnapshot {
    ExecutableSourceLifecycleEvidenceSnapshot {
        evidence_id: evidence.evidence_id,
        workspace_id: evidence.workspace_id,
        source_kind: evidence.source_kind,
        source_id: evidence.source_id,
        tool_names: evidence.tool_names,
        action: evidence.action,
        previous_state: evidence.previous_state,
        next_state: evidence.next_state,
        reason_code: evidence.reason_code,
        reason: evidence.reason,
        operator_intent_id: evidence.operator_intent_id,
        trust_state: evidence.trust_state,
        credential_refs: evidence.credential_refs,
        manifest_digest: evidence.manifest_digest,
        tool_metadata_digest: evidence.tool_metadata_digest,
        rollback_posture: evidence.rollback_posture,
        next_action: evidence.next_action,
        recorded_at: evidence.recorded_at,
    }
}

pub(crate) fn map_executable_source_lifecycle_snapshot(
    snapshot: ProtoExecutableSourceLifecycleSnapshot,
) -> ExecutableSourceLifecycleSnapshot {
    ExecutableSourceLifecycleSnapshot {
        source_kind: snapshot.source_kind,
        source_id: snapshot.source_id,
        state: snapshot.state,
        recoverable: snapshot.recoverable,
        rollback_posture: snapshot.rollback_posture,
        latest_transition: snapshot
            .latest_transition
            .map(map_executable_source_lifecycle_evidence),
        next_action: snapshot.next_action,
    }
}

pub(crate) fn map_mcp_resource_read_outcome_snapshot(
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

pub(crate) fn map_mcp_tool_invoke_outcome_snapshot(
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

pub(crate) fn map_tool_diagnostics_entry_snapshot(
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

pub(crate) fn map_tool_registry_conflict_snapshot(
    conflict: ProtoToolRegistryConflictSnapshot,
) -> ToolRegistryConflictSnapshot {
    ToolRegistryConflictSnapshot {
        tool_name: conflict.tool_name,
        source_names: conflict.source_names,
        reason: conflict.reason,
    }
}

pub(crate) fn map_memory_evidence_provenance_snapshot(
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

pub(crate) fn map_memory_recall_citation_snapshot(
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

pub(crate) fn map_memory_importance_snapshot(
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

pub(crate) fn map_memory_quality_snapshot(
    snapshot: ProtoMemoryQualitySnapshot,
) -> MemoryQualitySnapshot {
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

pub(crate) fn map_memory_deposition_diagnostics_snapshot(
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

pub(crate) fn map_memory_deposition_hygiene_snapshot(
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

pub(crate) fn map_memory_recall_tool_diagnostics_snapshot(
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

pub(crate) fn map_aggregated_diagnostics_snapshot(
    snapshot: ProtoAggregatedDiagnosticsSnapshot,
) -> AggregatedDiagnosticsSnapshot {
    AggregatedDiagnosticsSnapshot {
        scope_kind: snapshot.scope_kind,
        session_id: non_empty(snapshot.session_id),
        goal_id: non_empty(snapshot.goal_id),
        channel_adapter_id: non_empty(snapshot.channel_adapter_id),
        active_goal_id: non_empty(snapshot.active_goal_id),
        latest_task_id: non_empty(snapshot.latest_task_id),
        latest_channel_adapter_id: non_empty(snapshot.latest_channel_adapter_id),
        latest_channel_thread_id: non_empty(snapshot.latest_channel_thread_id),
        latest_channel_message_id: non_empty(snapshot.latest_channel_message_id),
        latest_channel_delivery_state: non_empty(snapshot.latest_channel_delivery_state),
        latest_autonomy_decision_kind: non_empty(snapshot.latest_autonomy_decision_kind),
        latest_draft_status: non_empty(snapshot.latest_draft_status),
        latest_draft_task_id: non_empty(snapshot.latest_draft_task_id),
        follow_up_count: snapshot.follow_up_count,
        ready_follow_up_count: snapshot.ready_follow_up_count,
        watch_trigger_count: snapshot.watch_trigger_count,
        goal_memory_link_count: snapshot.goal_memory_link_count,
        memory_evidence_chunk_count: snapshot.memory_evidence_chunk_count,
        memory_evidence_pending_review_count: snapshot.memory_evidence_pending_review_count,
        latest_memory_evidence_chunk_id: non_empty(snapshot.latest_memory_evidence_chunk_id),
        latest_memory_evidence_source_kind: non_empty(snapshot.latest_memory_evidence_source_kind),
        latest_memory_evidence_lifecycle_state: non_empty(
            snapshot.latest_memory_evidence_lifecycle_state,
        ),
        memory_evidence_degraded_reason: non_empty(snapshot.memory_evidence_degraded_reason),
        learning_intent_count: snapshot.learning_intent_count,
        pending_learning_intent_count: snapshot.pending_learning_intent_count,
        latest_learning_intent_kind: non_empty(snapshot.latest_learning_intent_kind),
        latest_learning_intent_state: non_empty(snapshot.latest_learning_intent_state),
        latest_learning_route_target: non_empty(snapshot.latest_learning_route_target),
        learning_degraded_reason: non_empty(snapshot.learning_degraded_reason),
        latest_prompt_guard_verdict: non_empty(snapshot.latest_prompt_guard_verdict),
        latest_prompt_guard_reason_code: non_empty(snapshot.latest_prompt_guard_reason_code),
        latest_tool_compaction_rule_id: non_empty(snapshot.latest_tool_compaction_rule_id),
        latest_tool_compaction_original_bytes: non_zero(
            snapshot.latest_tool_compaction_original_bytes,
        ),
        latest_tool_compaction_compacted_bytes: non_zero(
            snapshot.latest_tool_compaction_compacted_bytes,
        ),
        latest_tool_compaction_reason: non_empty(snapshot.latest_tool_compaction_reason),
        tool_compaction_degraded_reason: non_empty(snapshot.tool_compaction_degraded_reason),
        tool_registered_count: snapshot.tool_registered_count,
        tool_visible_count: snapshot.tool_visible_count,
        tool_conflict_count: snapshot.tool_conflict_count,
        toolsets: snapshot.toolsets,
        schedule_intent_count: snapshot.schedule_intent_count,
        pending_schedule_intent_count: snapshot.pending_schedule_intent_count,
        latest_schedule_intent_id: non_empty(snapshot.latest_schedule_intent_id),
        latest_schedule_intent_state: non_empty(snapshot.latest_schedule_intent_state),
        latest_schedule_next_due_at: non_empty(snapshot.latest_schedule_next_due_at),
        schedule_intent_degraded_reason: non_empty(snapshot.schedule_intent_degraded_reason),
        recurring_trigger_count: snapshot.recurring_trigger_count,
        due_recurring_trigger_count: snapshot.due_recurring_trigger_count,
        latest_recurring_trigger_id: non_empty(snapshot.latest_recurring_trigger_id),
        latest_recurring_next_due_at: non_empty(snapshot.latest_recurring_next_due_at),
        latest_recurring_last_fired_at: non_empty(snapshot.latest_recurring_last_fired_at),
        latest_scheduler_gate_policy: non_empty(snapshot.latest_scheduler_gate_policy),
        latest_scheduler_gate_reason: non_empty(snapshot.latest_scheduler_gate_reason),
        recurring_trigger_degraded_reason: non_empty(snapshot.recurring_trigger_degraded_reason),
        scheduled_automation_run_count: snapshot.scheduled_automation_run_count,
        latest_scheduled_automation_run_id: non_empty(snapshot.latest_scheduled_automation_run_id),
        latest_scheduled_automation_state: non_empty(snapshot.latest_scheduled_automation_state),
        latest_scheduled_automation_kind: non_empty(snapshot.latest_scheduled_automation_kind),
        latest_scheduled_automation_autonomy_decision_kind: non_empty(
            snapshot.latest_scheduled_automation_autonomy_decision_kind,
        ),
        latest_scheduled_automation_delivery_attempt_id: non_empty(
            snapshot.latest_scheduled_automation_delivery_attempt_id,
        ),
        latest_scheduled_automation_tool_call_id: non_empty(
            snapshot.latest_scheduled_automation_tool_call_id,
        ),
        latest_scheduled_automation_approval_request_id: non_empty(
            snapshot.latest_scheduled_automation_approval_request_id,
        ),
        scheduled_automation_degraded_reason: non_empty(
            snapshot.scheduled_automation_degraded_reason,
        ),
        degraded_sections: snapshot.degraded_sections,
        goal_memory_links: snapshot
            .goal_memory_links
            .into_iter()
            .map(map_goal_memory_link_snapshot)
            .collect(),
    }
}

pub(crate) fn map_reduction_metrics_rollup_snapshot(
    snapshot: ProtoReductionMetricsRollup,
) -> ReductionMetricsRollupSnapshot {
    ReductionMetricsRollupSnapshot {
        workspace_id: snapshot.workspace_id,
        policy_digest: snapshot.policy_digest,
        policy_source: snapshot.policy_source,
        provider: snapshot.provider,
        model: snapshot.model,
        effective_max_context_units: snapshot.effective_max_context_units,
        invocation_kind: snapshot.invocation_kind,
        sample_schema_revision: snapshot.sample_schema_revision,
        window_start_unix_secs: snapshot.window_start_unix_secs,
        window_end_unix_secs: snapshot.window_end_unix_secs,
        eligible_invocation_count: snapshot.eligible_invocation_count,
        apply_success_count: snapshot.apply_success_count,
        noop_count: snapshot.noop_count,
        context_exhausted_count: snapshot.context_exhausted_count,
        compaction_disabled_count: snapshot.compaction_disabled_count,
        replay_baseline_skip_count: snapshot.replay_baseline_skip_count,
        degraded_reason_nonzero_count: snapshot.degraded_reason_nonzero_count,
        llm_attempt_count: snapshot.llm_attempt_count,
        llm_breaker_open_count: snapshot.llm_breaker_open_count,
        llm_validation_failure_count: snapshot.llm_validation_failure_count,
        llm_provider_timeout_count: snapshot.llm_provider_timeout_count,
        effective_units_ratio_p95_x100: snapshot.effective_units_ratio_p95_x100,
        insufficient_data: snapshot.insufficient_data,
        insufficient_data_reason: snapshot
            .insufficient_data_reason
            .filter(|reason| !reason.is_empty()),
    }
}

pub(crate) fn map_reduction_metrics_rollup_key(
    key: ReductionMetricsRollupKeySnapshot,
) -> ReductionMetricsRollupKey {
    ReductionMetricsRollupKey {
        workspace_id: key.workspace_id,
        policy_digest: key.policy_digest,
        policy_source: key.policy_source,
        provider: key.provider,
        model: key.model,
        effective_max_context_units: key.effective_max_context_units,
        invocation_kind: key.invocation_kind,
        sample_schema_revision: key.sample_schema_revision,
    }
}

pub(crate) fn map_canary_promotion_record_snapshot(
    snapshot: ProtoCanaryPromotionRecordSnapshot,
) -> CanaryPromotionRecordSnapshot {
    CanaryPromotionRecordSnapshot {
        record_id: snapshot.record_id,
        workspace_id: snapshot.workspace_id,
        baseline_policy_digest: snapshot.baseline_policy_digest,
        canary_policy_digest: snapshot.canary_policy_digest,
        baseline_policy_source: snapshot.baseline_policy_source,
        canary_policy_source: snapshot.canary_policy_source,
        provider: snapshot.provider,
        model: snapshot.model,
        effective_max_context_units: snapshot.effective_max_context_units,
        invocation_kind: snapshot.invocation_kind,
        sample_schema_revision: snapshot.sample_schema_revision,
        baseline_window_start_unix_secs: snapshot.baseline_window_start_unix_secs,
        baseline_window_end_unix_secs: snapshot.baseline_window_end_unix_secs,
        canary_window_start_unix_secs: snapshot.canary_window_start_unix_secs,
        canary_window_end_unix_secs: snapshot.canary_window_end_unix_secs,
        baseline_eligible_invocation_count: snapshot.baseline_eligible_invocation_count,
        canary_eligible_invocation_count: snapshot.canary_eligible_invocation_count,
        baseline_context_exhausted_rate_bps: snapshot.baseline_context_exhausted_rate_bps,
        canary_context_exhausted_rate_bps: snapshot.canary_context_exhausted_rate_bps,
        baseline_compaction_disabled_rate_bps: snapshot.baseline_compaction_disabled_rate_bps,
        canary_compaction_disabled_rate_bps: snapshot.canary_compaction_disabled_rate_bps,
        baseline_replay_baseline_skip_rate_bps: snapshot.baseline_replay_baseline_skip_rate_bps,
        canary_replay_baseline_skip_rate_bps: snapshot.canary_replay_baseline_skip_rate_bps,
        baseline_llm_attempt_count: snapshot.baseline_llm_attempt_count,
        canary_llm_attempt_count: snapshot.canary_llm_attempt_count,
        baseline_llm_breaker_open_count: snapshot.baseline_llm_breaker_open_count,
        canary_llm_breaker_open_count: snapshot.canary_llm_breaker_open_count,
        baseline_llm_validation_failure_count: snapshot.baseline_llm_validation_failure_count,
        canary_llm_validation_failure_count: snapshot.canary_llm_validation_failure_count,
        baseline_llm_provider_timeout_count: snapshot.baseline_llm_provider_timeout_count,
        canary_llm_provider_timeout_count: snapshot.canary_llm_provider_timeout_count,
        baseline_pressure_p95_x100: snapshot.baseline_pressure_p95_x100,
        canary_pressure_p95_x100: snapshot.canary_pressure_p95_x100,
        pressure_improvement_x100: snapshot.pressure_improvement_x100,
        degraded_reason_nonzero: snapshot.degraded_reason_nonzero,
        slo_verdict: snapshot.slo_verdict,
        insufficient_data_reason: snapshot
            .insufficient_data_reason
            .filter(|reason| !reason.is_empty()),
        rollback_owner: snapshot.rollback_owner,
        operator_note: snapshot.operator_note.filter(|note| !note.is_empty()),
        recorded_at_unix_secs: snapshot.recorded_at_unix_secs,
    }
}

pub(crate) fn map_readiness_snapshot(snapshot: ProtoReadinessSnapshot) -> ReadinessSnapshot {
    ReadinessSnapshot {
        snapshot_id: snapshot.snapshot_id,
        generated_at: snapshot.generated_at,
        workspace_id: snapshot.workspace_id,
        session_id: non_empty(snapshot.session_id.unwrap_or_default()),
        overall_state: snapshot.overall_state,
        checks: snapshot
            .checks
            .into_iter()
            .map(map_readiness_check_snapshot)
            .collect(),
        summary: snapshot
            .summary
            .map(map_readiness_summary_snapshot)
            .unwrap_or_default(),
        next_actions: snapshot.next_actions,
        side_effects: snapshot.side_effects,
    }
}

pub(crate) fn map_knowledge_source_snapshot(
    source: zen_agent_proto::control::KnowledgeConfigSourceSnapshot,
) -> crate::snapshots::KnowledgeSourceSnapshot {
    crate::snapshots::KnowledgeSourceSnapshot {
        backend_id: source.backend_id,
        source_scope: source.source_scope,
        source_label: source.source_label,
        state: source.state,
        final_source: source.final_source,
        shadowed_sources: source.shadowed_sources,
        enabled: source.enabled,
        required: source.required,
        prompt_retrieval: source.prompt_retrieval,
        reason_code: source.reason_code,
    }
}

pub(crate) fn map_knowledge_check_snapshot(
    check: zen_agent_proto::control::KnowledgeCheckEvidenceSnapshot,
) -> Result<crate::snapshots::KnowledgeCheckSnapshot, crate::ClientError> {
    if check.backend_id.trim().is_empty() {
        return Err(invalid_knowledge_response("missing check backend_id"));
    }
    let state = match zen_agent_proto::control::KnowledgeCheckStateValue::try_from(check.state) {
        Ok(zen_agent_proto::control::KnowledgeCheckStateValue::KnowledgeCheckStateUnspecified) => {
            "unspecified".to_owned()
        }
        Ok(zen_agent_proto::control::KnowledgeCheckStateValue::KnowledgeCheckStateReady) => {
            "ready".to_owned()
        }
        Ok(zen_agent_proto::control::KnowledgeCheckStateValue::KnowledgeCheckStateDegraded) => {
            "degraded".to_owned()
        }
        Ok(zen_agent_proto::control::KnowledgeCheckStateValue::KnowledgeCheckStateBlocked) => {
            "blocked".to_owned()
        }
        Err(_) => format!("unknown({})", check.state),
    };
    Ok(crate::snapshots::KnowledgeCheckSnapshot {
        backend_id: check.backend_id,
        state,
        reason_code: check.reason_code,
        inspected_count: check.inspected_count,
        readable_count: check.readable_count,
        failure_count: check.failure_count,
        latency_bucket: check.latency_bucket,
        checked_at: check.checked_at,
    })
}

pub(crate) fn map_knowledge_backend_snapshot(
    backend: zen_agent_proto::control::KnowledgeBackendSnapshot,
) -> Result<crate::snapshots::KnowledgeBackendSnapshot, crate::ClientError> {
    if backend.backend_id.trim().is_empty() {
        return Err(invalid_knowledge_response("missing backend_id"));
    }
    let policy = backend
        .policy
        .ok_or_else(|| invalid_knowledge_response("missing backend policy"))?;
    let capabilities = backend
        .capabilities
        .ok_or_else(|| invalid_knowledge_response("missing backend capabilities"))?;
    Ok(crate::snapshots::KnowledgeBackendSnapshot {
        backend_id: backend.backend_id,
        display_name: backend.display_name,
        adapter_kind: backend.adapter_kind,
        enabled: policy.enabled,
        required: policy.required,
        prompt_retrieval: policy.prompt_retrieval,
        source_scope: backend.source_scope,
        location_label: backend.location_label,
        allow_network: backend.allow_network,
        allow_local_process: backend.allow_local_process,
        capabilities: crate::snapshots::KnowledgeCapabilitiesSnapshot {
            keyword: capabilities.keyword,
            vector: capabilities.vector,
            hybrid: capabilities.hybrid,
            metadata_filter: capabilities.metadata_filter,
            fetch: capabilities.fetch,
            freshness: capabilities.freshness,
            citations: capabilities.citations,
            max_query_bytes: capabilities.max_query_bytes,
            max_top_k: capabilities.max_top_k,
            max_result_count: capabilities.max_result_count,
            max_result_bytes: capabilities.max_result_bytes,
        },
        source: backend.source.map(map_knowledge_source_snapshot),
        latest_check: backend
            .latest_check
            .map(map_knowledge_check_snapshot)
            .transpose()?,
    })
}

pub(crate) fn map_knowledge_list_snapshot(
    reply: zen_agent_proto::control::ListKnowledgeBackendsReply,
) -> Result<crate::snapshots::KnowledgeListSnapshot, crate::ClientError> {
    Ok(crate::snapshots::KnowledgeListSnapshot {
        backends: reply
            .backends
            .into_iter()
            .map(map_knowledge_backend_snapshot)
            .collect::<Result<_, _>>()?,
        sources: reply
            .sources
            .into_iter()
            .map(map_knowledge_source_snapshot)
            .collect(),
        invalid_sources: reply
            .invalid_sources
            .into_iter()
            .map(map_knowledge_source_snapshot)
            .collect(),
        validation_errors: reply
            .validation_errors
            .into_iter()
            .map(|error| crate::snapshots::KnowledgeValidationSnapshot {
                backend_id: error.backend_id,
                reason_code: error.reason_code,
                message: error.message,
            })
            .collect(),
    })
}

pub(crate) fn map_knowledge_hit_snapshot(
    hit: zen_agent_proto::control::KnowledgeHitSnapshot,
) -> Result<crate::snapshots::KnowledgeHitSnapshot, crate::ClientError> {
    let citation = hit
        .citation
        .ok_or_else(|| invalid_knowledge_response("missing knowledge citation"))?;
    if citation.title.trim().is_empty() {
        return Err(invalid_knowledge_response("empty knowledge citation title"));
    }
    let reference = citation
        .reference
        .ok_or_else(|| invalid_knowledge_response("missing knowledge reference"))?;
    if reference.backend_id.trim().is_empty()
        || reference.source_id.trim().is_empty()
        || reference.document_id.trim().is_empty()
    {
        return Err(invalid_knowledge_response(
            "missing knowledge reference identity",
        ));
    }
    Ok(crate::snapshots::KnowledgeHitSnapshot {
        citation: crate::snapshots::KnowledgeCitationSnapshot {
            reference: crate::snapshots::KnowledgeReferenceSnapshot {
                backend_id: reference.backend_id,
                source_id: reference.source_id,
                document_id: reference.document_id,
                chunk_id: reference.chunk_id,
                uri: reference.uri,
                content_digest: reference.content_digest,
            },
            title: citation.title,
        },
        excerpt: hit.excerpt,
        backend_rank: hit.backend_rank,
        score_millis: hit.score_millis,
        updated_at: hit.updated_at,
        metadata: hit.metadata.into_iter().collect(),
    })
}

pub(crate) fn map_knowledge_search_snapshot(
    reply: zen_agent_proto::control::SearchKnowledgeReply,
) -> Result<crate::snapshots::KnowledgeSearchSnapshot, crate::ClientError> {
    let diagnostics = reply
        .diagnostics
        .ok_or_else(|| invalid_knowledge_response("missing knowledge search diagnostics"))?;
    Ok(crate::snapshots::KnowledgeSearchSnapshot {
        hits: reply
            .hits
            .into_iter()
            .map(map_knowledge_hit_snapshot)
            .collect::<Result<_, _>>()?,
        diagnostics: crate::snapshots::KnowledgeSearchDiagnosticsSnapshot {
            state: diagnostics.state,
            reason_code: diagnostics.reason_code,
            configured_backend_count: diagnostics.configured_backend_count,
            selected_backend_count: diagnostics.selected_backend_count,
            ready_backend_count: diagnostics.ready_backend_count,
            zero_match_backend_count: diagnostics.zero_match_backend_count,
            degraded_backend_count: diagnostics.degraded_backend_count,
            timeout_backend_count: diagnostics.timeout_backend_count,
            candidate_count: diagnostics.candidate_count,
            deduplicated_count: diagnostics.deduplicated_count,
            selected_hit_count: diagnostics.selected_hit_count,
            citation_count: diagnostics.citation_count,
            latency_bucket: diagnostics.latency_bucket,
            backend_diagnostics: diagnostics
                .backend_diagnostics
                .into_iter()
                .map(
                    |item| crate::snapshots::KnowledgeBackendDiagnosticSnapshot {
                        backend_id: item.backend_id,
                        state: item.state,
                        reason_code: item.reason_code,
                        candidate_count: item.candidate_count,
                        selected_count: item.selected_count,
                        latency_bucket: item.latency_bucket,
                    },
                )
                .collect(),
            truncated: diagnostics.truncated,
        },
    })
}

fn invalid_knowledge_response(message: &str) -> crate::ClientError {
    crate::ClientError::InvalidResponse {
        message: message.to_owned(),
    }
}

pub(crate) fn map_readiness_check_snapshot(
    check: ProtoReadinessCheckSnapshot,
) -> ReadinessCheckSnapshot {
    ReadinessCheckSnapshot {
        check_id: check.check_id,
        category: check.category,
        state: check.state,
        reason_code: check.reason_code,
        message: check.message,
        evidence_json: check.evidence_json,
        next_action: check.next_action,
    }
}

pub(crate) fn map_readiness_summary_snapshot(
    summary: ProtoReadinessSummarySnapshot,
) -> ReadinessSummarySnapshot {
    ReadinessSummarySnapshot {
        ready_count: summary.ready_count,
        warning_count: summary.warning_count,
        blocked_count: summary.blocked_count,
    }
}

pub(crate) fn map_scheduled_automation_run_snapshot(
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

pub(crate) fn map_autonomy_level_snapshot(
    level: ProtoAutonomyLevelSnapshot,
) -> AutonomyLevelSnapshot {
    AutonomyLevelSnapshot {
        workspace_id: level.workspace_id,
        level: level.level,
    }
}

pub(crate) fn map_delegation_scope_snapshot(
    scope: ProtoDelegationScopeSnapshot,
) -> DelegationScopeSnapshot {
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

pub(crate) fn map_autonomy_decision_snapshot(
    decision: ProtoAutonomyDecisionSnapshot,
) -> AutonomyDecisionSnapshot {
    AutonomyDecisionSnapshot {
        decision_kind: decision.decision_kind,
        action_kind: decision.action_kind,
        reason: decision.reason,
    }
}

pub(crate) fn map_autonomy_audit_event_snapshot(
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

pub(crate) fn map_remembered_approval_snapshot(
    decision: ProtoRememberedApprovalDecisionSnapshot,
) -> RememberedApprovalDecisionSnapshot {
    RememberedApprovalDecisionSnapshot {
        remembered_approval_id: decision.remembered_approval_id,
        profile_id: decision.profile_id,
        pattern_key: decision.pattern_key,
        decision: decision.decision,
        note: decision.note,
        created_at: decision.created_at,
    }
}

pub(crate) fn map_profile_fact_snapshot(fact: ProtoProfileFactSnapshot) -> ProfileFactSnapshot {
    ProfileFactSnapshot {
        profile_fact_id: fact.profile_fact_id,
        profile_key: fact.profile_key,
        workspace_id: non_empty(fact.workspace_id),
        kind: fact.kind,
        scope: fact.scope,
        state: fact.state,
        value: fact.value,
        explanation: fact.explanation,
        confidence: fact.confidence,
        stable_evidence_count: fact.stable_evidence_count,
        source_experience_ids: fact.source_experience_ids,
        disabled_reason: non_empty(fact.disabled_reason),
    }
}

pub(crate) fn map_skill_candidate_snapshot(
    candidate: ProtoSkillCandidateSnapshot,
) -> SkillCandidateSnapshot {
    SkillCandidateSnapshot {
        skill_candidate_id: candidate.skill_candidate_id,
        dedupe_key: candidate.dedupe_key,
        title: candidate.title,
        rationale: candidate.rationale,
        proposed_blocks: candidate
            .proposed_blocks
            .into_iter()
            .map(|block| SkillCandidateContentBlockSnapshot {
                title: block.title,
                content: block.content,
            })
            .collect(),
        source_links: candidate
            .source_links
            .into_iter()
            .map(|source| SkillCandidateSourceSnapshot {
                source_kind: source.source_kind,
                source_id: source.source_id,
            })
            .collect(),
        risk_label: candidate.risk_label,
        state: candidate.state,
        confidence: candidate.confidence,
        review_decision: non_empty(candidate.review_decision),
    }
}

pub(crate) fn map_learning_intent_snapshot(
    intent: ProtoLearningIntentSnapshot,
) -> LearningIntentSnapshot {
    LearningIntentSnapshot {
        learning_intent_id: intent.learning_intent_id,
        workspace_id: intent.workspace_id,
        kind: intent.kind,
        proposed_content: intent.proposed_content,
        confidence: intent.confidence,
        risk_label: intent.risk_label,
        dedupe_key: intent.dedupe_key,
        review_state: intent.review_state,
        source_session_id: intent.source_session_id,
        source_task_id: intent.source_task_id,
        source_goal_id: intent.source_goal_id,
        source_links: intent
            .source_links
            .into_iter()
            .map(map_learning_intent_source_snapshot)
            .collect(),
        route_result: intent
            .route_result
            .map(map_learning_intent_route_result_snapshot),
    }
}

pub(crate) fn map_learning_intent_source_snapshot(
    source: ProtoLearningIntentSourceSnapshot,
) -> LearningIntentSourceSnapshot {
    LearningIntentSourceSnapshot {
        source_kind: source.source_kind,
        source_id: source.source_id,
    }
}

pub(crate) fn map_learning_intent_route_result_snapshot(
    route: ProtoLearningIntentRouteResultSnapshot,
) -> LearningIntentRouteResultSnapshot {
    LearningIntentRouteResultSnapshot {
        target: route.target,
        target_id: route.target_id,
        status: route.status,
        degraded_reason: non_empty(route.degraded_reason),
    }
}

pub(crate) fn map_skill_registry_entry_snapshot(
    entry: ProtoSkillRegistryEntrySnapshot,
) -> SkillRegistryEntrySnapshot {
    SkillRegistryEntrySnapshot {
        skill_registry_entry_id: entry.skill_registry_entry_id,
        stable_name: entry.stable_name,
        display_name: entry.display_name,
        description: entry.description,
        state: entry.state,
        active_version_id: non_empty(entry.active_version_id),
        source_candidate_id: non_empty(entry.source_candidate_id),
        versions: entry
            .versions
            .into_iter()
            .map(map_skill_version_snapshot)
            .collect(),
    }
}

pub(crate) fn map_skill_version_snapshot(
    version: ProtoSkillVersionSnapshot,
) -> SkillVersionSnapshot {
    SkillVersionSnapshot {
        skill_version_id: version.skill_version_id,
        version: version.version,
        rollout_state: version.rollout_state,
        content_hash: version.content_hash,
        context_titles: version.context_titles,
        usage_count: version.usage_count,
        successful_usage_count: version.successful_usage_count,
        failed_usage_count: version.failed_usage_count,
        operator_correction_count: version.operator_correction_count,
        latest_outcome: non_empty(version.latest_outcome),
        source_candidate_id: non_empty(version.source_candidate_id),
        filesystem_provenance_kind: non_empty(version.filesystem_provenance_kind),
        filesystem_package_name: non_empty(version.filesystem_package_name),
        filesystem_package_version: non_empty(version.filesystem_package_version),
        filesystem_package_path: non_empty(version.filesystem_package_path),
        filesystem_operator_note: non_empty(version.filesystem_operator_note),
    }
}

pub(crate) fn map_skill_package_summary_snapshot(
    package: ProtoSkillPackageSummary,
) -> SkillPackageSummarySnapshot {
    SkillPackageSummarySnapshot {
        name: package.name,
        description: package.description,
        version: package.version,
        category: package.category,
        tags: package.tags,
        source: package.source,
        format: package.format,
        runtime_state: package.runtime_state,
        disabled_reason: package.disabled_reason,
        scan_verdict: package.scan_verdict,
        is_attachable: package.is_attachable,
        readiness_state: package.readiness_state,
        linked_file_count: package.linked_file_count,
        latest_evidence_kind: package.latest_evidence_kind,
        latest_evidence_reason_code: package.latest_evidence_reason_code,
        latest_evidence_reason: package.latest_evidence_reason,
        reason_code: package.reason_code,
        attach_decision: package.attach_decision,
        script_warning_count: package.script_warning_count,
        unsafe_linked_file_count: package.unsafe_linked_file_count,
        oversized_linked_file_count: package.oversized_linked_file_count,
        redaction_marker: package.redaction_marker,
        authoring_status: package.authoring_status,
        authoring_issue_count: package.authoring_issue_count,
        authoring_error_count: package.authoring_error_count,
        authoring_warning_count: package.authoring_warning_count,
    }
}

pub(crate) fn map_skill_package_linked_file_snapshot(
    file: ProtoSkillPackageLinkedFile,
) -> SkillPackageLinkedFileSnapshot {
    SkillPackageLinkedFileSnapshot {
        relative_path: file.relative_path,
        kind: file.kind,
        size_bytes: file.size_bytes,
        scan_state: file.scan_state,
        reasons: file.reasons,
    }
}

pub(crate) fn map_skill_authoring_diagnostic_issue_snapshot(
    issue: ProtoSkillAuthoringDiagnosticIssue,
) -> SkillAuthoringDiagnosticIssueSnapshot {
    SkillAuthoringDiagnosticIssueSnapshot {
        severity: issue.severity,
        reason_code: issue.reason_code,
        source: issue.source,
        message: issue.message,
        next_action: issue.next_action,
    }
}

pub(crate) fn map_skill_authoring_diagnostics_snapshot(
    diagnostics: ProtoSkillAuthoringDiagnostics,
) -> SkillAuthoringDiagnosticsSnapshot {
    SkillAuthoringDiagnosticsSnapshot {
        skill_name: diagnostics.skill_name,
        package_path: diagnostics.package_path,
        status: diagnostics.status,
        issue_count: diagnostics.issue_count,
        issues: diagnostics
            .issues
            .into_iter()
            .map(map_skill_authoring_diagnostic_issue_snapshot)
            .collect(),
    }
}

pub(crate) fn map_skill_package_inspect_snapshot(
    package: ProtoSkillPackageInspectSnapshot,
) -> SkillPackageInspectSnapshot {
    SkillPackageInspectSnapshot {
        name: package.name,
        description: package.description,
        version: package.version,
        category: package.category,
        tags: package.tags,
        source: package.source,
        format: package.format,
        runtime_state: package.runtime_state,
        disabled_reason: package.disabled_reason,
        platforms: package.platforms,
        requires_toolsets: package.requires_toolsets,
        required_environment_variables: package.required_environment_variables,
        required_config_keys: package.required_config_keys,
        scan_verdict: package.scan_verdict,
        scan_reasons: package.scan_reasons,
        is_attachable: package.is_attachable,
        linked_files: package
            .linked_files
            .into_iter()
            .map(map_skill_package_linked_file_snapshot)
            .collect(),
        reason_code: package.reason_code,
        attach_decision: package.attach_decision,
        script_warning_count: package.script_warning_count,
        unsafe_linked_file_count: package.unsafe_linked_file_count,
        oversized_linked_file_count: package.oversized_linked_file_count,
        redaction_marker: package.redaction_marker,
        authoring_diagnostics: package
            .authoring_diagnostics
            .map(map_skill_authoring_diagnostics_snapshot),
    }
}

pub(crate) fn map_skill_package_file_view_snapshot(
    view: ProtoViewSkillPackageFileReply,
) -> SkillPackageFileViewSnapshot {
    SkillPackageFileViewSnapshot {
        skill_name: view.skill_name,
        relative_path: view.relative_path,
        content: view.content,
        size_bytes: view.size_bytes,
        truncated: view.truncated,
    }
}

pub(crate) fn map_skill_package_state_snapshot(
    state: ProtoSetSkillPackageStateReply,
) -> SkillPackageStateSnapshot {
    SkillPackageStateSnapshot {
        skill_name: state.skill_name,
        runtime_state: state.runtime_state,
        disabled_reason: state.disabled_reason,
        updated_at: state.updated_at,
    }
}

pub(crate) fn map_skill_package_explanation_snapshot(
    explanation: ProtoExplainSkillPackageReply,
) -> SkillPackageExplanationSnapshot {
    SkillPackageExplanationSnapshot {
        skill_name: explanation.skill_name,
        runtime_state: explanation.runtime_state,
        attach_decision: explanation.attach_decision,
        reason_code: explanation.reason_code,
        reason: explanation.reason,
        scan_verdict: explanation.scan_verdict,
        disabled_reason: explanation.disabled_reason,
    }
}

pub(crate) fn map_profile_explanation_snapshot(
    reply: ProtoExplainProfileFactReply,
) -> ProfileExplanationSnapshot {
    ProfileExplanationSnapshot {
        profile_fact_id: reply.profile_fact_id,
        explanation: reply.explanation,
        source_experience_ids: reply.source_experience_ids,
    }
}

pub(crate) fn map_skill_package_export_snapshot(
    export: ProtoSkillPackageExportSnapshot,
) -> SkillPackageExportSnapshot {
    SkillPackageExportSnapshot {
        skill_registry_entry_id: export.skill_registry_entry_id,
        skill_version_id: export.skill_version_id,
        stable_name: export.stable_name,
        package_dir: export.package_dir,
        skill_md_relative_path: export.skill_md_relative_path,
        content_hash: export.content_hash,
        operator_note: export.operator_note,
        overwritten: export.overwritten,
    }
}

fn missing_skill_catalog_field(field: &str) -> ClientError {
    ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: format!("{field} missing from skill catalog response"),
    }
}

pub(crate) fn map_skill_catalog_projection_snapshot(
    projection: zen_agent_proto::control::SkillCatalogProjectionSnapshot,
) -> Result<SkillCatalogProjectionSnapshot, ClientError> {
    Ok(SkillCatalogProjectionSnapshot {
        scope: map_skill_catalog_scope_metadata(
            projection
                .scope
                .ok_or_else(|| missing_skill_catalog_field("scope"))?,
        ),
        generated_at: projection.generated_at,
        entries: projection
            .entries
            .into_iter()
            .map(map_skill_catalog_entry_snapshot)
            .collect::<Result<Vec<_>, _>>()?,
    })
}

pub(crate) fn map_skill_catalog_explain_snapshot(
    reply: zen_agent_proto::control::ExplainSkillCatalogReply,
) -> Result<SkillCatalogExplainSnapshot, ClientError> {
    Ok(SkillCatalogExplainSnapshot {
        entry: map_skill_catalog_entry_snapshot(
            reply
                .entry
                .ok_or_else(|| missing_skill_catalog_field("entry"))?,
        )?,
        scope: map_skill_catalog_scope_metadata(
            reply
                .scope
                .ok_or_else(|| missing_skill_catalog_field("scope"))?,
        ),
        generated_at: reply.generated_at,
    })
}

fn missing_skill_recommendation_field(field: &str) -> ClientError {
    ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: format!("{field} missing from skill recommendation response"),
    }
}

pub(crate) fn map_skill_recommendation_snapshot(
    snapshot: zen_agent_proto::control::SkillRecommendationSnapshot,
) -> Result<SkillRecommendationSnapshot, ClientError> {
    Ok(SkillRecommendationSnapshot {
        catalog_scope: map_skill_catalog_scope_metadata(
            snapshot
                .catalog_scope
                .ok_or_else(|| missing_skill_recommendation_field("catalog_scope"))?,
        ),
        catalog_generated_at: snapshot.catalog_generated_at,
        entries: snapshot
            .entries
            .into_iter()
            .map(map_skill_recommendation_entry)
            .collect::<Result<Vec<_>, _>>()?,
        matched_count: snapshot.matched_count,
        returned_count: snapshot.returned_count,
        omitted_counts: map_skill_recommendation_omitted_counts(
            snapshot
                .omitted_counts
                .ok_or_else(|| missing_skill_recommendation_field("omitted_counts"))?,
        ),
        reason_codes: snapshot
            .reason_codes
            .into_iter()
            .map(SkillCatalogReasonCode::from_wire)
            .collect(),
        human_summary: snapshot.human_summary,
        next_action: snapshot.next_action.map(SkillCatalogActionCode::from_wire),
        unknown_active_skill_names: snapshot.unknown_active_skill_names,
        omitted_unknown_active_skill_count: snapshot.omitted_unknown_active_skill_count,
    })
}

fn missing_skill_preview_field(field: &str) -> ClientError {
    ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: format!("{field} missing from skill preview response"),
    }
}

pub(crate) fn map_skill_preview_snapshot(
    snapshot: zen_agent_proto::control::SkillPreviewSnapshot,
) -> Result<SkillPreviewSnapshot, ClientError> {
    let identity = snapshot
        .content_identity
        .ok_or_else(|| missing_skill_preview_field("content_identity"))?;
    let metadata = snapshot
        .metadata
        .ok_or_else(|| missing_skill_preview_field("metadata"))?;
    let diagnostics = snapshot
        .diagnostics
        .ok_or_else(|| missing_skill_preview_field("diagnostics"))?;
    let budget = snapshot
        .budget
        .ok_or_else(|| missing_skill_preview_field("budget"))?;
    let executable = snapshot
        .executable
        .ok_or_else(|| missing_skill_preview_field("executable"))?;
    let omitted = snapshot
        .omitted_counts
        .ok_or_else(|| missing_skill_preview_field("omitted_counts"))?;

    Ok(SkillPreviewSnapshot {
        contract_kind: snapshot.contract_kind,
        content_identity: SkillPreviewContentIdentitySnapshot {
            identity_version: if identity.identity_version == 0 {
                1
            } else {
                identity.identity_version
            },
            stable_skill_name: identity.stable_skill_name,
            source_kind: identity.source_kind,
            source_root_identity: identity.source_root_identity,
            package_version: identity.package_version,
            lifecycle_version_id: identity.lifecycle_version_id,
            content_hash: identity.content_hash,
            catalog_scope_fingerprint: identity.catalog_scope_fingerprint,
            attachment_decision_digest: identity.attachment_decision_digest,
        },
        metadata: SkillPreviewMetadataSnapshot {
            display_name: metadata.display_name,
            description: metadata.description,
            category: metadata.category,
            tags: metadata.tags,
        },
        catalog_generated_at: snapshot.catalog_generated_at,
        posture: SkillPreviewPostureSnapshot::from_wire(snapshot.posture),
        match_reason_codes: snapshot.match_reason_codes,
        diagnostics: SkillPreviewDiagnosticsSnapshot {
            scan_verdict: diagnostics.scan_verdict,
            reason_codes: diagnostics.reason_codes,
            issue_count: diagnostics.issue_count,
            missing_requirement_names: diagnostics.missing_requirement_names,
            required_tools: diagnostics.required_tools,
            required_toolsets: diagnostics.required_toolsets,
            required_runtimes: diagnostics.required_runtimes,
        },
        linked_files: snapshot
            .linked_files
            .into_iter()
            .map(|file| SkillPreviewLinkedFileSnapshot {
                kind: SkillPreviewLinkedFileKindSnapshot::from_wire(file.kind),
                relative_path: file.relative_path,
                size_bytes: file.size_bytes,
                content_digest: file.content_digest,
                scan_state: file.scan_state,
            })
            .collect(),
        budget: SkillPreviewBudgetSnapshot {
            estimated_context_bytes: budget.estimated_context_bytes,
            estimated_context_tokens: budget.estimated_context_tokens,
            context_limit_tokens: budget.context_limit_tokens,
            posture: SkillPreviewBudgetPostureSnapshot::from_wire(budget.posture),
        },
        executable: SkillPreviewExecutableSummarySnapshot {
            declaration_count: executable.declaration_count,
            state: executable.state,
            enabled: executable.enabled,
            approval_required_count: executable.approval_required_count,
            required_sandbox_capabilities: executable.required_sandbox_capabilities,
            reason_codes: executable.reason_codes,
        },
        proposal: snapshot
            .proposal
            .map(|proposal| SkillPreviewProposalSummarySnapshot {
                proposal_id: proposal.proposal_id,
                status: SkillPreviewProposalStatusSnapshot::from_wire(proposal.status),
                created_at: proposal.created_at,
                expires_at: proposal.expires_at,
            }),
        reason_codes: snapshot.reason_codes,
        next_action: SkillPreviewNextActionSnapshot::from_wire(snapshot.next_action),
        omitted_counts: SkillPreviewOmittedCountsSnapshot {
            diagnostics: omitted.diagnostics,
            requirements: omitted.requirements,
            linked_files: omitted.linked_files,
        },
        human_summary: snapshot.human_summary,
    })
}

pub(crate) fn map_session_skill_state_snapshot(
    snapshot: zen_agent_proto::control::SessionSkillStateSnapshot,
) -> Result<SessionSkillStateSnapshot, ClientError> {
    Ok(SessionSkillStateSnapshot {
        session_id: snapshot.session_id,
        revision: snapshot.revision,
        active: snapshot
            .active
            .into_iter()
            .map(|attachment| SessionSkillAttachmentSnapshot {
                stable_skill_name: attachment.stable_skill_name,
                content_identity_digest: attachment.content_identity_digest,
                proposal_id: attachment.proposal_id,
                attached_by: SessionSkillAttachedBySnapshot::from_wire(attachment.attached_by),
                attached_at_unix_secs: attachment.attached_at_unix_secs,
            })
            .collect(),
        pending: snapshot
            .pending
            .into_iter()
            .map(map_session_skill_pending_proposal_snapshot)
            .collect(),
        updated_at_unix_secs: snapshot.updated_at_unix_secs,
    })
}

fn map_session_skill_pending_proposal_snapshot(
    proposal: zen_agent_proto::control::SessionSkillPendingProposalSnapshot,
) -> SessionSkillPendingProposalSnapshot {
    SessionSkillPendingProposalSnapshot {
        proposal_id: proposal.proposal_id,
        stable_skill_name: proposal.stable_skill_name,
        status: SessionSkillProposalStatusSnapshot::from_wire(proposal.status),
        content_identity_digest: proposal.content_identity_digest,
        created_at_unix_secs: proposal.created_at_unix_secs,
        expires_at_unix_secs: proposal.expires_at_unix_secs,
        reason_codes: proposal.reason_codes,
    }
}

pub(crate) fn map_session_skill_mutation_snapshot(
    snapshot: zen_agent_proto::control::SessionSkillMutationSnapshot,
) -> Result<SessionSkillMutationSnapshot, ClientError> {
    let state = snapshot.state.ok_or_else(|| ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: "state missing from session skill mutation response".to_owned(),
    })?;
    Ok(SessionSkillMutationSnapshot {
        posture: SessionSkillMutationPostureSnapshot::from_wire(snapshot.posture),
        reason_code: snapshot.reason_code,
        next_action: SessionSkillNextActionSnapshot::from_wire(snapshot.next_action),
        human_summary: snapshot.human_summary,
        state: map_session_skill_state_snapshot(state)?,
        proposal: snapshot
            .proposal
            .map(map_session_skill_pending_proposal_snapshot),
    })
}

fn map_skill_recommendation_entry(
    entry: zen_agent_proto::control::SkillRecommendationEntry,
) -> Result<SkillRecommendationEntrySnapshot, ClientError> {
    Ok(SkillRecommendationEntrySnapshot {
        identity: map_skill_catalog_entry_identity(
            entry
                .identity
                .ok_or_else(|| missing_skill_recommendation_field("identity"))?,
        ),
        display_name: entry.display_name,
        description: entry.description,
        category: entry.category,
        tags: entry.tags,
        relevance_score: entry.relevance_score,
        effectiveness_adjustment: entry.effectiveness_adjustment,
        effectiveness: entry
            .effectiveness
            .map(|snapshot| {
                crate::skill_effectiveness::map_skill_effectiveness_feedback_snapshot(
                    snapshot,
                    "skill_recommendation.entries[].effectiveness",
                )
            })
            .transpose()?,
        final_score: entry.final_score,
        posture: SkillRecommendationPosture::from_wire(entry.posture),
        reason_codes: entry
            .reason_codes
            .into_iter()
            .map(SkillCatalogReasonCode::from_wire)
            .collect(),
        human_summary: entry.human_summary,
        availability: SkillCatalogAvailability::from_wire(entry.availability),
        next_action: SkillCatalogActionCode::from_wire(entry.next_action),
    })
}

pub(crate) fn missing_skill_daily_plan_field(field: &str) -> ClientError {
    ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: format!("{field} missing from skill daily plan response"),
    }
}

pub(crate) fn map_skill_daily_plan_snapshot(
    snapshot: zen_agent_proto::control::SkillDailyPlanSnapshot,
) -> Result<SkillDailyPlanSnapshot, ClientError> {
    Ok(SkillDailyPlanSnapshot {
        mode: SkillDailyPlanMode::from_wire(snapshot.mode),
        catalog_generated_at: snapshot.catalog_generated_at,
        generated_at: snapshot.generated_at,
        active_skill_names: snapshot.active_skill_names,
        items: snapshot
            .items
            .into_iter()
            .map(map_skill_daily_action_item)
            .collect::<Result<_, _>>()?,
        unknown_active_skill_names: snapshot.unknown_active_skill_names,
        next_action: snapshot.next_action.map(SkillCatalogActionCode::from_wire),
        human_summary: snapshot.human_summary,
    })
}

fn map_skill_daily_action_item(
    item: zen_agent_proto::control::SkillDailyActionItem,
) -> Result<SkillDailyActionItemSnapshot, ClientError> {
    Ok(SkillDailyActionItemSnapshot {
        stable_name: item.stable_name,
        display_name: item.display_name,
        availability: SkillCatalogAvailability::from_wire(item.availability),
        recommendation_posture: item
            .recommendation_posture
            .map(SkillRecommendationPosture::from_wire),
        recommendation_score: item.recommendation_score,
        effectiveness: item
            .effectiveness
            .map(|snapshot| {
                crate::skill_effectiveness::map_skill_effectiveness_feedback_snapshot(
                    snapshot,
                    "skill_daily_plan.items[].effectiveness",
                )
            })
            .transpose()?,
        reason_codes: item
            .reason_codes
            .into_iter()
            .map(SkillCatalogReasonCode::from_wire)
            .collect(),
        next_action: SkillCatalogActionCode::from_wire(item.next_action),
        command_hint: item.command_hint,
        requires_confirmation: item.requires_confirmation,
        is_directly_usable: item.is_directly_usable,
        human_summary: item.human_summary,
    })
}
fn map_skill_recommendation_omitted_counts(
    counts: zen_agent_proto::control::SkillRecommendationOmittedCounts,
) -> SkillRecommendationOmittedCountsSnapshot {
    SkillRecommendationOmittedCountsSnapshot {
        recommended: counts.recommended,
        already_active: counts.already_active,
        setup_needed: counts.setup_needed,
        blocked: counts.blocked,
    }
}

fn map_skill_catalog_scope_metadata(
    scope: zen_agent_proto::control::SkillCatalogScopeMetadata,
) -> SkillCatalogScopeMetadataSnapshot {
    SkillCatalogScopeMetadataSnapshot {
        workspace_id: scope.workspace_id,
        source_roots: scope
            .source_roots
            .into_iter()
            .map(|root| SkillCatalogSourceRootMetadataSnapshot {
                source_kind: SkillCatalogSourceKind::from_wire(root.source_kind),
                root_label: root.root_label,
            })
            .collect(),
        readiness_revision: scope.readiness_revision,
    }
}

pub(crate) fn map_skill_catalog_entry_snapshot(
    entry: zen_agent_proto::control::SkillCatalogEntry,
) -> Result<SkillCatalogEntrySnapshot, ClientError> {
    Ok(SkillCatalogEntrySnapshot {
        identity: map_skill_catalog_entry_identity(
            entry
                .identity
                .ok_or_else(|| missing_skill_catalog_field("identity"))?,
        ),
        display_name: entry.display_name,
        description: entry.description,
        category: entry.category,
        tags: entry.tags,
        format: SkillCatalogPackageFormat::from_wire(entry.format),
        runtime_state: entry.runtime_state,
        scan_verdict: SkillCatalogScanVerdict::from_wire(entry.scan_verdict),
        is_attachable: entry.is_attachable,
        diagnostics: map_skill_catalog_diagnostics(
            entry
                .diagnostics
                .ok_or_else(|| missing_skill_catalog_field("diagnostics"))?,
        ),
        readiness: map_skill_catalog_readiness(
            entry
                .readiness
                .ok_or_else(|| missing_skill_catalog_field("readiness"))?,
        ),
        effectiveness: map_skill_catalog_effectiveness(
            entry
                .effectiveness
                .ok_or_else(|| missing_skill_catalog_field("effectiveness"))?,
        )?,
        lifecycle: map_skill_catalog_lifecycle(
            entry
                .lifecycle
                .ok_or_else(|| missing_skill_catalog_field("lifecycle"))?,
        ),
        availability: SkillCatalogAvailability::from_wire(entry.availability),
        reason_codes: entry
            .reason_codes
            .into_iter()
            .map(SkillCatalogReasonCode::from_wire)
            .collect(),
        next_action: SkillCatalogActionCode::from_wire(entry.next_action),
        shadowed_sources: entry
            .shadowed_sources
            .into_iter()
            .map(map_skill_catalog_source_identity)
            .collect(),
        human_summary: entry.human_summary,
    })
}

fn map_skill_catalog_entry_identity(
    identity: zen_agent_proto::control::SkillCatalogEntryIdentity,
) -> SkillCatalogEntryIdentitySnapshot {
    SkillCatalogEntryIdentitySnapshot {
        source_kind: SkillCatalogSourceKind::from_wire(identity.source_kind),
        root_label: identity.root_label,
        relative_package_path: non_empty(identity.relative_package_path),
        stable_name: identity.stable_name,
    }
}

fn map_skill_catalog_source_identity(
    identity: zen_agent_proto::control::SkillCatalogSourceIdentity,
) -> SkillCatalogSourceIdentitySnapshot {
    SkillCatalogSourceIdentitySnapshot {
        source_kind: SkillCatalogSourceKind::from_wire(identity.source_kind),
        root_label: identity.root_label,
        relative_package_path: non_empty(identity.relative_package_path),
    }
}

fn map_skill_catalog_diagnostics(
    diagnostics: zen_agent_proto::control::SkillCatalogDiagnosticsSummary,
) -> SkillCatalogDiagnosticsSummarySnapshot {
    SkillCatalogDiagnosticsSummarySnapshot {
        posture: diagnostics.posture,
        highest_severity: non_empty(diagnostics.highest_severity),
        reason_codes: diagnostics
            .reason_codes
            .into_iter()
            .map(SkillCatalogReasonCode::from_wire)
            .collect(),
        issue_count: diagnostics.issue_count,
        source_categories: diagnostics.source_categories,
    }
}

fn map_skill_catalog_readiness(
    readiness: zen_agent_proto::control::SkillCatalogReadinessSummary,
) -> SkillCatalogReadinessSummarySnapshot {
    SkillCatalogReadinessSummarySnapshot {
        posture: readiness.posture,
        missing_requirement_kinds: readiness.missing_requirement_kinds,
        missing_requirement_names: readiness.missing_requirement_names,
        reason_codes: readiness
            .reason_codes
            .into_iter()
            .map(SkillCatalogReasonCode::from_wire)
            .collect(),
    }
}

fn map_skill_catalog_effectiveness(
    effectiveness: zen_agent_proto::control::SkillCatalogEffectivenessSummary,
) -> Result<SkillCatalogEffectivenessSummarySnapshot, ClientError> {
    Ok(SkillCatalogEffectivenessSummarySnapshot {
        feedback: effectiveness
            .feedback
            .map(|snapshot| {
                crate::skill_effectiveness::map_skill_effectiveness_feedback_snapshot(
                    snapshot,
                    "skill_catalog.effectiveness.feedback",
                )
            })
            .transpose()?,
        posture: effectiveness.posture,
        usage_count: effectiveness.usage_count,
        success_count: effectiveness.success_count,
        failure_count: effectiveness.failure_count,
        reason_codes: effectiveness
            .reason_codes
            .into_iter()
            .map(SkillCatalogReasonCode::from_wire)
            .collect(),
    })
}

fn map_skill_catalog_lifecycle(
    lifecycle: zen_agent_proto::control::SkillCatalogLifecycleSummary,
) -> SkillCatalogLifecycleSummarySnapshot {
    SkillCatalogLifecycleSummarySnapshot {
        has_registry_entry: lifecycle.has_registry_entry,
        has_active_version: lifecycle.has_active_version,
        rollback_available: lifecycle.rollback_available,
        readiness_posture: lifecycle.readiness_posture,
    }
}
#[cfg(test)]
mod tests {
    fn skill_preview_snapshot_fixture() -> zen_agent_proto::control::SkillPreviewSnapshot {
        zen_agent_proto::control::SkillPreviewSnapshot {
            contract_kind: "skill.preview.v1".to_owned(),
            content_identity: Some(zen_agent_proto::control::SkillPreviewContentIdentity {
                identity_version: 2,
                stable_skill_name: "skill.pdf".to_owned(),
                source_kind: "workspace".to_owned(),
                source_root_identity: "workspace".to_owned(),
                package_version: Some("1.0.0".to_owned()),
                lifecycle_version_id: None,
                content_hash: "sha256:content".to_owned(),
                catalog_scope_fingerprint: "sha256:scope".to_owned(),
                attachment_decision_digest: "sha256:decision".to_owned(),
            }),
            metadata: Some(zen_agent_proto::control::SkillPreviewMetadata {
                display_name: "PDF".to_owned(),
                description: "Read PDF documents".to_owned(),
                category: "documents".to_owned(),
                tags: vec!["pdf".to_owned(), "reader".to_owned()],
            }),
            catalog_generated_at: "2026-08-01T00:00:00Z".to_owned(),
            posture: "future_posture".to_owned(),
            match_reason_codes: vec!["first".to_owned(), "second".to_owned()],
            diagnostics: Some(zen_agent_proto::control::SkillPreviewDiagnostics {
                scan_verdict: "allow".to_owned(),
                reason_codes: vec![],
                issue_count: 0,
                missing_requirement_names: vec![],
                required_tools: vec!["read".to_owned()],
                required_toolsets: vec![],
                required_runtimes: vec![],
            }),
            linked_files: vec![zen_agent_proto::control::SkillPreviewLinkedFile {
                kind: "future_kind".to_owned(),
                relative_path: "references/guide.md".to_owned(),
                size_bytes: 42,
                content_digest: "sha256:file".to_owned(),
                scan_state: "allow".to_owned(),
            }],
            budget: Some(zen_agent_proto::control::SkillPreviewBudget {
                estimated_context_bytes: 100,
                estimated_context_tokens: 25,
                context_limit_tokens: Some(4096),
                posture: "fits".to_owned(),
            }),
            executable: Some(zen_agent_proto::control::SkillPreviewExecutableSummary {
                declaration_count: 0,
                state: "none".to_owned(),
                enabled: false,
                approval_required_count: 0,
                required_sandbox_capabilities: vec![],
                reason_codes: vec![],
            }),
            proposal: Some(zen_agent_proto::control::SkillPreviewProposalSummary {
                proposal_id: "proposal".to_owned(),
                status: "future_status".to_owned(),
                created_at: "2026-08-01T00:00:00Z".to_owned(),
                expires_at: "2026-08-01T00:05:00Z".to_owned(),
            }),
            reason_codes: vec!["skill.preview.ready".to_owned()],
            next_action: "future_action".to_owned(),
            omitted_counts: Some(zen_agent_proto::control::SkillPreviewOmittedCounts {
                diagnostics: 0,
                requirements: 0,
                linked_files: 0,
            }),
            human_summary: "Preview is available.".to_owned(),
        }
    }

    #[test]
    fn skill_preview_client_mapping_preserves_unknown_values_and_order() {
        let mapped = map_skill_preview_snapshot(skill_preview_snapshot_fixture()).unwrap();
        assert_eq!(mapped.content_identity.identity_version, 2);
        assert_eq!(mapped.metadata.tags, ["pdf", "reader"]);
        assert_eq!(mapped.match_reason_codes, ["first", "second"]);
        assert_eq!(
            mapped.posture,
            SkillPreviewPostureSnapshot::Unknown("future_posture".to_owned())
        );
        assert_eq!(
            mapped.linked_files[0].kind,
            SkillPreviewLinkedFileKindSnapshot::Unknown("future_kind".to_owned())
        );
        assert_eq!(
            mapped.proposal.unwrap().status,
            SkillPreviewProposalStatusSnapshot::Unknown("future_status".to_owned())
        );
        assert_eq!(
            mapped.next_action,
            SkillPreviewNextActionSnapshot::Unknown("future_action".to_owned())
        );
    }

    #[test]
    fn skill_preview_client_mapping_treats_missing_wire_version_as_v1() {
        let mut fixture = skill_preview_snapshot_fixture();
        fixture
            .content_identity
            .as_mut()
            .expect("content identity")
            .identity_version = 0;
        let mapped = map_skill_preview_snapshot(fixture).unwrap();
        assert_eq!(mapped.content_identity.identity_version, 1);
    }

    #[test]
    fn skill_preview_client_mapping_rejects_missing_required_sections() {
        let mut snapshot = skill_preview_snapshot_fixture();
        snapshot.budget = None;
        let error = map_skill_preview_snapshot(snapshot).unwrap_err();
        assert!(matches!(error, ClientError::RpcFailed { code, .. } if code == "MISSING_FIELD"));
    }

    #[test]
    fn session_skill_client_mapping_preserves_unknown_values() {
        let mapped = map_session_skill_mutation_snapshot(
            zen_agent_proto::control::SessionSkillMutationSnapshot {
                posture: "future_posture".to_owned(),
                reason_code: "future_reason".to_owned(),
                next_action: "future_action".to_owned(),
                human_summary: "future summary".to_owned(),
                state: Some(zen_agent_proto::control::SessionSkillStateSnapshot {
                    session_id: "session".to_owned(),
                    revision: 7,
                    active: vec![zen_agent_proto::control::SessionSkillAttachmentSnapshot {
                        stable_skill_name: "skill.future".to_owned(),
                        content_identity_digest: "sha256:future".to_owned(),
                        proposal_id: None,
                        attached_by: "future_actor".to_owned(),
                        attached_at_unix_secs: 1,
                    }],
                    pending: vec![
                        zen_agent_proto::control::SessionSkillPendingProposalSnapshot {
                            proposal_id: "proposal".to_owned(),
                            stable_skill_name: "skill.future".to_owned(),
                            status: "future_status".to_owned(),
                            content_identity_digest: "sha256:pending".to_owned(),
                            created_at_unix_secs: 2,
                            expires_at_unix_secs: 3,
                            reason_codes: vec![],
                        },
                    ],
                    updated_at_unix_secs: 4,
                }),
                proposal: None,
            },
        )
        .expect("mapping");
        assert_eq!(
            mapped.posture,
            SessionSkillMutationPostureSnapshot::Unknown("future_posture".to_owned())
        );
        assert_eq!(
            mapped.next_action,
            SessionSkillNextActionSnapshot::Unknown("future_action".to_owned())
        );
        assert_eq!(
            mapped.state.active[0].attached_by,
            SessionSkillAttachedBySnapshot::Unknown("future_actor".to_owned())
        );
        assert_eq!(
            mapped.state.pending[0].status,
            SessionSkillProposalStatusSnapshot::Unknown("future_status".to_owned())
        );
    }

    fn skill_catalog_entry_fixture() -> zen_agent_proto::control::SkillCatalogEntry {
        zen_agent_proto::control::SkillCatalogEntry {
            identity: Some(zen_agent_proto::control::SkillCatalogEntryIdentity {
                source_kind: "workspace".to_owned(),
                root_label: "workspace".to_owned(),
                relative_package_path: "skills/demo".to_owned(),
                stable_name: "skill.demo".to_owned(),
            }),
            display_name: "Demo".to_owned(),
            description: "Demo skill".to_owned(),
            category: "test".to_owned(),
            tags: vec!["daily".to_owned()],
            format: "directory_skill_package".to_owned(),
            runtime_state: "enabled".to_owned(),
            scan_verdict: "allow".to_owned(),
            is_attachable: true,
            diagnostics: Some(zen_agent_proto::control::SkillCatalogDiagnosticsSummary {
                posture: "clean".to_owned(),
                highest_severity: String::new(),
                reason_codes: vec![],
                issue_count: 0,
                source_categories: vec![],
            }),
            readiness: Some(zen_agent_proto::control::SkillCatalogReadinessSummary {
                posture: "ready".to_owned(),
                missing_requirement_kinds: vec![],
                missing_requirement_names: vec![],
                reason_codes: vec![],
            }),
            effectiveness: Some(zen_agent_proto::control::SkillCatalogEffectivenessSummary {
                posture: "insufficient_data".to_owned(),
                usage_count: 0,
                success_count: 0,
                failure_count: 0,
                reason_codes: vec!["skill.catalog.future_reason".to_owned()],
                feedback: None,
            }),
            lifecycle: Some(zen_agent_proto::control::SkillCatalogLifecycleSummary {
                has_registry_entry: true,
                has_active_version: false,
                rollback_available: false,
                readiness_posture: "no_active_version".to_owned(),
            }),
            availability: "skill.catalog.future_availability".to_owned(),
            reason_codes: vec!["skill.catalog.future_reason".to_owned()],
            next_action: "skill.catalog.review_lifecycle".to_owned(),
            shadowed_sources: vec![],
            human_summary: "Demo needs review.".to_owned(),
        }
    }

    fn skill_recommendation_snapshot_fixture(
    ) -> zen_agent_proto::control::SkillRecommendationSnapshot {
        zen_agent_proto::control::SkillRecommendationSnapshot {
            catalog_scope: Some(zen_agent_proto::control::SkillCatalogScopeMetadata {
                workspace_id: "workspace".to_owned(),
                source_roots: vec![zen_agent_proto::control::SkillCatalogSourceRootMetadata {
                    source_kind: "workspace".to_owned(),
                    root_label: "workspace".to_owned(),
                }],
                readiness_revision: "revision".to_owned(),
            }),
            catalog_generated_at: "2026-07-11T00:00:00Z".to_owned(),
            entries: vec![
                zen_agent_proto::control::SkillRecommendationEntry {
                    identity: Some(zen_agent_proto::control::SkillCatalogEntryIdentity {
                        source_kind: "workspace".to_owned(),
                        root_label: "workspace".to_owned(),
                        relative_package_path: "skills/pdf".to_owned(),
                        stable_name: "skill.pdf-reader".to_owned(),
                    }),
                    display_name: "PDF Reader".to_owned(),
                    description: "Read PDF documents.".to_owned(),
                    category: "documents".to_owned(),
                    tags: vec!["pdf".to_owned(), "reader".to_owned()],
                    relevance_score: 55,
                    effectiveness_adjustment: -3,
                    final_score: 52,
                    posture: "skill.recommendation.recommended".to_owned(),
                    reason_codes: vec![
                        "skill.recommendation.tag_matched".to_owned(),
                        "skill.recommendation.future_reason".to_owned(),
                    ],
                    human_summary: "PDF Reader matches the requested task.".to_owned(),
                    availability: "skill.catalog.ready".to_owned(),
                    next_action: "skill.recommendation.use_skill".to_owned(),
                    effectiveness: None,
                },
                zen_agent_proto::control::SkillRecommendationEntry {
                    identity: Some(zen_agent_proto::control::SkillCatalogEntryIdentity {
                        source_kind: "profile".to_owned(),
                        root_label: "profile".to_owned(),
                        relative_package_path: "skills/future".to_owned(),
                        stable_name: "skill.future".to_owned(),
                    }),
                    display_name: "Future".to_owned(),
                    description: "Future skill.".to_owned(),
                    category: "future".to_owned(),
                    tags: vec![],
                    relevance_score: 10,
                    effectiveness_adjustment: 1,
                    final_score: 11,
                    posture: "skill.recommendation.future_posture".to_owned(),
                    reason_codes: vec!["skill.recommendation.name_matched".to_owned()],
                    human_summary: "Future skill is included for mapping.".to_owned(),
                    availability: "skill.catalog.future_availability".to_owned(),
                    next_action: "skill.recommendation.future_action".to_owned(),
                    effectiveness: None,
                },
            ],
            matched_count: 2,
            returned_count: 2,
            omitted_counts: Some(zen_agent_proto::control::SkillRecommendationOmittedCounts {
                recommended: 0,
                already_active: 1,
                setup_needed: 2,
                blocked: 3,
            }),
            reason_codes: vec![
                "skill.recommendation.unknown_active_skill".to_owned(),
                "skill.recommendation.future_snapshot_reason".to_owned(),
            ],
            human_summary: "Two relevant skills found.".to_owned(),
            next_action: Some("skill.recommendation.use_skill".to_owned()),
            unknown_active_skill_names: vec!["skill.unknown".to_owned()],
            omitted_unknown_active_skill_count: 4,
        }
    }

    #[test]
    fn skill_recommendation_client_mapping_preserves_known_unknown_and_order() {
        let mapped = map_skill_recommendation_snapshot(skill_recommendation_snapshot_fixture())
            .expect("recommendation snapshot");

        assert_eq!(mapped.catalog_scope.workspace_id, "workspace");
        assert_eq!(mapped.entries.len(), 2);
        assert_eq!(mapped.entries[0].identity.stable_name, "skill.pdf-reader");
        assert_eq!(mapped.entries[0].effectiveness_adjustment, -3);
        assert_eq!(
            mapped.entries[0].posture,
            SkillRecommendationPosture::Recommended
        );
        assert_eq!(
            mapped.entries[0].reason_codes,
            vec![
                SkillCatalogReasonCode::RecommendationTagMatched,
                SkillCatalogReasonCode::Unknown("skill.recommendation.future_reason".to_owned()),
            ]
        );
        assert_eq!(
            mapped.entries[0].availability,
            SkillCatalogAvailability::Ready
        );
        assert_eq!(
            mapped.entries[0].next_action,
            SkillCatalogActionCode::UseRecommendedSkill
        );
        assert_eq!(
            mapped.entries[1].posture,
            SkillRecommendationPosture::Unknown("skill.recommendation.future_posture".to_owned())
        );
        assert_eq!(
            mapped.entries[1].availability,
            SkillCatalogAvailability::Unknown("skill.catalog.future_availability".to_owned())
        );
        assert_eq!(
            mapped.entries[1].next_action,
            SkillCatalogActionCode::Unknown("skill.recommendation.future_action".to_owned())
        );
        assert_eq!(mapped.omitted_counts.already_active, 1);
        assert_eq!(
            mapped.reason_codes,
            vec![
                SkillCatalogReasonCode::RecommendationUnknownActiveSkill,
                SkillCatalogReasonCode::Unknown(
                    "skill.recommendation.future_snapshot_reason".to_owned()
                ),
            ]
        );
        assert_eq!(
            mapped.next_action,
            Some(SkillCatalogActionCode::UseRecommendedSkill)
        );
        assert_eq!(mapped.unknown_active_skill_names, ["skill.unknown"]);
        assert_eq!(mapped.omitted_unknown_active_skill_count, 4);
        assert_eq!(
            serde_json::to_value(&mapped.entries[1].posture).unwrap(),
            "skill.recommendation.future_posture"
        );
    }

    #[test]
    fn skill_recommendation_client_mapping_rejects_missing_required_messages() {
        let mut missing_scope = skill_recommendation_snapshot_fixture();
        missing_scope.catalog_scope = None;
        assert_missing_recommendation_field(missing_scope, "catalog_scope");

        let mut missing_counts = skill_recommendation_snapshot_fixture();
        missing_counts.omitted_counts = None;
        assert_missing_recommendation_field(missing_counts, "omitted_counts");

        let mut missing_identity = skill_recommendation_snapshot_fixture();
        missing_identity.entries[0].identity = None;
        assert_missing_recommendation_field(missing_identity, "identity");
    }

    fn assert_missing_recommendation_field(
        snapshot: zen_agent_proto::control::SkillRecommendationSnapshot,
        field: &str,
    ) {
        let error = map_skill_recommendation_snapshot(snapshot).unwrap_err();
        match error {
            ClientError::RpcFailed { code, message } => {
                assert_eq!(code, "MISSING_FIELD");
                assert!(message.contains(field));
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }
    fn skill_daily_plan_snapshot_fixture() -> zen_agent_proto::control::SkillDailyPlanSnapshot {
        zen_agent_proto::control::SkillDailyPlanSnapshot {
            mode: "future.mode".to_owned(),
            catalog_generated_at: "2026-07-12T00:00:00Z".to_owned(),
            generated_at: "2026-07-12T00:01:00Z".to_owned(),
            active_skill_names: vec!["skill.z".to_owned(), "skill.a".to_owned()],
            items: vec![
                zen_agent_proto::control::SkillDailyActionItem {
                    stable_name: "skill.z".to_owned(),
                    display_name: "Zed".to_owned(),
                    availability: "future.availability".to_owned(),
                    recommendation_posture: Some("future.posture".to_owned()),
                    recommendation_score: Some(77),
                    reason_codes: vec![
                        "future.reason".to_owned(),
                        "skill.catalog.no_active_version".to_owned(),
                    ],
                    next_action: "future.action".to_owned(),
                    command_hint: Some("/skill skill.z".to_owned()),
                    requires_confirmation: true,
                    is_directly_usable: false,
                    human_summary: "Use zed carefully.".to_owned(),
                    effectiveness: None,
                },
                zen_agent_proto::control::SkillDailyActionItem {
                    stable_name: "skill.a".to_owned(),
                    display_name: "Alpha".to_owned(),
                    availability: "skill.catalog.ready".to_owned(),
                    recommendation_posture: None,
                    recommendation_score: None,
                    reason_codes: vec!["skill.catalog.active_version_ready".to_owned()],
                    next_action: "skill.catalog.use_active_version".to_owned(),
                    command_hint: None,
                    requires_confirmation: false,
                    is_directly_usable: true,
                    human_summary: "Alpha is ready.".to_owned(),
                    effectiveness: None,
                },
            ],
            unknown_active_skill_names: vec![
                "skill.unknown.z".to_owned(),
                "skill.unknown.a".to_owned(),
            ],
            next_action: Some("future.snapshot_action".to_owned()),
            human_summary: "Daily plan summary.".to_owned(),
        }
    }

    #[test]
    fn skill_daily_plan_mapping_preserves_unknown_codes_and_order() {
        let mapped = map_skill_daily_plan_snapshot(skill_daily_plan_snapshot_fixture()).unwrap();

        assert_eq!(mapped.mode.as_str(), "future.mode");
        assert_eq!(mapped.catalog_generated_at, "2026-07-12T00:00:00Z");
        assert_eq!(mapped.generated_at, "2026-07-12T00:01:00Z");
        assert_eq!(mapped.active_skill_names, ["skill.z", "skill.a"]);
        assert_eq!(mapped.items[0].stable_name, "skill.z");
        assert_eq!(mapped.items[1].stable_name, "skill.a");
        assert_eq!(mapped.items[0].availability.as_str(), "future.availability");
        assert_eq!(
            mapped.items[0]
                .recommendation_posture
                .as_ref()
                .unwrap()
                .as_str(),
            "future.posture"
        );
        assert_eq!(mapped.items[0].recommendation_score, Some(77));
        assert_eq!(mapped.items[0].reason_codes[0].as_str(), "future.reason");
        assert_eq!(
            mapped.items[0].reason_codes[1],
            SkillCatalogReasonCode::NoActiveVersion
        );
        assert_eq!(mapped.items[0].next_action.as_str(), "future.action");
        assert_eq!(
            mapped.items[0].command_hint.as_deref(),
            Some("/skill skill.z")
        );
        assert!(mapped.items[0].requires_confirmation);
        assert!(!mapped.items[0].is_directly_usable);
        assert_eq!(
            mapped.items[1].availability,
            SkillCatalogAvailability::Ready
        );
        assert_eq!(mapped.items[1].recommendation_posture, None);
        assert_eq!(
            mapped.items[1].next_action,
            SkillCatalogActionCode::UseActiveVersion
        );
        assert_eq!(
            mapped.unknown_active_skill_names,
            ["skill.unknown.z", "skill.unknown.a"]
        );
        assert_eq!(
            mapped.next_action.as_ref().unwrap().as_str(),
            "future.snapshot_action"
        );
        assert_eq!(mapped.human_summary, "Daily plan summary.");
        assert_eq!(serde_json::to_value(&mapped.mode).unwrap(), "future.mode");
    }
    #[test]
    fn skill_catalog_client_mapping_preserves_unknown_wire_codes() {
        let mapped = map_skill_catalog_entry_snapshot(skill_catalog_entry_fixture()).unwrap();
        assert_eq!(
            mapped.availability,
            SkillCatalogAvailability::Unknown("skill.catalog.future_availability".to_owned())
        );
        assert_eq!(
            mapped.reason_codes,
            vec![SkillCatalogReasonCode::Unknown(
                "skill.catalog.future_reason".to_owned()
            )]
        );
        assert_eq!(
            mapped.availability.as_str(),
            "skill.catalog.future_availability"
        );
    }

    #[test]
    fn skill_catalog_client_mapping_rejects_missing_identity() {
        let mut entry = skill_catalog_entry_fixture();
        entry.identity = None;
        let error = map_skill_catalog_entry_snapshot(entry).unwrap_err();
        match error {
            ClientError::RpcFailed { code, message } => {
                assert_eq!(code, "MISSING_FIELD");
                assert!(message.contains("identity missing"));
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    use super::*;

    #[test]
    fn map_session_snapshot_maps_get_session_reply() {
        let reply = zen_agent_proto::control::GetSessionReply {
            session_id: "session-42".to_owned(),
            lifecycle_state: "ACTIVE".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            runtime_event_count: 7,
            last_event_type: "session.started".to_owned(),
            ..Default::default()
        };
        let snapshot = map_session_snapshot(reply);
        assert_eq!(snapshot.session_id, "session-42");
        assert_eq!(snapshot.lifecycle_state, "ACTIVE");
        assert_eq!(snapshot.workspace_id, "workspace-1");
        assert_eq!(snapshot.runtime_event_count, 7);
        assert_eq!(snapshot.last_event_type, "session.started");
    }

    #[test]
    fn map_task_snapshot_maps_proto_task_snapshot() {
        let task = zen_agent_proto::control::TaskSnapshot {
            task_id: "task-99".to_owned(),
            session_id: "session-99".to_owned(),
            lifecycle_state: "RUNNING".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            input_text: "do work".to_owned(),
            task_event_count: 4,
            last_event_type: "task.started".to_owned(),
            ..Default::default()
        };
        let snapshot = map_task_snapshot(task);
        assert_eq!(snapshot.task_id, "task-99");
        assert_eq!(snapshot.session_id, "session-99");
        assert_eq!(snapshot.lifecycle_state, "RUNNING");
        assert_eq!(snapshot.task_event_count, 4);
    }

    #[test]
    fn map_remembered_approval_snapshot_maps_proto_decision() {
        let decision = zen_agent_proto::control::RememberedApprovalDecisionSnapshot {
            remembered_approval_id: "remembered-1".to_owned(),
            profile_id: "profile-1".to_owned(),
            pattern_key: "tool:deploy".to_owned(),
            decision: "approve".to_owned(),
            note: "ok".to_owned(),
            created_at: "2026-07-08T00:00:00Z".to_owned(),
        };
        let snapshot = map_remembered_approval_snapshot(decision);
        assert_eq!(snapshot.remembered_approval_id, "remembered-1");
        assert_eq!(snapshot.profile_id, "profile-1");
        assert_eq!(snapshot.pattern_key, "tool:deploy");
        assert_eq!(snapshot.decision, "approve");
        assert_eq!(snapshot.note, "ok");
        assert_eq!(snapshot.created_at, "2026-07-08T00:00:00Z");
    }

    #[test]
    fn map_health_runtime_snapshot_maps_proto_runtime() {
        let runtime = ProtoManagedRuntimeStatusSnapshot {
            runtime_kind: "node".to_owned(),
            enabled: true,
            required_version: "20.0.0".to_owned(),
            resolution_source: "cache".to_owned(),
            ..Default::default()
        };
        let snapshot = map_managed_runtime_status_snapshot(runtime);
        assert_eq!(snapshot.runtime_kind, "node");
        assert!(snapshot.enabled);
        assert_eq!(snapshot.required_version, "20.0.0");
        assert_eq!(snapshot.resolution_source, "cache");
    }

    #[test]
    fn map_channel_snapshot_maps_proto_channel() {
        let channel = ProtoChannelSnapshot {
            adapter_id: "feishu".to_owned(),
            kind: "feishu".to_owned(),
            state: "enabled".to_owned(),
            risk_class: "trusted".to_owned(),
            ..Default::default()
        };
        let snapshot = map_channel_snapshot(channel);
        assert_eq!(snapshot.adapter_id, "feishu");
        assert_eq!(snapshot.kind, "feishu");
        assert_eq!(snapshot.state, "enabled");
        assert_eq!(snapshot.risk_class, "trusted");
    }

    #[test]
    fn channel_identity_binding_maps_workspace_id() {
        let mapped = map_channel_identity_binding_snapshot(ProtoChannelIdentityBindingSnapshot {
            identity_binding_id: "identity-1".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "ou_user_1".to_owned(),
            state: "REVIEW_NEEDED".to_owned(),
            workspace_id: "workspace-1".to_owned(),
        });

        assert_eq!(mapped.workspace_id, "workspace-1");
    }

    #[test]
    fn map_mcp_snapshot_maps_proto_server() {
        let server = ProtoMcpServerOperatorSnapshot {
            server_id: "server-1".to_owned(),
            display_name: "filesystem".to_owned(),
            enabled: true,
            transport: "stdio".to_owned(),
            ..Default::default()
        };
        let snapshot = map_mcp_server_operator_snapshot(server);
        assert_eq!(snapshot.server_id, "server-1");
        assert_eq!(snapshot.display_name, "filesystem");
        assert!(snapshot.enabled);
        assert_eq!(snapshot.transport, "stdio");
    }

    #[test]
    fn map_provider_snapshot_maps_proto_status() {
        let status = ProtoProviderStatusSnapshot {
            provider: "openai".to_owned(),
            active_model: "gpt-test".to_owned(),
            configured_tool_name_policy: "auto".to_owned(),
            effective_tool_name_policy: "provider_safe_v1".to_owned(),
            streaming: true,
            tool_calls: true,
            ..Default::default()
        };
        let snapshot = map_provider_status_snapshot(status);
        assert_eq!(snapshot.provider, "openai");
        assert_eq!(snapshot.active_model, "gpt-test");
        assert!(snapshot.streaming);
        assert!(snapshot.tool_calls);
        assert_eq!(snapshot.configured_tool_name_policy, "auto");
        assert_eq!(snapshot.effective_tool_name_policy, "provider_safe_v1");
    }

    #[test]
    fn map_diagnostics_snapshot_maps_proto_readiness() {
        let readiness = ProtoReadinessSnapshot {
            snapshot_id: "ready-1".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            overall_state: "READY".to_owned(),
            checks: vec![ProtoReadinessCheckSnapshot {
                check_id: "check-1".to_owned(),
                category: "runtime".to_owned(),
                state: "READY".to_owned(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let snapshot = map_readiness_snapshot(readiness);
        assert_eq!(snapshot.snapshot_id, "ready-1");
        assert_eq!(snapshot.workspace_id, "workspace-1");
        assert_eq!(snapshot.overall_state, "READY");
        assert_eq!(snapshot.checks.len(), 1);
        assert_eq!(snapshot.checks[0].check_id, "check-1");
    }

    #[test]
    fn map_skill_snapshot_maps_proto_candidate() {
        let candidate = ProtoSkillCandidateSnapshot {
            skill_candidate_id: "candidate-1".to_owned(),
            title: "Summarizer".to_owned(),
            state: "PROPOSED".to_owned(),
            confidence: 80,
            ..Default::default()
        };
        let snapshot = map_skill_candidate_snapshot(candidate);
        assert_eq!(snapshot.skill_candidate_id, "candidate-1");
        assert_eq!(snapshot.title, "Summarizer");
        assert_eq!(snapshot.state, "PROPOSED");
        assert_eq!(snapshot.confidence, 80);
    }

    #[test]
    fn map_profile_snapshot_maps_proto_fact() {
        let fact = ProtoProfileFactSnapshot {
            profile_fact_id: "fact-1".to_owned(),
            profile_key: "tone".to_owned(),
            value: "direct".to_owned(),
            confidence: 90,
            ..Default::default()
        };
        let snapshot = map_profile_fact_snapshot(fact);
        assert_eq!(snapshot.profile_fact_id, "fact-1");
        assert_eq!(snapshot.profile_key, "tone");
        assert_eq!(snapshot.value, "direct");
        assert_eq!(snapshot.confidence, 90);
    }

    #[test]
    fn map_autonomy_snapshot_maps_proto_level() {
        let level = ProtoAutonomyLevelSnapshot {
            workspace_id: "workspace-1".to_owned(),
            level: "supervised".to_owned(),
        };
        let snapshot = map_autonomy_level_snapshot(level);
        assert_eq!(snapshot.workspace_id, "workspace-1");
        assert_eq!(snapshot.level, "supervised");
    }

    #[test]
    fn map_stewardship_snapshot_maps_proto_goal() {
        let goal = ProtoStewardshipGoalSnapshot {
            goal_id: "goal-1".to_owned(),
            title: "Ship M2".to_owned(),
            state: "OPEN".to_owned(),
            ..Default::default()
        };
        let snapshot = map_stewardship_goal_snapshot(goal);
        assert_eq!(snapshot.goal_id, "goal-1");
        assert_eq!(snapshot.title, "Ship M2");
        assert_eq!(snapshot.state, "OPEN");
    }

    #[test]
    fn map_memory_snapshot_maps_proto_evidence() {
        let evidence = ProtoMemoryEvidenceChunkSnapshot {
            chunk_id: "chunk-1".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            normalized_content: "remember this".to_owned(),
            ..Default::default()
        };
        let snapshot = map_memory_evidence_snapshot(evidence);
        assert_eq!(snapshot.chunk_id, "chunk-1");
        assert_eq!(snapshot.workspace_id, "workspace-1");
        assert_eq!(snapshot.normalized_content, "remember this");
    }

    #[test]
    fn map_compatibility_snapshot_maps_proto_entry() {
        let entry = ProtoCompatibilityEntry {
            entry_id: "compat-1".to_owned(),
            legacy_surface: "cli".to_owned(),
            replacement_surface: "client".to_owned(),
            status: "supported".to_owned(),
            operator_action: "none".to_owned(),
            evidence_ref: "evidence-1".to_owned(),
        };
        let snapshot = map_compatibility_entry_snapshot(entry);
        assert_eq!(snapshot.entry_id, "compat-1");
        assert_eq!(snapshot.legacy_surface, "cli");
        assert_eq!(snapshot.status, "supported");
    }
    #[test]
    fn skill_catalog_client_mapping_types_all_current_availabilities() {
        let mut setup = skill_catalog_entry_fixture();
        setup.availability = "skill.catalog.setup_needed".to_owned();
        let setup = map_skill_catalog_entry_snapshot(setup).unwrap();
        assert_eq!(setup.availability, SkillCatalogAvailability::SetupNeeded);
        assert_eq!(
            serde_json::to_value(&setup.availability).unwrap(),
            "skill.catalog.setup_needed"
        );

        let mut disabled = skill_catalog_entry_fixture();
        disabled.availability = "skill.catalog.disabled".to_owned();
        let disabled = map_skill_catalog_entry_snapshot(disabled).unwrap();
        assert_eq!(disabled.availability, SkillCatalogAvailability::Disabled);
        assert_eq!(
            serde_json::to_value(&disabled.availability).unwrap(),
            "skill.catalog.disabled"
        );
    }
}

pub(crate) fn missing_skill_authoring_field(field: &str) -> ClientError {
    ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: format!("{field} missing from skill authoring response"),
    }
}

pub(crate) fn map_skill_authoring_create_snapshot(
    snapshot: zen_agent_proto::control::SkillAuthoringCreateSnapshot,
) -> Result<SkillAuthoringCreateSnapshot, ClientError> {
    Ok(SkillAuthoringCreateSnapshot {
        workspace_id: snapshot.workspace_id,
        stable_name: snapshot.stable_name,
        relative_package_path: snapshot.relative_package_path,
        posture: SkillAuthoringPosture::from_wire(snapshot.posture),
        check: map_skill_authoring_check_snapshot(
            snapshot
                .check
                .ok_or_else(|| missing_skill_authoring_field("create.check"))?,
        )?,
        failure_reason: snapshot
            .failure_reason
            .map(SkillAuthoringReasonCode::from_wire),
        next_action: SkillAuthoringActionCode::from_wire(snapshot.next_action),
    })
}

pub(crate) fn map_skill_authoring_check_snapshot(
    snapshot: zen_agent_proto::control::SkillAuthoringCheckSnapshot,
) -> Result<SkillAuthoringCheckSnapshot, ClientError> {
    Ok(SkillAuthoringCheckSnapshot {
        workspace_id: snapshot.workspace_id,
        stable_name: snapshot.stable_name,
        catalog_fingerprint: snapshot.catalog_fingerprint,
        posture: SkillAuthoringPosture::from_wire(snapshot.posture),
        issues: snapshot
            .issues
            .into_iter()
            .map(map_skill_authoring_issue_snapshot)
            .collect(),
        counts: map_skill_authoring_issue_counts(
            snapshot
                .counts
                .ok_or_else(|| missing_skill_authoring_field("check.counts"))?,
        ),
        next_action: SkillAuthoringActionCode::from_wire(snapshot.next_action),
    })
}

pub(crate) fn map_skill_authoring_dry_run_snapshot(
    snapshot: zen_agent_proto::control::SkillAuthoringDryRunSnapshot,
) -> Result<SkillAuthoringDryRunSnapshot, ClientError> {
    Ok(SkillAuthoringDryRunSnapshot {
        check: map_skill_authoring_check_snapshot(
            snapshot
                .check
                .ok_or_else(|| missing_skill_authoring_field("dry_run.check"))?,
        )?,
        simulation_posture: SkillAuthoringSimulationPosture::from_wire(snapshot.simulation_posture),
        attachment_reasons: snapshot
            .attachment_reasons
            .into_iter()
            .map(SkillAuthoringReasonCode::from_wire)
            .collect(),
        blocks: snapshot
            .blocks
            .into_iter()
            .map(map_skill_authoring_block_summary_snapshot)
            .collect(),
        rendered_preview: snapshot.rendered_preview,
        rendered_digest: snapshot.rendered_digest,
        estimated_bytes: snapshot.estimated_bytes,
        estimated_tokens: snapshot.estimated_tokens,
        limit_bytes: snapshot.limit_bytes,
        budget_posture: SkillAuthoringBudgetPosture::from_wire(snapshot.budget_posture),
        requirements: snapshot
            .requirements
            .into_iter()
            .map(map_skill_authoring_requirement_snapshot)
            .collect(),
        would_require: snapshot
            .would_require
            .into_iter()
            .map(map_skill_authoring_would_require_snapshot)
            .collect(),
        side_effects: SkillAuthoringReasonCode::from_wire(snapshot.side_effects),
    })
}

fn map_skill_authoring_issue_counts(
    counts: zen_agent_proto::control::SkillAuthoringIssueCounts,
) -> SkillAuthoringIssueCountsSnapshot {
    SkillAuthoringIssueCountsSnapshot {
        errors: counts.errors,
        warnings: counts.warnings,
        infos: counts.infos,
    }
}

fn map_skill_authoring_issue_snapshot(
    issue: zen_agent_proto::control::SkillAuthoringIssueSnapshot,
) -> SkillAuthoringIssueSnapshot {
    SkillAuthoringIssueSnapshot {
        severity: SkillAuthoringSeverity::from_wire(issue.severity),
        code: SkillAuthoringIssueCode::from_wire(issue.code),
        source_kind: SkillAuthoringSourceKind::from_wire(issue.source_kind),
        relative_source_path: issue.relative_source_path,
        line: issue.line,
        column: issue.column,
        message: issue.message,
        next_action: SkillAuthoringActionCode::from_wire(issue.next_action),
    }
}

fn map_skill_authoring_block_summary_snapshot(
    block: zen_agent_proto::control::SkillAuthoringBlockSummarySnapshot,
) -> SkillAuthoringBlockSummarySnapshot {
    SkillAuthoringBlockSummarySnapshot {
        title: block.title,
        estimated_bytes: block.estimated_bytes,
        included: block.included,
        reason: block.reason.map(SkillAuthoringReasonCode::from_wire),
    }
}

fn map_skill_authoring_requirement_snapshot(
    requirement: zen_agent_proto::control::SkillAuthoringRequirementSnapshot,
) -> SkillAuthoringRequirementSnapshot {
    SkillAuthoringRequirementSnapshot {
        kind: SkillAuthoringRequirementKind::from_wire(requirement.kind),
        name: requirement.name,
        available: requirement.available,
    }
}

fn map_skill_authoring_would_require_snapshot(
    evidence: zen_agent_proto::control::SkillAuthoringWouldRequireSnapshot,
) -> SkillAuthoringWouldRequireSnapshot {
    SkillAuthoringWouldRequireSnapshot {
        kind: SkillAuthoringWouldRequireKind::from_wire(evidence.kind),
        reason: SkillAuthoringReasonCode::from_wire(evidence.reason),
    }
}

pub(crate) fn map_model_reliability_snapshot(
    snapshot: zen_agent_proto::control::ModelReliabilitySnapshot,
) -> ModelReliabilitySnapshot {
    ModelReliabilitySnapshot {
        transient_recovery_enabled: snapshot.transient_recovery_enabled,
        max_attempts_per_provider: snapshot.max_attempts_per_provider,
        max_total_attempts: snapshot.max_total_attempts,
        base_delay_ms: snapshot.base_delay_ms,
        max_delay_ms: snapshot.max_delay_ms,
        client_rebuild_after_failures: snapshot.client_rebuild_after_failures,
        fallback_enabled: snapshot.fallback_enabled,
        active_attempt_id: non_empty(snapshot.active_attempt_id),
        provider_generation: snapshot.provider_generation,
        recovery_path: non_empty(snapshot.recovery_path),
    }
}

pub(crate) fn map_assistant_terminal_snapshot(
    snapshot: zen_agent_proto::control::AssistantTerminalSnapshot,
) -> AssistantTerminalSnapshot {
    AssistantTerminalSnapshot {
        category: snapshot.category,
        display_message: snapshot.display_message,
        partial_output_preserved: snapshot.partial_output_preserved,
    }
}

#[cfg(test)]
mod reliability_tests {
    use super::*;

    #[test]
    fn model_reliability_mapping_normalizes_empty_optional_strings() {
        let mapped =
            map_model_reliability_snapshot(zen_agent_proto::control::ModelReliabilitySnapshot {
                transient_recovery_enabled: true,
                max_attempts_per_provider: 3,
                max_total_attempts: 5,
                base_delay_ms: 100,
                max_delay_ms: 2_000,
                client_rebuild_after_failures: None,
                fallback_enabled: false,
                active_attempt_id: String::new(),
                provider_generation: 2,
                recovery_path: String::new(),
            });

        assert_eq!(mapped.active_attempt_id, None);
        assert_eq!(mapped.recovery_path, None);
        assert_eq!(mapped.client_rebuild_after_failures, None);
        assert_eq!(mapped.provider_generation, 2);
    }
}
