use zen_agent_proto::control::{
    ApprovalRequestSnapshot as ProtoApprovalRequestSnapshot,
    BackgroundJobSnapshot as ProtoBackgroundJobSnapshot,
    BudgetUsageSnapshot as ProtoBudgetUsageSnapshot,
    EcosystemSourceSnapshot as ProtoEcosystemSourceSnapshot,
    EcosystemToolSnapshot as ProtoEcosystemToolSnapshot,
    LocalEcosystemSnapshot as ProtoLocalEcosystemSnapshot,
    ManagedRuntimeStatusSnapshot as ProtoManagedRuntimeStatusSnapshot,
    McpResourceReadOutcomeSnapshot as ProtoMcpResourceReadOutcomeSnapshot,
    McpRuntimeDiagnosticsSnapshot as ProtoMcpRuntimeDiagnosticsSnapshot,
    McpServerDiagnosticsSnapshot as ProtoMcpServerDiagnosticsSnapshot,
    McpToolInvokeOutcomeSnapshot as ProtoMcpToolInvokeOutcomeSnapshot,
    MemoryDepositionDiagnosticsSnapshot as ProtoMemoryDepositionDiagnosticsSnapshot,
    MemoryRecallToolDiagnosticsSnapshot as ProtoMemoryRecallToolDiagnosticsSnapshot,
    RuntimeEventSnapshot as ProtoRuntimeEventSnapshot,
    TaskEventSnapshot as ProtoTaskEventSnapshot,
    ToolCallSnapshot as ProtoToolCallSnapshot,
    ToolDiagnosticsEntrySnapshot as ProtoToolDiagnosticsEntrySnapshot,
    ToolDiagnosticsSnapshot as ProtoToolDiagnosticsSnapshot,
    ToolRegistryConflictSnapshot as ProtoToolRegistryConflictSnapshot,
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
pub use zen_agent_client::autonomy::*;
pub use zen_agent_client::stewardship::*;
pub use zen_agent_client::memory::*;
pub use zen_agent_client::compatibility::*;
pub use zen_agent_client::snapshots::*;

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

