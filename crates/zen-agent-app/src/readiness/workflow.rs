use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    FeishuCallbackEvidence, FeishuChannelCheckEvidence, FeishuChannelConfig,
    FeishuChannelReadinessState, FeishuChannelReasonCode, LocalEcosystemSnapshot,
    LocalExecutableSourceSnapshot, McpReadinessReasonCode, McpServerReadinessState,
    ReadinessCheckCategory, ReadinessSideEffectMode, ReadinessState,
};
use zen_agent_ports::{SessionSkillMetricsRollup, SessionSkillStoreCounts};

use super::snapshot::{
    ReadinessCheckSnapshot, ReadinessSnapshot, ReadinessSummarySnapshot, SandboxReadinessInput,
};
use crate::channel::snapshot::FeishuProductionConfigSnapshot;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasicReadinessInput {
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub session_found: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessBuildInput {
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub checks: Vec<ReadinessCheckSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderReadinessInput {
    pub provider: String,
    pub model: String,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
    pub max_context_units: Option<u32>,
    pub tool_prompt_requested: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderProfileReadinessInput {
    pub active_profile_name: Option<String>,
    pub provider: Option<String>,
    pub provider_family: Option<String>,
    pub api_format: Option<String>,
    pub api_version: Option<String>,
    pub endpoint_posture: Option<String>,
    pub base_url_host_summary: Option<String>,
    pub credential_ref: Option<String>,
    pub credential_state: Option<String>,
    pub default_model: Option<String>,
    pub active_model: Option<String>,
    pub allowed_model_count: usize,
    pub tool_calls_state: String,
    pub streaming_state: String,
    pub max_context_units: Option<u32>,
    pub auto_compact_threshold: Option<u32>,
    pub readiness_state: String,
    pub trust_policy_ref: Option<String>,
    pub trust_policy_state: Option<String>,
    pub reason_codes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExternalSourceTrustReadinessSourceInput {
    pub source_kind: String,
    pub source_id: String,
    pub trust_policy_ref: Option<String>,
    pub readiness_state: String,
    pub allowed_credential_scopes: Vec<String>,
    pub requested_credential_scope: Option<String>,
    pub allowed_transports: Vec<String>,
    pub requested_transport: Option<String>,
    pub allow_network_egress: bool,
    pub allow_local_process: bool,
    pub secret_injection_mode: String,
    pub diagnostics_visibility: String,
    pub approval_requirement_override: Option<String>,
    pub redaction_policy_ref: Option<String>,
    pub reason_code: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExternalSourceTrustReadinessInput {
    pub source_count: usize,
    pub trusted_count: usize,
    pub needs_review_count: usize,
    pub blocked_count: usize,
    pub missing_policy_count: usize,
    pub reason_codes: Vec<String>,
    pub sources: Vec<ExternalSourceTrustReadinessSourceInput>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeishuChannelReadinessInput {
    pub channel_kind: String,
    pub adapter_id: String,
    pub config: Option<FeishuChannelConfig>,
    pub credential_refs_present: bool,
    pub callback_url_valid: bool,
    pub encryption_posture_valid: bool,
    pub network_egress_allowed: bool,
    pub trust_policy_state: Option<String>,
    pub latest_channel_check_evidence: Option<FeishuChannelCheckEvidence>,
    pub latest_callback_evidence: Option<FeishuCallbackEvidence>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CredentialReadinessReferenceInput {
    pub credential_ref: String,
    pub kind: String,
    pub scope: String,
    pub source: String,
    pub state: String,
    pub missing_env_key: Option<String>,
    pub last_checked_at: Option<String>,
    pub rotation_hint: Option<String>,
    pub redaction_marker: String,
    pub reason_code: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CredentialReadinessInput {
    pub total_count: usize,
    pub configured_count: usize,
    pub missing_count: usize,
    pub invalid_count: usize,
    pub disabled_count: usize,
    pub setup_needed_count: usize,
    pub missing_env_keys: Vec<String>,
    pub redaction_markers: Vec<String>,
    pub reason_codes: Vec<String>,
    pub references: Vec<CredentialReadinessReferenceInput>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HookReadinessInput {
    pub total_count: usize,
    pub enabled_count: usize,
    pub disabled_count: usize,
    pub blocked_count: usize,
    pub setup_needed_count: usize,
    pub audit_only_count: usize,
    pub external_execution_blocked_count: usize,
    pub trusted_count: usize,
    pub needs_review_count: usize,
    pub trust_blocked_count: usize,
    pub unknown_trust_count: usize,
    pub supported_lifecycle_events: Vec<String>,
    pub blocked_reasons: Vec<String>,
    pub reason_codes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolReadinessInput {
    pub registered_tool_count: u32,
    pub visible_tool_count: u32,
    pub conflict_count: u32,
    pub toolsets: Vec<String>,
    pub requested_tool_name: Option<String>,
    pub requested_tool_visible: bool,
    pub requested_tool_conflicted: bool,
    pub hidden_reason_codes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoderToolPlaceholderReadinessInput {
    pub tool_name: String,
    pub permission_level: String,
    pub toolset: String,
    pub requires_approval: bool,
    pub availability: String,
    pub side_effects: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoderToolReadinessInput {
    pub contract_ready: bool,
    pub registered_placeholder_count: usize,
    pub edit_available: bool,
    pub patch_available: bool,
    pub git_readonly_available: bool,
    pub reason_codes: Vec<String>,
    pub tools: Vec<CoderToolPlaceholderReadinessInput>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillReadinessInput {
    pub requested_skill_names: Vec<String>,
    pub attached_skill_names: Vec<String>,
    pub skipped: Vec<SkillReadinessSkip>,
    pub missing_skill_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillReadinessSkip {
    pub skill_name: String,
    pub reason_code: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillPackageReadinessCheckInput {
    pub package_count: u32,
    pub disabled_count: u32,
    pub setup_needed_count: u32,
    pub blocked_count: u32,
    pub script_warning_count: u32,
    pub reason_codes: Vec<String>,
    pub evidence_json: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManagedRuntimeReadinessInput {
    pub runtime_count: u32,
    pub ready_count: u32,
    pub setup_needed_count: u32,
    pub blocked_count: u32,
    pub reason_codes: Vec<String>,
    pub evidence_json: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillLifecycleReadinessCheckInput {
    pub active_version_count: u32,
    pub rollback_capable_entry_count: u32,
    pub candidate_needs_review_count: u32,
    pub reason_codes: Vec<String>,
    pub evidence_json: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalExecutableSourceReadinessInput {
    pub source_kind: String,
    pub source_id: String,
    pub source_version: String,
    pub display_name: String,
    pub enabled: bool,
    pub state: String,
    pub reason_code: String,
    pub trust_policy_ref: Option<String>,
    pub required_sandbox_capabilities: Vec<String>,
    pub requires_approval_count: usize,
    pub tool_count: usize,
    pub normalized_tool_names: Vec<String>,
    pub required_env_names: Vec<String>,
    pub required_config_keys: Vec<String>,
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcosystemReadinessInput {
    pub snapshot: LocalEcosystemSnapshot,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalExecutableSourcesReadinessInput {
    pub source_count: usize,
    pub plugin_source_count: usize,
    pub skill_package_source_count: usize,
    pub tool_count: usize,
    pub enabled_count: usize,
    pub disabled_count: usize,
    pub invalid_manifest_count: usize,
    pub trust_blocked_count: usize,
    pub sandbox_blocked_count: usize,
    pub setup_needed_count: usize,
    pub conflicted_count: usize,
    pub approval_required_count: usize,
    pub reason_codes: Vec<String>,
    pub sources: Vec<LocalExecutableSourceReadinessInput>,
}

pub fn build_local_executable_sources_readiness_input(
    snapshots: Vec<LocalExecutableSourceSnapshot>,
) -> LocalExecutableSourcesReadinessInput {
    let sources = snapshots
        .iter()
        .map(|source| LocalExecutableSourceReadinessInput {
            source_kind: source.source_kind.as_str().to_owned(),
            source_id: source.source_id.clone(),
            source_version: source.source_version.clone(),
            display_name: source.display_name.clone(),
            enabled: source.enabled,
            state: source.state.as_str().to_owned(),
            reason_code: source.reason_code.as_str().to_owned(),
            trust_policy_ref: source.trust_policy_ref.clone(),
            required_sandbox_capabilities: source.required_sandbox_capabilities.clone(),
            requires_approval_count: source.requires_approval_count,
            tool_count: source.tool_count,
            normalized_tool_names: source
                .tools
                .iter()
                .map(|tool| tool.normalized_tool_name.clone())
                .collect(),
            required_env_names: source
                .tools
                .iter()
                .flat_map(|tool| tool.required_env_names.clone())
                .collect(),
            required_config_keys: source
                .tools
                .iter()
                .flat_map(|tool| tool.required_config_keys.clone())
                .collect(),
            next_action: source.next_action.clone(),
        })
        .collect::<Vec<_>>();

    LocalExecutableSourcesReadinessInput {
        source_count: snapshots.len(),
        plugin_source_count: snapshots
            .iter()
            .filter(|source| source.source_kind.as_str() == "plugin.local")
            .count(),
        skill_package_source_count: snapshots
            .iter()
            .filter(|source| source.source_kind.as_str() == "skill_package.local")
            .count(),
        tool_count: snapshots.iter().map(|source| source.tool_count).sum(),
        enabled_count: snapshots.iter().filter(|source| source.enabled).count(),
        disabled_count: snapshots
            .iter()
            .filter(|source| source.state.as_str() == "disabled")
            .count(),
        invalid_manifest_count: snapshots
            .iter()
            .filter(|source| source.state.as_str() == "invalid_manifest")
            .count(),
        trust_blocked_count: snapshots
            .iter()
            .filter(|source| source.state.as_str() == "trust_blocked")
            .count(),
        sandbox_blocked_count: snapshots
            .iter()
            .filter(|source| source.state.as_str() == "sandbox_blocked")
            .count(),
        setup_needed_count: snapshots
            .iter()
            .filter(|source| source.state.as_str() == "setup_needed")
            .count(),
        conflicted_count: snapshots
            .iter()
            .filter(|source| source.state.as_str() == "conflicted")
            .count(),
        approval_required_count: snapshots
            .iter()
            .map(|source| source.requires_approval_count)
            .sum(),
        reason_codes: snapshots
            .iter()
            .map(|source| source.reason_code.as_str().to_owned())
            .collect(),
        sources,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptContextReadinessInput {
    pub used_context_units: u32,
    pub max_context_units: u32,
    pub pressure_state: String,
    pub memory_count: usize,
    pub profile_fact_count: usize,
    pub skill_block_count: usize,
    pub replay_event_count: usize,
    pub used_compressed_projection: bool,
    pub projection_through_sequence_no: Option<i64>,
    pub profile_context_state: String,
    pub recovery_note: String,
    pub compression_layer: Option<String>,
    pub latest_checkpoint_id: Option<String>,
    pub checkpoint_gap: Option<i64>,
    pub microcompact_available: bool,
    pub reactive_retry_available: bool,
    pub latest_retry_state: Option<String>,
    pub input_units: u32,
    pub projected_output_units: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmCompactionReadinessInput {
    pub policy_enabled: bool,
    pub configured_mode: String,
    pub provider_capable: bool,
    pub breaker_state: String,
    pub breaker_reason: Option<String>,
    pub consecutive_failures: u32,
    pub latest_attempt_state: Option<String>,
    pub latest_fallback_reason: Option<String>,
    pub deterministic_fallback_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSkillReadinessInput {
    pub proposal_store_configured: bool,
    pub state_store_configured: bool,
    pub operations_store_configured: bool,
    pub store_counts: Option<SessionSkillStoreCounts>,
    pub store_error: bool,
    pub discovery_tools_enabled: bool,
    pub recommend_tool_registered: bool,
    pub preview_tool_registered: bool,
    pub recommend_tool_visible: bool,
    pub preview_tool_visible: bool,
    pub proposal_creation_enabled: bool,
    pub prompt_inheritance_enabled: bool,
    pub cleanup_enabled: bool,
    pub metrics: Option<SessionSkillMetricsRollup>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryDepositionReadinessInput {
    pub policy_enabled: bool,
    pub archivist_mode: String,
    pub archivist_trigger: String,
    pub store_available: bool,
    pub latest_candidate_count: Option<u32>,
    pub latest_run_count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicySandboxBudgetReadinessInput {
    pub session_id: Option<String>,
    pub requested_tool_name: Option<String>,
    pub requested_tool_requires_approval: bool,
    pub requested_tool_missing_sandbox_capabilities: Vec<String>,
    pub approval_required_tool_names: Vec<String>,
    pub consumed_tool_units: Option<u32>,
    pub max_tool_units: Option<u32>,
    pub estimated_tool_units: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellReadinessInput {
    pub classification: Option<String>,
    pub reason_code: Option<String>,
    pub hint: Option<String>,
    pub command_preview_present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathReadinessInput {
    pub state: Option<String>,
    pub reason_code: Option<String>,
    pub normalized_path_hint: Option<String>,
    pub path_preview_present: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpServerStaticReadinessInput {
    pub server_id: String,
    pub display_name: String,
    pub state: String,
    pub reason_code: String,
    pub enabled: bool,
    pub transport: String,
    pub read_only: bool,
    pub startup_policy: String,
    pub credential_refs: Vec<String>,
    pub allowed_tool_name_prefixes: Vec<String>,
    pub allowed_resource_uri_prefixes: Vec<String>,
    pub trust_policy_ref: Option<String>,
    pub trust_state: String,
    pub allow_local_process: bool,
    pub allow_network_egress: bool,
    pub next_action: Option<String>,
    pub authorization_state: Option<String>,
    pub authorization_reason_code: Option<String>,
    pub authorization_expiry: Option<String>,
    pub authorization_redaction_marker: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpServerStaticReadinessConfigInput {
    pub server_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: String,
    pub read_only: bool,
    pub startup_policy: String,
    pub env_keys: Vec<String>,
    pub credential_refs: Vec<String>,
    pub allowed_tool_name_prefixes: Vec<String>,
    pub allowed_resource_uri_prefixes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpServerStaticReadinessErrorInput {
    pub file_name: String,
    pub reason_code: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpStaticReadinessInput {
    pub config_count: usize,
    pub enabled_count: usize,
    pub invalid_count: usize,
    pub conflict_count: usize,
    pub server_states: Vec<String>,
    pub next_actions: Vec<String>,
    pub trust_sources: Vec<ExternalSourceTrustReadinessSourceInput>,
    pub servers: Vec<McpServerStaticReadinessInput>,
    pub conflict_owners: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct RegistryStaticReadinessSourceInput {
    pub registry_id: String,
    pub display_name: String,
    pub transport: String,
    pub enabled: bool,
    pub state: String,
    pub reason_code: String,
    pub trust_policy_ref: Option<String>,
    pub trust_state: String,
    pub credential_refs: Vec<String>,
    pub index_url_summary: String,
    pub network_egress_allowed: bool,
    pub latest_refresh_reason_code: Option<String>,
    pub latest_refresh_entry_count: Option<usize>,
    pub latest_refresh_blocked_entry_count: Option<usize>,
    pub latest_refresh_degraded_entry_count: Option<usize>,
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegistryStaticReadinessInput {
    pub source_count: usize,
    pub invalid_count: usize,
    pub trust_blocked_count: usize,
    pub credential_missing_count: usize,
    pub sources: Vec<RegistryStaticReadinessSourceInput>,
}

pub fn build_mcp_server_static_readiness_input(
    config: McpServerStaticReadinessConfigInput,
    trust: &ExternalSourceTrustReadinessSourceInput,
) -> McpServerStaticReadinessInput {
    let trust_blocked = trust.readiness_state == "blocked"
        || trust.reason_code.as_deref() == Some("external_source_trust.blocked")
        || trust.reason_code.as_deref() == Some("mcp.trust.blocked");
    let trust_review =
        trust.readiness_state == "needs_review" || trust.readiness_state == "unknown";
    let state = if !config.enabled {
        McpServerReadinessState::Disabled
    } else if trust_blocked {
        McpServerReadinessState::TrustBlocked
    } else if trust_review {
        McpServerReadinessState::SetupNeeded
    } else {
        McpServerReadinessState::CatalogVisible
    };
    let reason_code = if !config.enabled {
        McpReadinessReasonCode::ConfigDisabled
    } else if trust_blocked {
        McpReadinessReasonCode::TrustBlocked
    } else if trust_review {
        McpReadinessReasonCode::TrustMissingPolicy
    } else {
        McpReadinessReasonCode::StaticReady
    };

    McpServerStaticReadinessInput {
        server_id: config.server_id.clone(),
        display_name: config.display_name,
        state: state.as_str().to_owned(),
        reason_code: reason_code.as_str().to_owned(),
        enabled: config.enabled,
        transport: config.transport,
        read_only: config.read_only,
        startup_policy: config.startup_policy,
        credential_refs: config
            .env_keys
            .iter()
            .map(|key| format!("env:{key}"))
            .chain(config.credential_refs)
            .collect(),
        allowed_tool_name_prefixes: config.allowed_tool_name_prefixes,
        allowed_resource_uri_prefixes: config.allowed_resource_uri_prefixes,
        trust_policy_ref: trust.trust_policy_ref.clone(),
        trust_state: trust.readiness_state.clone(),
        allow_local_process: trust.allow_local_process,
        allow_network_egress: trust.allow_network_egress,
        next_action: trust
            .reason_code
            .as_ref()
            .map(|_| format!("Review MCP trust policy for {}.", config.server_id)),
        authorization_state: None,
        authorization_reason_code: None,
        authorization_expiry: None,
        authorization_redaction_marker: None,
    }
}

pub fn build_registry_static_readiness_check(
    input: RegistryStaticReadinessInput,
) -> ReadinessCheckSnapshot {
    let state = if input.invalid_count > 0
        || input.trust_blocked_count > 0
        || input.credential_missing_count > 0
    {
        ReadinessState::Blocked
    } else if input.source_count == 0 {
        ReadinessState::Ready
    } else {
        ReadinessState::Warning
    };

    let reason_code = if input.source_count == 0 {
        "readiness.registry.none_configured"
    } else if input.invalid_count > 0 {
        "readiness.registry.invalid_config"
    } else if input.trust_blocked_count > 0 {
        "readiness.registry.trust_blocked"
    } else if input.credential_missing_count > 0 {
        "readiness.registry.credential_missing"
    } else {
        "readiness.registry.review_needed"
    };

    let next_action = input
        .sources
        .iter()
        .find_map(|source| source.next_action.clone());
    let latest_refresh = input
        .sources
        .iter()
        .filter_map(|source| {
            source
                .latest_refresh_reason_code
                .as_ref()
                .map(|reason_code| {
                    serde_json::json!({
                        "registry_id": source.registry_id,
                        "reason_code": reason_code,
                        "entry_count": source.latest_refresh_entry_count,
                        "blocked_entry_count": source.latest_refresh_blocked_entry_count,
                        "degraded_entry_count": source.latest_refresh_degraded_entry_count,
                    })
                })
        })
        .collect::<Vec<_>>();

    readiness_check(
        "registry.static_config",
        ReadinessCheckCategory::Diagnostics,
        state,
        reason_code,
        "remote registry static readiness is side-effect-free",
        serde_json::json!({
            "source_count": input.source_count,
            "invalid_count": input.invalid_count,
            "trust_blocked_count": input.trust_blocked_count,
            "credential_missing_count": input.credential_missing_count,
            "side_effects": ReadinessSideEffectMode::None.as_str(),
            "sources": input.sources,
            "latest_refresh": latest_refresh,
        }),
        next_action,
    )
}

pub fn build_invalid_mcp_server_static_readiness_input(
    error: McpServerStaticReadinessErrorInput,
) -> McpServerStaticReadinessInput {
    McpServerStaticReadinessInput {
        server_id: error.file_name.clone(),
        display_name: error.file_name.clone(),
        state: McpServerReadinessState::InvalidConfig.as_str().to_owned(),
        reason_code: error.reason_code,
        enabled: false,
        transport: "unknown".to_owned(),
        read_only: false,
        startup_policy: "unknown".to_owned(),
        credential_refs: vec![],
        allowed_tool_name_prefixes: vec![],
        allowed_resource_uri_prefixes: vec![],
        trust_policy_ref: None,
        trust_state: "unknown".to_owned(),
        allow_local_process: false,
        allow_network_egress: false,
        next_action: Some(format!(
            "Fix invalid MCP config {}: {}",
            error.file_name, error.message
        )),
        authorization_state: None,
        authorization_reason_code: None,
        authorization_expiry: None,
        authorization_redaction_marker: None,
    }
}

pub fn build_basic_readiness_snapshot(input: BasicReadinessInput) -> Result<ReadinessSnapshot> {
    let check = foundation_check(&input)?;
    build_readiness_snapshot(ReadinessBuildInput {
        workspace_id: input.workspace_id,
        session_id: input.session_id,
        checks: vec![check],
    })
}

pub fn build_readiness_snapshot(input: ReadinessBuildInput) -> Result<ReadinessSnapshot> {
    let summary = summarize_checks(&input.checks);
    let overall_state = overall_state(&summary);
    let next_actions = input
        .checks
        .iter()
        .filter_map(|check| check.next_action.clone())
        .collect::<Vec<_>>();

    Ok(ReadinessSnapshot {
        snapshot_id: Uuid::new_v4().to_string(),
        generated_at: OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?,
        workspace_id: input.workspace_id,
        session_id: input.session_id,
        overall_state: overall_state.as_str().to_owned(),
        checks: input.checks,
        summary,
        next_actions,
        side_effects: ReadinessSideEffectMode::None.as_str().to_owned(),
    })
}

pub fn build_sandbox_readiness_check(input: SandboxReadinessInput) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = sandbox_readiness_verdict(&input);
    let mut blocking_reasons = input.blocking_reasons.clone();
    if state == ReadinessState::Blocked && !blocking_reasons.iter().any(|item| item == reason_code)
    {
        blocking_reasons.push(reason_code.to_owned());
    }
    readiness_check(
        "sandbox.execution",
        ReadinessCheckCategory::Sandbox,
        state,
        reason_code,
        message,
        serde_json::json!({
            "configured": input.configured,
            "backend": input.backend,
            "backend_state": input.backend_state,
            "backend_reason": input.backend_reason,
            "capability_state": input.capability_state,
            "attestation": input.attestation,
            "authority_store_state": input.authority_store_state,
            "authority_schema": input.authority_schema,
            "runtime_epoch": input.runtime_epoch,
            "audit_breaker_state": input.audit_breaker_state,
            "unresolved_incidents": input.unresolved_incidents,
            "image_state": input.image_state,
            "image_digest": input.image_digest,
            "docker_cli_state": input.docker_cli_state,
            "docker_daemon_state": input.docker_daemon_state,
            "output_broker_state": input.output_broker_state,
            "startup_recovery_state": input.startup_recovery_state,
            "startup_more_work": input.startup_more_work,
            "blocking_reasons": blocking_reasons,
            "side_effects": ReadinessSideEffectMode::None.as_str(),
        }),
        next_action.map(str::to_owned),
    )
}

fn sandbox_readiness_verdict(
    input: &SandboxReadinessInput,
) -> (
    ReadinessState,
    &'static str,
    &'static str,
    Option<&'static str>,
) {
    if !input.configured {
        return (
            ReadinessState::Warning,
            "readiness.sandbox.not_configured",
            "sandbox execution is not configured",
            Some("Configure a verified sandbox backend before process execution."),
        );
    }
    let blocked =
        |reason, message, action| (ReadinessState::Blocked, reason, message, Some(action));
    if input.authority_schema != "v0.20.0-m6" && !input.authority_schema.is_empty() {
        return blocked(
            "readiness.sandbox.authority_schema_mismatch",
            "sandbox approval authority schema is not the active epoch",
            "Upgrade the approval authority store before execution.",
        );
    }
    if input.authority_store_state == "unavailable" {
        return blocked(
            "readiness.sandbox.authority_unavailable",
            "sandbox approval authority store is unavailable",
            "Restore the fenced approval authority store.",
        );
    }
    if input.docker_cli_state == "unavailable" {
        return blocked(
            "readiness.sandbox.docker_cli_unavailable",
            "trusted Docker CLI is unavailable",
            "Restore the configured trusted Docker CLI.",
        );
    }
    if input.docker_daemon_state == "unavailable" {
        return blocked(
            "readiness.sandbox.docker_daemon_unavailable",
            "trusted Docker daemon is unavailable",
            "Restore the configured trusted Docker daemon.",
        );
    }
    if input.image_state == "stale" {
        return blocked(
            "readiness.sandbox.image_stale",
            "immutable sandbox image identity is stale",
            "Restore the configured immutable image identity.",
        );
    }
    if input.image_state == "unavailable" {
        return blocked(
            "readiness.sandbox.image_unavailable",
            "immutable sandbox image is unavailable",
            "Provision the configured immutable sandbox image.",
        );
    }
    if input.output_broker_state == "unavailable" {
        return blocked(
            "readiness.sandbox.output_broker_unavailable",
            "production workspace output broker is unavailable",
            "Restore the production workspace output broker.",
        );
    }
    if input.audit_breaker_state == "open" {
        return blocked(
            "readiness.sandbox.audit_breaker_open",
            "sandbox audit breaker is open",
            "Resolve audit incidents before explicitly repairing the breaker.",
        );
    }
    if input.startup_recovery_state == "incomplete" || input.startup_more_work == Some(true) {
        return blocked(
            "readiness.sandbox.startup_recovery_incomplete",
            "sandbox startup recovery is incomplete",
            "Complete sandbox startup recovery before admitting effects.",
        );
    }
    if input.backend_state == "unavailable" {
        return blocked(
            "readiness.sandbox.backend_unavailable",
            "sandbox backend is unavailable",
            "Restore the configured sandbox backend prerequisites.",
        );
    }
    // Docker-only facts are reported as not applicable / not required by native
    // local backends: that is a resolved fact, not an unknown one. Docker backends
    // keep the strict requirement so an unverifiable image identity stays blocked.
    let backend_specific_ready = if input.backend == "docker" {
        input.image_state == "available"
            && input.image_digest.is_some()
            && input.docker_cli_state == "ready"
            && input.docker_daemon_state == "ready"
            && input.output_broker_state == "ready"
    } else {
        input.image_state == "not_applicable"
            && input.docker_cli_state == "not_required"
            && input.docker_daemon_state == "not_required"
            && input.output_broker_state == "not_applicable"
    };
    let required_unknown = input.backend.trim().is_empty()
        || input.backend_state != "ready"
        || input.capability_state != "resolved"
        || input.attestation.is_none()
        || input.authority_store_state != "ready"
        || input.authority_schema.trim().is_empty()
        || input.runtime_epoch.is_none()
        || input.audit_breaker_state != "closed"
        || input.unresolved_incidents.is_none()
        || !backend_specific_ready
        || input.startup_recovery_state != "complete"
        || input.startup_more_work.is_none();
    if required_unknown {
        return blocked(
            "readiness.sandbox.required_fact_unknown",
            "a required sandbox readiness fact is unknown",
            "Resolve every required sandbox readiness fact before execution.",
        );
    }
    if input.unresolved_incidents != Some(0) {
        return blocked(
            "readiness.sandbox.audit_incidents_unresolved",
            "sandbox audit incidents remain unresolved",
            "Resolve sandbox audit incidents before execution.",
        );
    }
    if !input.blocking_reasons.is_empty() {
        return blocked(
            "readiness.sandbox.prerequisite_blocked",
            "a sandbox prerequisite is blocked",
            "Resolve the reported sandbox prerequisite before execution.",
        );
    }
    (
        ReadinessState::Ready,
        "readiness.sandbox.ready",
        "sandbox execution prerequisites are ready",
        None,
    )
}

pub fn readiness_check(
    check_id: impl Into<String>,
    category: ReadinessCheckCategory,
    state: ReadinessState,
    reason_code: impl Into<String>,
    message: impl Into<String>,
    evidence: serde_json::Value,
    next_action: Option<String>,
) -> ReadinessCheckSnapshot {
    ReadinessCheckSnapshot {
        check_id: check_id.into(),
        category: category.as_str().to_owned(),
        state: state.as_str().to_owned(),
        reason_code: reason_code.into(),
        message: message.into(),
        evidence_json: evidence.to_string(),
        next_action,
    }
}

pub fn build_provider_readiness_check(input: ProviderReadinessInput) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = if input.tool_prompt_requested
        && input.tool_calls_state != "supported"
    {
        (
            ReadinessState::Blocked,
            "readiness.provider.tool_calls_unsupported",
            "active model does not support tool calls required by the requested prompt",
            Some("Choose a model with tool-call support or remove the tool request.".to_owned()),
        )
    } else if input.streaming_state == "unsupported" {
        (
            ReadinessState::Warning,
            "readiness.provider.streaming_unsupported",
            "active provider does not support streaming",
            Some("Continue without streaming or choose a streaming-capable model.".to_owned()),
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.provider.ready",
            "active provider and model capabilities are readable",
            None,
        )
    };

    readiness_check(
        "provider.capabilities",
        ReadinessCheckCategory::Provider,
        state,
        reason_code,
        message,
        serde_json::json!({
            "provider": input.provider,
            "model": input.model,
            "streaming_state": input.streaming_state,
            "streaming_unsupported_reason": input.streaming_unsupported_reason,
            "tool_calls_state": input.tool_calls_state,
            "tool_calls_unsupported_reason": input.tool_calls_unsupported_reason,
            "max_context_units": input.max_context_units,
            "tool_prompt_requested": input.tool_prompt_requested,
        }),
        next_action,
    )
}

pub fn build_provider_profile_readiness_check(
    input: ProviderProfileReadinessInput,
) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = if input.active_profile_name.is_none()
        || input
            .reason_codes
            .iter()
            .any(|code| code == "provider_profile.missing_active")
    {
        (
            ReadinessState::Blocked,
            "readiness.provider_profile.missing_active",
            "no active provider profile is configured",
            Some("Create or switch to an active provider profile.".to_owned()),
        )
    } else if input
        .reason_codes
        .iter()
        .any(|code| code == "provider_profile.invalid_context_threshold")
    {
        (
            ReadinessState::Blocked,
            "readiness.provider_profile.invalid_context_threshold",
            "active provider profile has invalid context threshold",
            Some("Set auto_compact_threshold below max_context_units.".to_owned()),
        )
    } else if input
        .credential_state
        .as_deref()
        .is_some_and(|state| matches!(state, "missing" | "invalid" | "disabled"))
    {
        (
            ReadinessState::Blocked,
            "readiness.provider_profile.credential_blocked",
            "active provider profile credential is not usable",
            Some("Fix the credential reference or switch provider profile.".to_owned()),
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.provider_profile.ready",
            "active provider profile is readable",
            None,
        )
    };

    readiness_check(
        "provider_profile.active",
        ReadinessCheckCategory::Provider,
        state,
        reason_code,
        message,
        serde_json::json!({
            "active_profile_name": input.active_profile_name,
            "provider": input.provider,
            "provider_family": input.provider_family,
            "api_format": input.api_format,
            "api_version": input.api_version,
            "endpoint_posture": input.endpoint_posture,
            "base_url_host_summary": input.base_url_host_summary,
            "credential_ref": input.credential_ref,
            "credential_state": input.credential_state,
            "default_model": input.default_model,
            "active_model": input.active_model,
            "allowed_model_count": input.allowed_model_count,
            "tool_calls_state": input.tool_calls_state,
            "streaming_state": input.streaming_state,
            "max_context_units": input.max_context_units,
            "auto_compact_threshold": input.auto_compact_threshold,
            "readiness_state": input.readiness_state,
            "trust_policy_ref": input.trust_policy_ref,
            "trust_policy_state": input.trust_policy_state,
            "reason_codes": input.reason_codes,
            "side_effects": ReadinessSideEffectMode::None.as_str(),
        }),
        next_action,
    )
}

pub fn build_external_source_trust_readiness_check(
    input: ExternalSourceTrustReadinessInput,
) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = if input.blocked_count > 0 {
        (
            ReadinessState::Blocked,
            "readiness.external_source_trust.blocked",
            "one or more external sources are blocked by trust policy",
            Some("Review trust policy before enabling credential-backed sources.".to_owned()),
        )
    } else if input.needs_review_count > 0 || input.missing_policy_count > 0 {
        (
            ReadinessState::Warning,
            "readiness.external_source_trust.review_needed",
            "one or more external sources need trust policy review",
            Some("Add or review external source trust policy entries.".to_owned()),
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.external_source_trust.ready",
            "external source trust policy evidence is acceptable",
            None,
        )
    };

    readiness_check(
        "external_source_trust.policy",
        ReadinessCheckCategory::Policy,
        state,
        reason_code,
        message,
        serde_json::json!({
            "source_count": input.source_count,
            "trusted_count": input.trusted_count,
            "needs_review_count": input.needs_review_count,
            "blocked_count": input.blocked_count,
            "missing_policy_count": input.missing_policy_count,
            "reason_codes": input.reason_codes,
            "sources": input.sources.iter().map(|source| serde_json::json!({
                "source_kind": source.source_kind,
                "source_id": source.source_id,
                "trust_policy_ref": source.trust_policy_ref,
                "readiness_state": source.readiness_state,
                "allowed_credential_scopes": source.allowed_credential_scopes,
                "requested_credential_scope": source.requested_credential_scope,
                "allowed_transports": source.allowed_transports,
                "requested_transport": source.requested_transport,
                "allow_network_egress": source.allow_network_egress,
                "allow_local_process": source.allow_local_process,
                "secret_injection_mode": source.secret_injection_mode,
                "diagnostics_visibility": source.diagnostics_visibility,
                "approval_requirement_override": source.approval_requirement_override,
                "redaction_policy_ref": source.redaction_policy_ref,
                "reason_code": source.reason_code,
            })).collect::<Vec<_>>(),
            "side_effects": "none",
        }),
        next_action,
    )
}

pub fn build_feishu_channel_readiness_check(
    input: FeishuChannelReadinessInput,
) -> ReadinessCheckSnapshot {
    let latest_channel_check_reason_code = input
        .latest_channel_check_evidence
        .as_ref()
        .map(|evidence| evidence.reason_code.as_str().to_owned());
    let latest_callback_reason_code = input
        .latest_callback_evidence
        .as_ref()
        .map(|evidence| evidence.reason_code.as_str().to_owned());

    let Some(config) = input.config else {
        let snapshot = FeishuProductionConfigSnapshot {
            adapter_id: input.adapter_id,
            config_present: false,
            readiness_state: FeishuChannelReadinessState::Blocked.as_str().to_owned(),
            reason_codes: vec![FeishuChannelReasonCode::ConfigMissing.as_str().to_owned()],
            latest_channel_check_reason_code,
            latest_callback_reason_code,
            ..FeishuProductionConfigSnapshot::default()
        };
        return feishu_readiness_check(
            ReadinessState::Blocked,
            FeishuChannelReasonCode::ConfigMissing,
            "Feishu production config is missing",
            snapshot,
            Some(
                "Create a Feishu production channel config before enabling pilot traffic."
                    .to_owned(),
            ),
            input.trust_policy_state,
            input.network_egress_allowed,
        );
    };

    let credential_refs_present = input.credential_refs_present
        && !config.app_secret_ref.trim().is_empty()
        && !config.verification_token_ref.trim().is_empty()
        && (!config.encrypted_callback_enabled
            || config
                .encrypt_key_ref
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty()));
    let sanitized_callback_summary =
        sanitize_callback_summary(config.callback_public_url_summary.as_str());
    let callback_valid = input.callback_url_valid
        && !sanitized_callback_summary.trim().is_empty()
        && sanitized_callback_summary == config.callback_public_url_summary
        && !callback_summary_has_query_secret(config.callback_public_url_summary.as_str());
    let trust_blocked = input.trust_policy_state.as_deref() == Some("blocked");
    let egress_blocked = config.outbound_text_enabled && !input.network_egress_allowed;

    let (state, reason_code, message, next_action) = if !credential_refs_present {
        (
            ReadinessState::Blocked,
            FeishuChannelReasonCode::CredentialMissing,
            "Feishu production credential references are missing",
            Some(
                "Configure app secret, verification token, and required encrypt key refs."
                    .to_owned(),
            ),
        )
    } else if !callback_valid || !input.encryption_posture_valid {
        (
            ReadinessState::Blocked,
            FeishuChannelReasonCode::CallbackInvalid,
            "Feishu callback posture is invalid",
            Some("Review callback public URL summary and encrypted callback refs.".to_owned()),
        )
    } else if trust_blocked {
        (
            ReadinessState::Blocked,
            FeishuChannelReasonCode::ConfigReady,
            "Feishu channel config is present but trust policy is blocked",
            Some("Review Feishu channel trust policy before pilot traffic.".to_owned()),
        )
    } else if egress_blocked {
        (
            ReadinessState::Blocked,
            FeishuChannelReasonCode::DeliveryReady,
            "Feishu outbound text is enabled but network egress is denied",
            Some("Allow Feishu network egress or disable outbound text.".to_owned()),
        )
    } else {
        (
            ReadinessState::Ready,
            FeishuChannelReasonCode::ConfigReady,
            "Feishu production config posture is ready",
            None,
        )
    };

    let snapshot = FeishuProductionConfigSnapshot {
        adapter_id: config.adapter_id.clone(),
        config_present: true,
        event_mode: Some(config.event_mode.as_str().to_owned()),
        enabled_event_types: config.enabled_event_types.clone(),
        allowed_chat_types: config.allowed_chat_types.clone(),
        callback_public_url_summary: Some(sanitized_callback_summary),
        base_url_host_summary: Some(config.base_url_host_summary.clone()),
        credential_refs_present,
        encrypted_callback_enabled: config.encrypted_callback_enabled,
        network_egress_policy_ref: config.network_egress_policy_ref.clone(),
        trust_policy_ref: config.trust_policy_ref.clone(),
        outbound_text_enabled: config.outbound_text_enabled,
        latest_channel_check_reason_code,
        latest_callback_reason_code,
        readiness_state: state.as_str().to_owned(),
        reason_codes: vec![reason_code.as_str().to_owned()],
    };

    feishu_readiness_check(
        state,
        reason_code,
        message,
        snapshot,
        next_action,
        input.trust_policy_state,
        input.network_egress_allowed,
    )
}

fn feishu_readiness_check(
    state: ReadinessState,
    reason_code: FeishuChannelReasonCode,
    message: impl Into<String>,
    snapshot: FeishuProductionConfigSnapshot,
    next_action: Option<String>,
    trust_policy_state: Option<String>,
    network_egress_allowed: bool,
) -> ReadinessCheckSnapshot {
    readiness_check(
        "channel.feishu.production_config",
        ReadinessCheckCategory::Channel,
        state,
        reason_code.as_str(),
        message,
        serde_json::json!({
            "adapter_id": snapshot.adapter_id,
            "config_present": snapshot.config_present,
            "event_mode": snapshot.event_mode,
            "enabled_event_types": snapshot.enabled_event_types,
            "allowed_chat_types": snapshot.allowed_chat_types,
            "callback_public_url_summary": snapshot.callback_public_url_summary,
            "base_url_host_summary": snapshot.base_url_host_summary,
            "credential_refs_present": snapshot.credential_refs_present,
            "encrypted_callback_enabled": snapshot.encrypted_callback_enabled,
            "network_egress_policy_ref": snapshot.network_egress_policy_ref,
            "trust_policy_ref": snapshot.trust_policy_ref,
            "trust_policy_state": trust_policy_state,
            "network_egress_allowed": network_egress_allowed,
            "outbound_text_enabled": snapshot.outbound_text_enabled,
            "latest_channel_check_reason_code": snapshot.latest_channel_check_reason_code,
            "latest_callback_reason_code": snapshot.latest_callback_reason_code,
            "readiness_state": snapshot.readiness_state,
            "reason_codes": snapshot.reason_codes,
            "side_effects": ReadinessSideEffectMode::None.as_str(),
        }),
        next_action,
    )
}

fn callback_summary_has_query_secret(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("?token=")
        || lower.contains("&token=")
        || lower.contains("?secret=")
        || lower.contains("&secret=")
        || lower.contains("?key=")
        || lower.contains("&key=")
}

fn sanitize_callback_summary(value: &str) -> String {
    if callback_summary_has_query_secret(value) {
        value
            .split(['?', '&'])
            .next()
            .unwrap_or_default()
            .to_owned()
    } else {
        value.to_owned()
    }
}

pub fn build_credential_readiness_check(input: CredentialReadinessInput) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = if input.invalid_count > 0 {
        (
            ReadinessState::Blocked,
            "readiness.credential.invalid",
            "credential metadata contains invalid references",
            Some(
                "Fix invalid credential references before running credential-backed sources."
                    .to_owned(),
            ),
        )
    } else if input.missing_count > 0 {
        (
            ReadinessState::Blocked,
            "readiness.credential.missing",
            "one or more credential references are missing",
            Some(
                "Configure the missing credential references or disable the dependent source."
                    .to_owned(),
            ),
        )
    } else if input.disabled_count > 0 || input.setup_needed_count > 0 {
        (
            ReadinessState::Warning,
            "readiness.credential.setup_needed",
            "one or more credential references need operator setup",
            Some("Review disabled or setup-needed credential references.".to_owned()),
        )
    } else if input.total_count == 0 {
        (
            ReadinessState::Ready,
            "readiness.credential.none_configured",
            "no credential references are configured",
            None,
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.credential.ready",
            "credential metadata is readable without exposing secret values",
            None,
        )
    };

    readiness_check(
        "credential.metadata",
        ReadinessCheckCategory::Credential,
        state,
        reason_code,
        message,
        serde_json::json!({
            "total_count": input.total_count,
            "configured_count": input.configured_count,
            "missing_count": input.missing_count,
            "invalid_count": input.invalid_count,
            "disabled_count": input.disabled_count,
            "setup_needed_count": input.setup_needed_count,
            "missing_env_keys": input.missing_env_keys,
            "redaction_markers": input.redaction_markers,
            "reason_codes": input.reason_codes,
            "references": input.references.iter().map(|item| serde_json::json!({
                "credential_ref": item.credential_ref,
                "kind": item.kind,
                "scope": item.scope,
                "source": item.source,
                "state": item.state,
                "missing_env_key": item.missing_env_key,
                "last_checked_at": item.last_checked_at,
                "rotation_hint": item.rotation_hint,
                "redaction_marker": item.redaction_marker,
                "reason_code": item.reason_code,
            })).collect::<Vec<_>>(),
            "side_effects": "none",
        }),
        next_action,
    )
}

pub fn build_hook_lifecycle_readiness_check(input: HookReadinessInput) -> ReadinessCheckSnapshot {
    let supported_lifecycle_events = if input.supported_lifecycle_events.is_empty() {
        vec![
            "user_prompt_submitted".to_owned(),
            "pre_tool_use".to_owned(),
            "post_tool_use".to_owned(),
            "assistant_turn_completed".to_owned(),
            "compaction_checkpoint".to_owned(),
        ]
    } else {
        input.supported_lifecycle_events.clone()
    };

    let (state, reason_code, message, next_action) = if input.external_execution_blocked_count > 0 {
        (
            ReadinessState::Blocked,
            "readiness.hook.external_execution_deferred",
            "one or more hook definitions request execution kinds deferred beyond v0.6.4",
            Some(
                "Keep external hook execution disabled; use audit-only hooks in v0.6.4.".to_owned(),
            ),
        )
    } else if input.blocked_count > 0 || input.trust_blocked_count > 0 {
        (
            ReadinessState::Blocked,
            "readiness.hook.blocked",
            "one or more hook definitions are blocked",
            Some("Inspect blocked hook definitions before relying on lifecycle hooks.".to_owned()),
        )
    } else if input.setup_needed_count > 0
        || input.needs_review_count > 0
        || input.unknown_trust_count > 0
    {
        (
            ReadinessState::Warning,
            "readiness.hook.review_needed",
            "one or more hook definitions need setup or trust review",
            Some("Review hook definitions and trust posture before enabling them.".to_owned()),
        )
    } else if input.total_count == 0 {
        (
            ReadinessState::Ready,
            "readiness.hook.none_configured",
            "no lifecycle hooks are configured",
            None,
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.hook.ready",
            "hook lifecycle readiness evidence is readable",
            None,
        )
    };

    readiness_check(
        "hook.lifecycle",
        ReadinessCheckCategory::Hook,
        state,
        reason_code,
        message,
        serde_json::json!({
            "supported_lifecycle_events": supported_lifecycle_events,
            "total_count": input.total_count,
            "enabled_count": input.enabled_count,
            "disabled_count": input.disabled_count,
            "blocked_count": input.blocked_count,
            "setup_needed_count": input.setup_needed_count,
            "audit_only_count": input.audit_only_count,
            "external_execution_blocked_count": input.external_execution_blocked_count,
            "trusted_count": input.trusted_count,
            "needs_review_count": input.needs_review_count,
            "trust_blocked_count": input.trust_blocked_count,
            "unknown_trust_count": input.unknown_trust_count,
            "blocked_reasons": input.blocked_reasons,
            "reason_codes": input.reason_codes,
            "dry_run_mode": "inspect_only",
            "side_effects": "none",
        }),
        next_action,
    )
}

pub fn build_tool_readiness_check(input: ToolReadinessInput) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = if input.requested_tool_conflicted {
        (
            ReadinessState::Blocked,
            "readiness.tools.requested_tool_conflicted",
            "requested tool is conflicted in the registry",
            Some("Resolve the tool registry conflict or choose a different tool.".to_owned()),
        )
    } else if input.requested_tool_name.is_some() && !input.requested_tool_visible {
        (
            ReadinessState::Blocked,
            "readiness.tools.requested_tool_not_visible",
            "requested tool is not visible to the active model/runtime context",
            Some("Use a visible tool or adjust tool visibility prerequisites.".to_owned()),
        )
    } else if input.conflict_count > 0 {
        (
            ReadinessState::Warning,
            "readiness.tools.conflicts_present",
            "tool registry contains conflicts",
            Some(
                "Inspect tool registry diagnostics before relying on conflicted tools.".to_owned(),
            ),
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.tools.ready",
            "tool registry and visible tool set are readable",
            None,
        )
    };

    readiness_check(
        "tools.visibility",
        ReadinessCheckCategory::Tools,
        state,
        reason_code,
        message,
        serde_json::json!({
            "registered_tool_count": input.registered_tool_count,
            "visible_tool_count": input.visible_tool_count,
            "conflict_count": input.conflict_count,
            "toolsets": input.toolsets,
            "requested_tool_name": input.requested_tool_name,
            "requested_tool_visible": input.requested_tool_visible,
            "requested_tool_conflicted": input.requested_tool_conflicted,
            "hidden_reason_codes": input.hidden_reason_codes,
        }),
        next_action,
    )
}

pub fn build_coder_mutation_tools_readiness_check(
    input: CoderToolReadinessInput,
) -> ReadinessCheckSnapshot {
    let execution_ready =
        input.edit_available && input.patch_available && input.git_readonly_available;

    let (state, reason_code, message, next_action) = if !input.contract_ready {
        (
            ReadinessState::Blocked,
            "coder.fs.preview.failed",
            "coder mutation tool contracts are not ready",
            Some("Complete v0.6.7 M1 coder mutation domain and port contracts.".to_owned()),
        )
    } else if !execution_ready {
        let next_action = if input.edit_available {
            "Implement v0.6.7 M3 patch/git readonly adapters."
        } else {
            "Implement v0.6.7 M2 edit execution and M3 patch/git readonly adapters."
        };
        (
            ReadinessState::Warning,
            "coder.fs.preview.required",
            "coder mutation contracts are registered but execution is deferred",
            Some(next_action.to_owned()),
        )
    } else {
        (
            ReadinessState::Ready,
            "coder.git.readonly",
            "coder mutation and readonly git tools are ready",
            None,
        )
    };

    readiness_check(
        "coder.mutation_tools",
        ReadinessCheckCategory::Tools,
        state,
        reason_code,
        message,
        serde_json::json!({
            "contract_ready": input.contract_ready,
            "registered_placeholder_count": input.registered_placeholder_count,
            "edit_available": input.edit_available,
            "patch_available": input.patch_available,
            "git_readonly_available": input.git_readonly_available,
            "reason_codes": input.reason_codes,
            "tools": input.tools
                .into_iter()
                .map(|tool| serde_json::json!({
                    "tool_name": tool.tool_name,
                    "permission_level": tool.permission_level,
                    "toolset": tool.toolset,
                    "requires_approval": tool.requires_approval,
                    "availability": tool.availability,
                    "side_effects": tool.side_effects,
                }))
                .collect::<Vec<_>>(),
            "coder_mutation_check_side_effects": ReadinessSideEffectMode::None.as_str(),
        }),
        next_action,
    )
}

pub fn build_skill_readiness_check(input: SkillReadinessInput) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = if !input.missing_skill_names.is_empty() {
        (
            ReadinessState::Blocked,
            "readiness.skills.requested_skill_missing",
            "one or more requested skills were not found",
            Some("Install, import, or remove the missing requested skill.".to_owned()),
        )
    } else if !input.skipped.is_empty() && !input.requested_skill_names.is_empty() {
        (
            ReadinessState::Blocked,
            "readiness.skills.requested_skill_not_attachable",
            "one or more requested skills cannot attach",
            Some("Fix skill setup/readiness or remove the requested skill.".to_owned()),
        )
    } else if input.requested_skill_names.is_empty() {
        (
            ReadinessState::Ready,
            "readiness.skills.none_requested",
            "no explicit skills requested",
            None,
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.skills.ready",
            "requested skills are attachable",
            None,
        )
    };

    readiness_check(
        "skills.requested",
        ReadinessCheckCategory::Skills,
        state,
        reason_code,
        message,
        serde_json::json!({
            "requested_skill_count": input.requested_skill_names.len(),
            "requested_skill_names": input.requested_skill_names,
            "attached_count": input.attached_skill_names.len(),
            "attached_skill_names": input.attached_skill_names,
            "skipped": input.skipped.iter().map(|skip| serde_json::json!({
                "skill_name": skip.skill_name,
                "reason_code": skip.reason_code,
                "reason": skip.reason,
            })).collect::<Vec<_>>(),
            "missing_skill_names": input.missing_skill_names,
        }),
        next_action,
    )
}

pub fn build_skill_package_catalog_readiness_check(
    input: SkillPackageReadinessCheckInput,
) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = if input.blocked_count > 0 {
        (
            ReadinessState::Blocked,
            "readiness.skills.package_blocked",
            "one or more skill packages are blocked by scan or attachability evidence",
            Some("Inspect blocked skill packages before requesting them.".to_owned()),
        )
    } else if input.setup_needed_count > 0
        || input.script_warning_count > 0
        || input.disabled_count > 0
    {
        (
            ReadinessState::Warning,
            "readiness.skills.package_review_needed",
            "one or more skill packages need setup or operator review",
            Some("Review skill package setup, disabled state, or script warnings.".to_owned()),
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.skills.packages_ready",
            "skill package catalog readiness evidence is readable",
            None,
        )
    };

    readiness_check(
        "skills.packages",
        ReadinessCheckCategory::Skills,
        state,
        reason_code,
        message,
        serde_json::json!({
            "package_count": input.package_count,
            "disabled_count": input.disabled_count,
            "setup_needed_count": input.setup_needed_count,
            "blocked_count": input.blocked_count,
            "script_warning_count": input.script_warning_count,
            "reason_codes": input.reason_codes,
            "snapshot_evidence_json": input.evidence_json,
            "side_effects": "none",
        }),
        next_action,
    )
}

pub fn build_managed_runtime_readiness_check(
    input: ManagedRuntimeReadinessInput,
) -> ReadinessCheckSnapshot {
    let state = if input.blocked_count > 0 {
        ReadinessState::Blocked
    } else if input.setup_needed_count > 0 {
        ReadinessState::Warning
    } else {
        ReadinessState::Ready
    };

    let reason_code = if input.runtime_count == 0 {
        "readiness.runtime.none_configured"
    } else if input.blocked_count > 0 {
        "readiness.runtime.blocked"
    } else if input.setup_needed_count > 0 {
        "readiness.runtime.setup_needed"
    } else {
        "readiness.runtime.ready"
    };

    readiness_check(
        "runtime.managed",
        ReadinessCheckCategory::Diagnostics,
        state,
        reason_code,
        "managed runtime resolver evidence is readable without side effects",
        serde_json::json!({
            "runtime_count": input.runtime_count,
            "ready_count": input.ready_count,
            "setup_needed_count": input.setup_needed_count,
            "blocked_count": input.blocked_count,
            "reason_codes": input.reason_codes,
            "evidence": serde_json::from_str::<serde_json::Value>(&input.evidence_json)
                .unwrap_or_else(|_| serde_json::json!({"parse_state":"invalid"})),
            "side_effects": ReadinessSideEffectMode::None.as_str(),
        }),
        if input.blocked_count > 0 || input.setup_needed_count > 0 {
            Some(
                "Configure a valid runtime path or run explicit managed runtime bootstrap."
                    .to_owned(),
            )
        } else {
            None
        },
    )
}

pub fn build_skill_lifecycle_readiness_check(
    input: SkillLifecycleReadinessCheckInput,
) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = if input.candidate_needs_review_count > 0
        || input.rollback_capable_entry_count > 0
    {
        (
            ReadinessState::Warning,
            "readiness.skills.lifecycle_review_needed",
            "skill lifecycle registry has review or rollback evidence",
            Some(
                "Review pending candidates or rollback posture before release closure.".to_owned(),
            ),
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.skills.lifecycle_ready",
            "skill lifecycle readiness evidence is readable",
            None,
        )
    };

    readiness_check(
        "skills.lifecycle",
        ReadinessCheckCategory::Skills,
        state,
        reason_code,
        message,
        serde_json::json!({
            "active_version_count": input.active_version_count,
            "rollback_capable_entry_count": input.rollback_capable_entry_count,
            "candidate_needs_review_count": input.candidate_needs_review_count,
            "reason_codes": input.reason_codes,
            "snapshot_evidence_json": input.evidence_json,
            "side_effects": "none",
        }),
        next_action,
    )
}

pub fn build_local_executable_sources_readiness_check(
    input: LocalExecutableSourcesReadinessInput,
) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = if input.invalid_manifest_count > 0 {
        (
            ReadinessState::Blocked,
            "readiness.executable_sources.invalid_manifest",
            "one or more local executable source manifests are invalid",
            Some("Fix invalid local executable source manifests before enabling tools.".to_owned()),
        )
    } else if input.trust_blocked_count > 0 {
        (
            ReadinessState::Blocked,
            "readiness.executable_sources.trust_blocked",
            "one or more local executable sources are blocked by trust policy",
            Some("Review local executable source trust policies.".to_owned()),
        )
    } else if input.sandbox_blocked_count > 0 {
        (
            ReadinessState::Blocked,
            "readiness.executable_sources.sandbox_blocked",
            "one or more local executable sources require missing sandbox capabilities",
            Some("Adjust sandbox capabilities or disable the executable source.".to_owned()),
        )
    } else if input.conflicted_count > 0 {
        (
            ReadinessState::Blocked,
            "readiness.executable_sources.conflicted",
            "one or more local executable tools have catalog conflicts",
            Some("Rename or disable conflicting local executable tools.".to_owned()),
        )
    } else if input.source_count == 0 {
        (
            ReadinessState::Ready,
            "readiness.executable_sources.none_configured",
            "no local executable sources configured",
            None,
        )
    } else if input.approval_required_count > 0 {
        (
            ReadinessState::Warning,
            "readiness.executable_sources.approval_required",
            "one or more local executable tools require approval before execution",
            Some("Prepare to approve executable tool calls before use.".to_owned()),
        )
    } else if input.setup_needed_count > 0 || input.disabled_count > 0 {
        (
            ReadinessState::Warning,
            "readiness.executable_sources.review_needed",
            "one or more local executable sources need setup or are disabled",
            Some("Inspect local executable source setup and enabled state.".to_owned()),
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.executable_sources.ready",
            "local executable source readiness evidence is acceptable",
            None,
        )
    };

    readiness_check(
        "executable_sources.local",
        ReadinessCheckCategory::Tools,
        state,
        reason_code,
        message,
        serde_json::json!({
            "source_count": input.source_count,
            "plugin_source_count": input.plugin_source_count,
            "skill_package_source_count": input.skill_package_source_count,
            "tool_count": input.tool_count,
            "enabled_count": input.enabled_count,
            "disabled_count": input.disabled_count,
            "invalid_manifest_count": input.invalid_manifest_count,
            "trust_blocked_count": input.trust_blocked_count,
            "sandbox_blocked_count": input.sandbox_blocked_count,
            "setup_needed_count": input.setup_needed_count,
            "conflicted_count": input.conflicted_count,
            "approval_required_count": input.approval_required_count,
            "reason_codes": input.reason_codes,
            "sources": input.sources.iter().map(|source| serde_json::json!({
                "source_kind": source.source_kind,
                "source_id": source.source_id,
                "source_version": source.source_version,
                "display_name": source.display_name,
                "enabled": source.enabled,
                "state": source.state,
                "reason_code": source.reason_code,
                "trust_policy_ref": source.trust_policy_ref,
                "required_sandbox_capabilities": source.required_sandbox_capabilities,
                "requires_approval_count": source.requires_approval_count,
                "tool_count": source.tool_count,
                "normalized_tool_names": source.normalized_tool_names,
                "required_env_names": source.required_env_names,
                "required_config_keys": source.required_config_keys,
                "next_action": source.next_action,
            })).collect::<Vec<_>>(),
            "side_effects": ReadinessSideEffectMode::None.as_str(),
        }),
        next_action,
    )
}

pub fn build_local_plugin_executable_readiness_check(
    input: LocalExecutableSourcesReadinessInput,
) -> ReadinessCheckSnapshot {
    let blocked = input.invalid_manifest_count > 0
        || input.trust_blocked_count > 0
        || input.sandbox_blocked_count > 0
        || input.conflicted_count > 0;
    let warning = input.setup_needed_count > 0
        || input.disabled_count > 0
        || input.approval_required_count > 0;
    let state = if blocked {
        ReadinessState::Blocked
    } else if input.plugin_source_count == 0 {
        ReadinessState::Ready
    } else if warning {
        ReadinessState::Warning
    } else {
        ReadinessState::Ready
    };
    let reason_code = if input.plugin_source_count == 0 {
        "readiness.plugins.local_none_configured"
    } else if blocked {
        "readiness.plugins.local_blocked"
    } else if warning {
        "readiness.plugins.local_review_needed"
    } else {
        "readiness.plugins.local_ready"
    };

    readiness_check(
        "plugins.local",
        ReadinessCheckCategory::Tools,
        state,
        reason_code,
        "local plugin executable readiness evidence is readable",
        serde_json::json!({
            "plugin_source_count": input.plugin_source_count,
            "tool_count": input.tool_count,
            "reason_codes": input.reason_codes,
            "side_effects": ReadinessSideEffectMode::None.as_str(),
        }),
        None,
    )
}

pub fn build_skill_executable_readiness_check(
    input: LocalExecutableSourcesReadinessInput,
) -> ReadinessCheckSnapshot {
    let blocked = input.invalid_manifest_count > 0
        || input.trust_blocked_count > 0
        || input.sandbox_blocked_count > 0
        || input.conflicted_count > 0;
    let warning = input.setup_needed_count > 0
        || input.disabled_count > 0
        || input.approval_required_count > 0;
    let state = if blocked {
        ReadinessState::Blocked
    } else if input.skill_package_source_count == 0 {
        ReadinessState::Ready
    } else if warning {
        ReadinessState::Warning
    } else {
        ReadinessState::Ready
    };
    let reason_code = if input.skill_package_source_count == 0 {
        "readiness.skills.executable_none_configured"
    } else if blocked {
        "readiness.skills.executable_blocked"
    } else if warning {
        "readiness.skills.executable_review_needed"
    } else {
        "readiness.skills.executable_ready"
    };

    readiness_check(
        "skills.executable",
        ReadinessCheckCategory::Skills,
        state,
        reason_code,
        "skill package executable readiness evidence is readable",
        serde_json::json!({
            "skill_package_source_count": input.skill_package_source_count,
            "tool_count": input.tool_count,
            "reason_codes": input.reason_codes,
            "script_presence_is_execution_permission": false,
            "side_effects": ReadinessSideEffectMode::None.as_str(),
        }),
        None,
    )
}

pub fn build_ecosystem_readiness_check(input: EcosystemReadinessInput) -> ReadinessCheckSnapshot {
    let snapshot = input.snapshot;
    let blocking_count =
        snapshot.invalid_count + snapshot.trust_blocked_count + snapshot.credential_missing_count;
    let warning_count =
        snapshot.degraded_count + snapshot.conflicted_count + snapshot.hidden_tool_count;

    let (state, reason_code, next_action) = if blocking_count > 0 {
        (
            ReadinessState::Blocked,
            "readiness.ecosystem.local.blocked",
            snapshot.next_actions.first().cloned(),
        )
    } else if !snapshot.ecosystem_ready || warning_count > 0 {
        (
            ReadinessState::Warning,
            "readiness.ecosystem.local.warning",
            snapshot.next_actions.first().cloned(),
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.ecosystem.local.ready",
            None,
        )
    };

    readiness_check(
        "ecosystem.local",
        ReadinessCheckCategory::Diagnostics,
        state,
        reason_code,
        format!(
            "local ecosystem snapshot sources={} visible_tools={} hidden_tools={} side_effects={}",
            snapshot.source_count,
            snapshot.visible_tool_count,
            snapshot.hidden_tool_count,
            snapshot.side_effects
        ),
        serde_json::json!({
            "ecosystem_ready": snapshot.ecosystem_ready,
            "source_count": snapshot.source_count,
            "visible_tool_count": snapshot.visible_tool_count,
            "hidden_tool_count": snapshot.hidden_tool_count,
            "mcp_server_count": snapshot.mcp_server_count,
            "skill_package_count": snapshot.skill_package_count,
            "plugin_source_count": snapshot.plugin_source_count,
            "invalid_count": snapshot.invalid_count,
            "trust_blocked_count": snapshot.trust_blocked_count,
            "credential_missing_count": snapshot.credential_missing_count,
            "degraded_count": snapshot.degraded_count,
            "conflicted_count": snapshot.conflicted_count,
            "side_effects": snapshot.side_effects,
            "next_actions": snapshot.next_actions,
            "sources": snapshot.sources,
            "tools": snapshot.tools,
        }),
        next_action,
    )
}

pub fn build_prompt_context_readiness_check(
    input: PromptContextReadinessInput,
) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = match input.pressure_state.as_str() {
        "CRITICAL" if !input.used_compressed_projection => (
            ReadinessState::Blocked,
            "readiness.prompt_context.pressure_critical",
            "prompt/context pressure is critical and no compressed projection is active",
            Some("Shorten the prompt or start a new session before execution.".to_owned()),
        ),
        "CRITICAL" => (
            ReadinessState::Warning,
            "readiness.prompt_context.pressure_critical_with_projection",
            "prompt/context pressure is critical but a compressed projection is active",
            Some("Inspect context projection quality before execution.".to_owned()),
        ),
        "WARN" => (
            ReadinessState::Warning,
            "readiness.prompt_context.pressure_warn",
            "prompt/context pressure is elevated",
            Some("Consider shortening the prompt or reducing attached context.".to_owned()),
        ),
        _ if input.recovery_note.starts_with("projection=degraded ") => (
            ReadinessState::Warning,
            "readiness.prompt_context.projection_degraded",
            "The context projection could not be used for this estimate.",
            Some("Inspect the session projection before execution.".to_owned()),
        ),
        _ => (
            ReadinessState::Ready,
            "readiness.prompt_context.ok",
            "prompt/context pressure is acceptable",
            None,
        ),
    };

    readiness_check(
        "prompt.context",
        ReadinessCheckCategory::Prompt,
        state,
        reason_code,
        message,
        serde_json::json!({
            "used_context_units": input.used_context_units,
            "max_context_units": input.max_context_units,
            "pressure_state": input.pressure_state,
            "memory_count": input.memory_count,
            "profile_fact_count": input.profile_fact_count,
            "skill_block_count": input.skill_block_count,
            "replay_event_count": input.replay_event_count,
            "used_compressed_projection": input.used_compressed_projection,
            "projection_through_sequence_no": input.projection_through_sequence_no,
            "profile_context_state": input.profile_context_state,
            "recovery_note": input.recovery_note,
            "compression_layer": input.compression_layer,
            "latest_checkpoint_id": input.latest_checkpoint_id,
            "checkpoint_gap": input.checkpoint_gap,
            "microcompact_available": input.microcompact_available,
            "reactive_retry_available": input.reactive_retry_available,
            "latest_retry_state": input.latest_retry_state,
            "input_units": input.input_units,
            "projected_output_units": input.projected_output_units,
        }),
        next_action,
    )
}

pub fn build_llm_compaction_readiness_check(
    input: LlmCompactionReadinessInput,
) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = if !input.policy_enabled
        || input.breaker_state == "operator_disabled"
    {
        (
            ReadinessState::Ready,
            "readiness.llm_compaction.disabled",
            "LLM compaction is disabled; deterministic compaction remains available",
            None,
        )
    } else if !input.provider_capable {
        (
            ReadinessState::Warning,
            "readiness.llm_compaction.provider_capability_missing",
            "LLM compaction is enabled but provider capability metadata is insufficient",
            Some("Use deterministic compaction or configure a capable provider model.".to_owned()),
        )
    } else if matches!(input.breaker_state.as_str(), "open" | "half_open") {
        (
            ReadinessState::Warning,
            "readiness.llm_compaction.fallback_only",
            "LLM compaction breaker requires deterministic fallback",
            Some("Inspect the latest compaction attempt and breaker reason.".to_owned()),
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.llm_compaction.ready",
            "LLM compaction policy and breaker evidence are ready",
            None,
        )
    };

    readiness_check(
        "prompt.llm_compaction",
        ReadinessCheckCategory::Prompt,
        state,
        reason_code,
        message,
        serde_json::json!({
            "policy_enabled": input.policy_enabled,
            "configured_mode": input.configured_mode,
            "provider_capable": input.provider_capable,
            "breaker_state": input.breaker_state,
            "breaker_reason": input.breaker_reason,
            "consecutive_failures": input.consecutive_failures,
            "latest_attempt_state": input.latest_attempt_state,
            "latest_fallback_reason": input.latest_fallback_reason,
            "deterministic_fallback_available": input.deterministic_fallback_available,
            "side_effects": ReadinessSideEffectMode::None.as_str(),
        }),
        next_action,
    )
}

pub fn build_session_skill_readiness_check(
    input: SessionSkillReadinessInput,
) -> ReadinessCheckSnapshot {
    let stores_configured = input.proposal_store_configured
        && input.state_store_configured
        && input.operations_store_configured;
    let counts = input.store_counts.as_ref();
    let cleanup_backlog =
        counts.is_some_and(|counts| counts.pending_count >= 5 || counts.expired_pending_count > 0);
    let (state, reason_code, message, next_action) = if !stores_configured {
        (
            ReadinessState::Blocked,
            "skill.readiness.store_unconfigured",
            "session skill persistence is not fully configured",
            Some("Configure the proposal, state, and operations stores.".to_owned()),
        )
    } else if input.store_error || counts.is_none() {
        (
            ReadinessState::Blocked,
            "skill.readiness.store_unavailable",
            "session skill persistence could not be inspected",
            Some("Check session skill storage health and retry readiness.".to_owned()),
        )
    } else if !input.recommend_tool_registered || !input.preview_tool_registered {
        (
            ReadinessState::Blocked,
            "skill.readiness.discovery_unregistered",
            "one or more session skill discovery tools are not registered",
            Some(
                "Register skill.recommend and skill.preview before enabling discovery.".to_owned(),
            ),
        )
    } else if !input.discovery_tools_enabled
        || !input.recommend_tool_visible
        || !input.preview_tool_visible
    {
        (
            ReadinessState::Warning,
            "skill.readiness.discovery_hidden",
            "session skill discovery tools are hidden from the model",
            Some("Enable governed skill discovery tools when discovery is required.".to_owned()),
        )
    } else if !input.proposal_creation_enabled {
        (
            ReadinessState::Warning,
            "skill.readiness.proposals_disabled",
            "session skill proposal creation is disabled",
            Some("Enable proposal creation to restore recommend-confirm-attach.".to_owned()),
        )
    } else if !input.prompt_inheritance_enabled {
        (
            ReadinessState::Warning,
            "skill.readiness.inheritance_disabled",
            "active session skills are not inherited into prompts",
            Some("Enable prompt inheritance to apply confirmed session skills.".to_owned()),
        )
    } else if cleanup_backlog {
        (
            ReadinessState::Warning,
            "skill.readiness.cleanup_backlog",
            "session skill proposal cleanup has a bounded backlog",
            Some("Inspect the cleanup runner and allow another bounded cleanup tick.".to_owned()),
        )
    } else {
        (
            ReadinessState::Ready,
            "skill.readiness.ready",
            "governed session skill discovery and attachment are ready",
            None,
        )
    };

    readiness_check(
        "session_skills",
        ReadinessCheckCategory::Diagnostics,
        state,
        reason_code,
        message,
        serde_json::json!({
            "stores": {
                "proposal": input.proposal_store_configured,
                "state": input.state_store_configured,
                "operations": input.operations_store_configured,
                "error": input.store_error,
            },
            "flags": {
                "discovery_tools": input.discovery_tools_enabled,
                "proposal_creation": input.proposal_creation_enabled,
                "prompt_inheritance": input.prompt_inheritance_enabled,
                "cleanup": input.cleanup_enabled,
            },
            "tools": {
                "recommend_registered": input.recommend_tool_registered,
                "preview_registered": input.preview_tool_registered,
                "recommend_visible": input.recommend_tool_visible,
                "preview_visible": input.preview_tool_visible,
            },
            "counts": counts.map(|counts| serde_json::json!({
                "proposal_count": counts.proposal_count,
                "pending_count": counts.pending_count,
                "expired_pending_count": counts.expired_pending_count,
                "accepted_count": counts.accepted_count,
                "rejected_count": counts.rejected_count,
                "expired_count": counts.expired_count,
                "stale_count": counts.stale_count,
                "superseded_count": counts.superseded_count,
                "session_state_count": counts.session_state_count,
                "active_attachment_count": counts.active_attachment_count,
            })),
            "metrics_24h": input.metrics.as_ref().map(|metrics| serde_json::json!({
                "recommendation_viewed_count": metrics.recommendation_viewed_count,
                "previewed_count": metrics.previewed_count,
                "proposed_count": metrics.proposed_count,
                "confirmed_count": metrics.confirmed_count,
                "rejected_count": metrics.rejected_count,
                "expired_count": metrics.expired_count,
                "stale_count": metrics.stale_count,
                "direct_attach_count": metrics.direct_attach_count,
                "proposal_attach_count": metrics.proposal_attach_count,
                "detach_count": metrics.detach_count,
                "restored_active_session_count": metrics.restored_active_session_count,
                "legacy_override_count": metrics.legacy_override_count,
                "stale_attachment_skip_count": metrics.stale_attachment_skip_count,
                "preview_output_bytes": metrics.preview_output_bytes,
                "prompt_index_bytes": metrics.prompt_index_bytes,
                "reason_histogram": metrics.reason_histogram.iter().map(|item| serde_json::json!({
                    "reason_code": item.reason_code,
                    "count": item.count,
                })).collect::<Vec<_>>(),
                "inspected_event_count": metrics.inspected_event_count,
                "decode_failure_count": metrics.decode_failure_count,
                "truncated": metrics.truncated,
            })),
            "side_effects": ReadinessSideEffectMode::None.as_str(),
        }),
        next_action,
    )
}

pub fn build_mcp_credential_readiness_check(
    input: CredentialReadinessInput,
) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = if input.invalid_count > 0 {
        (
            ReadinessState::Blocked,
            "mcp.operator.credential.invalid",
            "one or more MCP credential references are invalid",
            Some("Fix invalid MCP credential definitions.".to_owned()),
        )
    } else if input.missing_count > 0 {
        (
            ReadinessState::Blocked,
            "mcp.operator.credential.missing",
            "one or more MCP credential references are missing",
            Some("Set the named MCP credential environment variable.".to_owned()),
        )
    } else if input.disabled_count > 0 || input.setup_needed_count > 0 {
        (
            ReadinessState::Warning,
            "mcp.operator.credential.setup_needed",
            "one or more MCP credential references need setup",
            Some("Review disabled MCP credential definitions.".to_owned()),
        )
    } else {
        (
            ReadinessState::Ready,
            "mcp.operator.credential.ready",
            "MCP credential metadata is readable without exposing secret values",
            None,
        )
    };
    readiness_check(
        "mcp.credential_refs",
        ReadinessCheckCategory::Credential,
        state,
        reason_code,
        message,
        serde_json::json!({
            "total_count": input.total_count,
            "configured_count": input.configured_count,
            "missing_count": input.missing_count,
            "disabled_count": input.disabled_count,
            "references": input.references.into_iter().map(|item| serde_json::json!({
                "credential_ref": item.credential_ref,
                "state": item.state,
                "reason_code": item.reason_code,
                "missing_env_key": item.missing_env_key,
                "redaction_marker": item.redaction_marker,
            })).collect::<Vec<_>>(),
            "side_effects": "none",
        }),
        next_action,
    )
}

pub fn build_memory_deposition_readiness_check(
    input: MemoryDepositionReadinessInput,
) -> ReadinessCheckSnapshot {
    let (state, reason_code, message, next_action) = if !input.policy_enabled {
        (
            ReadinessState::Ready,
            "readiness.memory_deposition.disabled",
            "memory deposition policy is disabled",
            None,
        )
    } else if !input.store_available {
        (
            ReadinessState::Warning,
            "readiness.memory_deposition.store_unavailable",
            "memory deposition policy is enabled but candidate store is unavailable",
            Some("Disable memory deposition or restore the candidate store.".to_owned()),
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.memory_deposition.ready",
            "memory deposition policy and candidate store are ready",
            None,
        )
    };

    readiness_check(
        "memory.deposition",
        ReadinessCheckCategory::Diagnostics,
        state,
        reason_code,
        message,
        serde_json::json!({
            "policy_enabled": input.policy_enabled,
            "archivist_mode": input.archivist_mode,
            "archivist_trigger": input.archivist_trigger,
            "store_available": input.store_available,
            "latest_candidate_count": input.latest_candidate_count,
            "latest_run_count": input.latest_run_count,
            "side_effects": ReadinessSideEffectMode::None.as_str(),
        }),
        next_action,
    )
}

pub fn build_policy_sandbox_budget_readiness_check(
    input: PolicySandboxBudgetReadinessInput,
) -> ReadinessCheckSnapshot {
    let budget_exhausted = input
        .consumed_tool_units
        .zip(input.max_tool_units)
        .is_some_and(|(consumed, max)| consumed.saturating_add(input.estimated_tool_units) > max);

    let (state, reason_code, message, next_action) = if !input
        .requested_tool_missing_sandbox_capabilities
        .is_empty()
    {
        (
            ReadinessState::Blocked,
            "readiness.sandbox.missing_capability",
            "requested tool requires sandbox capabilities that are not available",
            Some("Adjust sandbox profile/capabilities or choose a different tool.".to_owned()),
        )
    } else if budget_exhausted {
        (
            ReadinessState::Blocked,
            "readiness.budget.exhausted",
            "session tool budget is exhausted for the requested tool",
            Some("Start a new session or increase the session tool budget.".to_owned()),
        )
    } else if input.requested_tool_requires_approval {
        (
            ReadinessState::Warning,
            "readiness.policy.approval_required",
            "requested tool will require operator approval before execution",
            Some(
                "Prepare to approve the requested tool or choose a read-only alternative."
                    .to_owned(),
            ),
        )
    } else if !input.approval_required_tool_names.is_empty() {
        (
            ReadinessState::Warning,
            "readiness.policy.approval_tools_visible",
            "some visible tools require approval if selected later",
            Some("Review approval requirements before executing write or shell tools.".to_owned()),
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.policy_sandbox_budget.ready",
            "policy, sandbox, and budget readiness evidence is acceptable",
            None,
        )
    };

    readiness_check(
        "policy.sandbox_budget",
        ReadinessCheckCategory::Policy,
        state,
        reason_code,
        message,
        serde_json::json!({
            "session_id": input.session_id,
            "requested_tool_name": input.requested_tool_name,
            "requested_tool_requires_approval": input.requested_tool_requires_approval,
            "requested_tool_missing_sandbox_capabilities": input.requested_tool_missing_sandbox_capabilities,
            "approval_required_tool_names": input.approval_required_tool_names,
            "consumed_tool_units": input.consumed_tool_units,
            "max_tool_units": input.max_tool_units,
            "estimated_tool_units": input.estimated_tool_units,
        }),
        next_action,
    )
}

pub fn build_shell_readiness_check(input: ShellReadinessInput) -> ReadinessCheckSnapshot {
    let classification = input
        .classification
        .unwrap_or_else(|| "not_requested".to_owned());
    let reason_code = input
        .reason_code
        .unwrap_or_else(|| "readiness.shell.no_preview".to_owned());
    let hint = input.hint.unwrap_or_default();
    let (state, message, next_action) = match classification.as_str() {
        "safe_non_interactive" | "not_requested" => (
            ReadinessState::Ready,
            "shell readiness preview is acceptable",
            None,
        ),
        _ => (
            ReadinessState::Warning,
            "shell command preview requires operator attention",
            Some(hint.clone()),
        ),
    };

    readiness_check(
        "shell.path_hardening",
        ReadinessCheckCategory::Shell,
        state,
        reason_code,
        message,
        serde_json::json!({
            "command_preview_present": input.command_preview_present,
            "classification": classification,
            "hint": hint,
        }),
        next_action.filter(|action| !action.is_empty()),
    )
}

pub fn build_path_readiness_check(input: PathReadinessInput) -> ReadinessCheckSnapshot {
    let path_state = input.state.unwrap_or_else(|| "ready".to_owned());
    let reason_code = input
        .reason_code
        .unwrap_or_else(|| "readiness.path.no_preview".to_owned());
    let normalized_path_hint = input.normalized_path_hint.unwrap_or_default();
    let (state, message, next_action) = match reason_code.as_str() {
        "readiness.path.sensitive_path" => (
            ReadinessState::Blocked,
            "path preview targets a sensitive path",
            Some("Choose a non-sensitive workspace path before execution.".to_owned()),
        ),
        "readiness.path.workspace_boundary" | "readiness.path.invalid_glob" => (
            ReadinessState::Blocked,
            "path preview violates workspace/path policy",
            Some("Use a workspace-relative path that stays inside the workspace.".to_owned()),
        ),
        _ if path_state == "blocked" => (
            ReadinessState::Blocked,
            "path preview is blocked",
            Some("Use a valid workspace-relative path before execution.".to_owned()),
        ),
        _ => (
            ReadinessState::Ready,
            "path readiness preview is acceptable",
            None,
        ),
    };

    readiness_check(
        "path.safety",
        ReadinessCheckCategory::Path,
        state,
        reason_code,
        message,
        serde_json::json!({
            "path_preview_present": input.path_preview_present,
            "path_state": path_state,
            "normalized_path_hint": normalized_path_hint,
        }),
        next_action,
    )
}

pub fn build_mcp_static_readiness_check(input: McpStaticReadinessInput) -> ReadinessCheckSnapshot {
    let has_trust_blocked = input
        .servers
        .iter()
        .any(|server| server.state == "trust_blocked" || server.reason_code == "mcp.trust.blocked");
    let has_review_needed = input
        .servers
        .iter()
        .any(|server| server.trust_state == "needs_review" || server.trust_state == "unknown");
    let (state, reason_code, message, next_action) = if input.invalid_count > 0 {
        (
            ReadinessState::Blocked,
            "readiness.mcp.invalid_config",
            "one or more MCP configs are invalid",
            input.next_actions.first().cloned(),
        )
    } else if has_trust_blocked {
        (
            ReadinessState::Blocked,
            "readiness.mcp.trust_blocked",
            "one or more MCP stdio servers are blocked by trust policy",
            input.next_actions.first().cloned(),
        )
    } else if input.enabled_count == 0 {
        (
            ReadinessState::Ready,
            "readiness.mcp.none_enabled",
            "no enabled MCP stdio servers configured",
            None,
        )
    } else if input.conflict_count > 0 {
        (
            ReadinessState::Warning,
            "readiness.mcp.conflicts_present",
            "MCP config has static conflicts that must be resolved before visibility",
            input.next_actions.first().cloned(),
        )
    } else if has_review_needed {
        (
            ReadinessState::Warning,
            "readiness.mcp.trust_review_needed",
            "one or more MCP stdio servers need trust policy review",
            input.next_actions.first().cloned(),
        )
    } else {
        (
            ReadinessState::Ready,
            "readiness.mcp.static_ready",
            "MCP stdio read-only configs are statically valid",
            None,
        )
    };

    readiness_check(
        "mcp.static_config",
        ReadinessCheckCategory::Tools,
        state,
        reason_code,
        message,
        serde_json::json!({
            "mcp_config_count": input.config_count,
            "mcp_enabled_count": input.enabled_count,
            "mcp_invalid_count": input.invalid_count,
            "mcp_conflict_count": input.conflict_count,
            "mcp_server_states": input.server_states,
            "mcp_static_check_side_effects": ReadinessSideEffectMode::None.as_str(),
            "mcp_next_actions": input.next_actions,
            "mcp_servers": input.servers.iter().map(|server| serde_json::json!({
                "server_id": server.server_id,
                "display_name": server.display_name,
                "state": server.state,
                "reason_code": server.reason_code,
                "enabled": server.enabled,
                "transport": server.transport,
                "read_only": server.read_only,
                "startup_policy": server.startup_policy,
                "credential_refs": server.credential_refs,
                "allowed_tool_name_prefixes": server.allowed_tool_name_prefixes,
                "allowed_resource_uri_prefixes": server.allowed_resource_uri_prefixes,
                "trust_policy_ref": server.trust_policy_ref,
                "trust_state": server.trust_state,
                "allow_local_process": server.allow_local_process,
                "allow_network_egress": server.allow_network_egress,
                "next_action": server.next_action,
                "authorization_state": server.authorization_state,
                "authorization_reason_code": server.authorization_reason_code,
                "authorization_expiry": server.authorization_expiry,
                "authorization_redaction_marker": server.authorization_redaction_marker,
            })).collect::<Vec<_>>(),
            "mcp_conflict_owners": input.conflict_owners,
            "mcp_trust_sources": input.trust_sources.iter().map(|source| serde_json::json!({
                "source_kind": source.source_kind,
                "source_id": source.source_id,
                "readiness_state": source.readiness_state,
                "reason_code": source.reason_code,
            })).collect::<Vec<_>>(),
        }),
        next_action,
    )
}

fn foundation_check(input: &BasicReadinessInput) -> Result<ReadinessCheckSnapshot> {
    let (state, reason_code, message, next_action) = match input.session_found {
        Some(false) => (
            ReadinessState::Blocked,
            "readiness.foundation.session_not_found",
            "requested session was not found",
            Some("Start a session or pass an existing session_id.".to_owned()),
        ),
        Some(true) => (
            ReadinessState::Ready,
            "readiness.foundation.session_loaded",
            "requested session was loaded without runtime side effects",
            None,
        ),
        None => (
            ReadinessState::Ready,
            "readiness.foundation.ready",
            "readiness snapshot foundation is available",
            None,
        ),
    };

    Ok(readiness_check(
        "foundation.snapshot",
        ReadinessCheckCategory::Diagnostics,
        state,
        reason_code,
        message,
        serde_json::json!({
            "session_requested": input.session_id.is_some(),
            "session_found": input.session_found,
            "side_effects": ReadinessSideEffectMode::None.as_str(),
        }),
        next_action,
    ))
}

fn summarize_checks(checks: &[ReadinessCheckSnapshot]) -> ReadinessSummarySnapshot {
    let mut summary = ReadinessSummarySnapshot::default();
    for check in checks {
        match check.state.as_str() {
            "ready" => summary.ready_count += 1,
            "warning" => summary.warning_count += 1,
            "blocked" => summary.blocked_count += 1,
            _ => {}
        }
    }
    summary
}

fn overall_state(summary: &ReadinessSummarySnapshot) -> ReadinessState {
    if summary.blocked_count > 0 {
        ReadinessState::Blocked
    } else if summary.warning_count > 0 {
        ReadinessState::Warning
    } else {
        ReadinessState::Ready
    }
}
