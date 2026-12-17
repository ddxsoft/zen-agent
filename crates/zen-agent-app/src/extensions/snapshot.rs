#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewaySnapshot {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSnapshot {
    pub name: String,
    pub description: String,
    pub allowed_rpcs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillSnapshot {
    pub name: String,
    pub description: String,
    pub context_titles: Vec<String>,
    pub source: String,
    pub format: String,
    pub scan_verdict: String,
    pub is_attachable: bool,
    pub linked_file_count: u32,
    pub required_environment_variables: Vec<String>,
    pub required_config_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionsCatalogSnapshot {
    pub gateways: Vec<GatewaySnapshot>,
    pub plugins: Vec<PluginSnapshot>,
    pub skills: Vec<SkillSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRegistryDiscoverRequest {
    pub allowlist: zen_agent_adapters::McpRegistryIndexAllowlist,
    pub index_url: String,
    pub index_bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct McpRegistryCandidateSnapshot {
    pub candidate_id: String,
    pub registry_id: String,
    pub server_package_id: String,
    pub version: String,
    pub state: String,
    pub manifest_digest: String,
    pub artifact_digest: Option<String>,
    pub publisher_key_id: String,
    pub registry_key_id: String,
    pub reason_code: String,
    pub next_action: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct McpRegistryDiscoverSnapshot {
    pub candidates: Vec<McpRegistryCandidateSnapshot>,
    pub reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRegistryApproveRequest {
    pub candidate_id: String,
    pub transport: zen_agent_domain::McpTransport,
    pub endpoint_or_command: String,
    pub args: Vec<String>,
    pub allowed_tool_names: Vec<String>,
    pub trust_policy_digest: String,
    pub artifact_reference: String,
    pub oauth_registration_id: Option<String>,
    pub expires_at: Option<time::OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct McpRegistryDraftSnapshot {
    pub candidate_id: String,
    pub draft_digest: String,
    pub state: String,
    pub reason_code: String,
    pub next_action: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRegistryApplyRequest {
    pub workspace_id: String,
    pub candidate_id: String,
    pub draft_digest: String,
    pub expected_config_revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct McpRegistryApplySnapshot {
    pub state: String,
    pub reason_code: String,
    pub config_revision: Option<String>,
    pub next_action: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RemoteRegistryRefreshSnapshot {
    pub evidence_id: String,
    pub registry_id: String,
    pub transport: String,
    pub reason_code: String,
    pub index_url_summary: String,
    pub entry_count: usize,
    pub blocked_entry_count: usize,
    pub degraded_entry_count: usize,
    pub redaction_marker: String,
    pub refreshed_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RemoteRegistrySourceOperatorSnapshot {
    pub registry_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: String,
    pub index_url_summary: String,
    pub trust_policy_ref: Option<String>,
    pub credential_ref: Option<String>,
    pub latest_refresh_reason_code: Option<String>,
    pub latest_refresh_entry_count: usize,
    pub latest_refresh_blocked_entry_count: usize,
    pub redaction_marker: String,
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RemoteCatalogEntryOperatorSnapshot {
    pub registry_id: String,
    pub entry_id: String,
    pub kind: String,
    pub state: String,
    pub name: String,
    pub summary: String,
    pub publisher: String,
    pub version: String,
    pub digest_algorithm: String,
    pub digest: String,
    pub license: String,
    pub capability_declarations: Vec<String>,
    pub required_credentials: Vec<String>,
    pub required_transports: Vec<String>,
    pub declared_tools: Vec<String>,
    pub declared_resources: Vec<String>,
    pub sandbox_projection: String,
    pub approval_projection: String,
    pub budget_projection: String,
    pub compatibility_warnings: Vec<String>,
    pub reason_code: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RemoteRegistryInstallReviewSnapshot {
    pub review_id: String,
    pub registry_id: String,
    pub entry_id: String,
    pub entry_kind: String,
    pub entry_name: String,
    pub entry_version: String,
    pub publisher: String,
    pub digest_algorithm: String,
    pub digest: String,
    pub license: String,
    pub capability_declarations: Vec<String>,
    pub required_credentials: Vec<String>,
    pub required_transports: Vec<String>,
    pub sandbox_projection: String,
    pub approval_projection: String,
    pub budget_projection: String,
    pub compatibility_warnings: Vec<String>,
    pub target_kind: String,
    pub target_summary: String,
    pub stageable: bool,
    pub decision: String,
    pub reason_code: String,
    pub reviewed_by: Option<String>,
    pub review_note: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RemoteRegistryStagedProposalSnapshot {
    pub proposal_id: String,
    pub review_id: String,
    pub registry_id: String,
    pub entry_id: String,
    pub source_digest_algorithm: String,
    pub source_digest: String,
    pub target_kind: String,
    pub target_summary: String,
    pub state: String,
    pub next_action: String,
    pub created_at: String,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageStateSnapshot {
    pub skill_name: String,
    pub runtime_state: String,
    pub disabled_reason: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageLinkedFileSnapshot {
    pub relative_path: String,
    pub kind: String,
    pub size_bytes: u64,
    pub scan_state: String,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringDiagnosticIssueSnapshot {
    pub severity: String,
    pub reason_code: String,
    pub source: Option<String>,
    pub message: String,
    pub next_action: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringDiagnosticsSnapshot {
    pub skill_name: String,
    pub package_path: String,
    pub status: String,
    pub issue_count: usize,
    pub issues: Vec<SkillAuthoringDiagnosticIssueSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageSummarySnapshot {
    pub manifest_sha256: Option<String>,
    pub name: String,
    pub description: String,
    pub version: String,
    pub category: String,
    pub tags: Vec<String>,
    pub source: String,
    pub format: String,
    pub runtime_state: String,
    pub disabled_reason: Option<String>,
    pub scan_verdict: String,
    pub is_attachable: bool,
    pub readiness_state: String,
    pub linked_file_count: u32,
    pub latest_evidence_kind: Option<String>,
    pub latest_evidence_reason_code: Option<String>,
    pub latest_evidence_reason: Option<String>,
    pub reason_code: String,
    pub attach_decision: String,
    pub script_warning_count: u32,
    pub unsafe_linked_file_count: u32,
    pub oversized_linked_file_count: u32,
    pub redaction_marker: String,
    pub authoring_status: String,
    pub authoring_issue_count: usize,
    pub authoring_error_count: usize,
    pub authoring_warning_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageInspectSnapshot {
    pub name: String,
    pub description: String,
    pub version: String,
    pub category: String,
    pub tags: Vec<String>,
    pub source: String,
    pub format: String,
    pub runtime_state: String,
    pub disabled_reason: Option<String>,
    pub platforms: Vec<String>,
    pub requires_toolsets: Vec<String>,
    pub fallback_for_toolsets: Vec<String>,
    pub requires_tools: Vec<String>,
    pub fallback_for_tools: Vec<String>,
    pub required_environment_variables: Vec<String>,
    pub required_config_keys: Vec<String>,
    pub scan_verdict: String,
    pub scan_reasons: Vec<String>,
    pub is_attachable: bool,
    pub linked_files: Vec<SkillPackageLinkedFileSnapshot>,
    pub latest_evidence_kind: Option<String>,
    pub latest_evidence_reason_code: Option<String>,
    pub latest_evidence_reason: Option<String>,
    pub reason_code: String,
    pub attach_decision: String,
    pub script_warning_count: u32,
    pub unsafe_linked_file_count: u32,
    pub oversized_linked_file_count: u32,
    pub redaction_marker: String,
    pub authoring_diagnostics: Option<SkillAuthoringDiagnosticsSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageFileViewSnapshot {
    pub skill_name: String,
    pub relative_path: String,
    pub content: String,
    pub size_bytes: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageExplanationSnapshot {
    pub skill_name: String,
    pub runtime_state: String,
    pub attach_decision: String,
    pub reason_code: String,
    pub reason: String,
    pub scan_verdict: String,
    pub disabled_reason: Option<String>,
    pub latest_evidence_kind: Option<String>,
    pub latest_evidence_reason_code: Option<String>,
    pub latest_evidence_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillPackageReadinessPackageSnapshot {
    pub name: String,
    pub version: String,
    pub category: String,
    pub source: String,
    pub format: String,
    pub runtime_state: String,
    pub scan_verdict: String,
    pub readiness_state: String,
    pub attach_decision: String,
    pub reason_code: String,
    pub reason: String,
    pub next_action: Option<String>,
    pub linked_file_count: u32,
    pub unsafe_linked_file_count: u32,
    pub script_warning_count: u32,
    pub oversized_linked_file_count: u32,
    pub required_environment_variables: Vec<String>,
    pub required_config_keys: Vec<String>,
    pub may_be_runtime_owner: bool,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillPackageReadinessSnapshot {
    pub total_count: u32,
    pub workspace_source_count: u32,
    pub profile_source_count: u32,
    pub static_source_count: u32,
    pub directory_format_count: u32,
    pub legacy_format_count: u32,
    pub static_format_count: u32,
    pub allow_scan_count: u32,
    pub warn_scan_count: u32,
    pub block_scan_count: u32,
    pub enabled_count: u32,
    pub disabled_count: u32,
    pub setup_needed_count: u32,
    pub attachable_count: u32,
    pub blocked_count: u32,
    pub unsafe_linked_file_count: u32,
    pub script_warning_count: u32,
    pub oversized_linked_file_count: u32,
    pub reason_codes: Vec<String>,
    pub packages: Vec<SkillPackageReadinessPackageSnapshot>,
    pub evidence_json: String,
}
