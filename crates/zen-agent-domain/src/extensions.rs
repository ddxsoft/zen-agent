use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{
    ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState, ToolPermissionLevel,
    ToolSource, WorkspaceId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoteRegistryTransport {
    Http,
    File,
}

impl RemoteRegistryTransport {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::File => "file",
        }
    }

    pub fn parse(value: &str) -> anyhow::Result<Self> {
        match value {
            "http" => Ok(Self::Http),
            "file" => Ok(Self::File),
            _ => Err(anyhow::anyhow!(
                "unsupported remote registry transport: {value}"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoteCatalogEntryKind {
    SkillPackage,
    McpServer,
    PluginExecutable,
    DocumentationOnly,
}

impl RemoteCatalogEntryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SkillPackage => "skill_package",
            Self::McpServer => "mcp_server",
            Self::PluginExecutable => "plugin_executable",
            Self::DocumentationOnly => "documentation_only",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoteCatalogEntryState {
    Listed,
    Blocked,
    ReviewRequired,
    ProposalStaged,
    ImportedLocally,
    Superseded,
    Degraded,
}

impl RemoteCatalogEntryState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Listed => "listed",
            Self::Blocked => "blocked",
            Self::ReviewRequired => "review_required",
            Self::ProposalStaged => "proposal_staged",
            Self::ImportedLocally => "imported_locally",
            Self::Superseded => "superseded",
            Self::Degraded => "degraded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallReviewDecision {
    Pending,
    ApprovedForStaging,
    Rejected,
    Expired,
}

impl InstallReviewDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::ApprovedForStaging => "approved_for_staging",
            Self::Rejected => "rejected",
            Self::Expired => "expired",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoteRegistryReasonCode {
    ConfigInvalid,
    TrustBlocked,
    CredentialMissing,
    NetworkEgressDenied,
    TlsRequired,
    EntryKindUnsupported,
    EntryLicenseBlocked,
    EntryPublisherBlocked,
}

impl RemoteRegistryReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConfigInvalid => "remote_registry.config.invalid",
            Self::TrustBlocked => "remote_registry.trust.blocked",
            Self::CredentialMissing => "remote_registry.credential.missing",
            Self::NetworkEgressDenied => "remote_registry.network_egress.denied",
            Self::TlsRequired => "remote_registry.tls.required",
            Self::EntryKindUnsupported => "remote_registry.entry.kind.unsupported",
            Self::EntryLicenseBlocked => "remote_registry.entry.license.blocked",
            Self::EntryPublisherBlocked => "remote_registry.entry.publisher.blocked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExtensionAccessMode {
    GatewayIngress,
    ControlPlaneGrpc,
    PromptContext,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayDescriptor {
    pub name: String,
    pub description: String,
    pub access_mode: ExtensionAccessMode,
    pub may_be_runtime_owner: bool,
}

impl GatewayDescriptor {
    pub fn session_prompt_ingress(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            access_mode: ExtensionAccessMode::GatewayIngress,
            may_be_runtime_owner: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub name: String,
    pub description: String,
    pub access_mode: ExtensionAccessMode,
    pub allowed_rpcs: Vec<String>,
    pub may_be_runtime_owner: bool,
}

impl PluginDescriptor {
    pub fn control_plane_consumer(name: impl Into<String>, allowed_rpcs: Vec<String>) -> Self {
        Self {
            name: name.into(),
            description: "Plugin consumes zen-agent through public control-plane RPCs.".to_owned(),
            access_mode: ExtensionAccessMode::ControlPlaneGrpc,
            allowed_rpcs,
            may_be_runtime_owner: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalExecutableEntrypointRef {
    pub command: String,
    pub args: Vec<String>,
    pub working_dir_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalExecutableToolManifestSnapshot {
    pub source_kind: ExecutableSourceKind,
    pub source_id: String,
    pub source_version: String,
    pub tool_stable_id: String,
    pub display_name: String,
    pub normalized_tool_name: String,
    pub source: ToolSource,
    pub entrypoint: LocalExecutableEntrypointRef,
    pub input_schema_version: String,
    pub output_contract_version: String,
    pub permission_level: ToolPermissionLevel,
    pub toolset: String,
    pub required_sandbox_capabilities: Vec<String>,
    pub requires_approval_hint: bool,
    pub max_result_bytes: Option<usize>,
    pub timeout_ms: u64,
    pub default_compaction_rule: String,
    pub concurrency_safe: bool,
    pub required_env_names: Vec<String>,
    pub required_config_keys: Vec<String>,
    pub trust_policy_ref: Option<String>,
    pub state: ExecutableSourceState,
    pub reason_code: ExecutableSourceReasonCode,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalExecutableSourceSnapshot {
    pub source_kind: ExecutableSourceKind,
    pub source_id: String,
    pub source_version: String,
    pub display_name: String,
    pub enabled: bool,
    pub state: ExecutableSourceState,
    pub reason_code: ExecutableSourceReasonCode,
    pub trust_policy_ref: Option<String>,
    pub required_sandbox_capabilities: Vec<String>,
    pub requires_approval_count: usize,
    pub tool_count: usize,
    pub tools: Vec<LocalExecutableToolManifestSnapshot>,
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecutableSourceLifecycleAction {
    Enable,
    Disable,
    Degrade,
    Recover,
    RecordRollback,
}

impl ExecutableSourceLifecycleAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Enable => "enable",
            Self::Disable => "disable",
            Self::Degrade => "degrade",
            Self::Recover => "recover",
            Self::RecordRollback => "record_rollback",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecutableSourceLifecycleReasonCode {
    OperatorEnabled,
    OperatorDisabled,
    RuntimeDegraded,
    RuntimeRecovered,
    RollbackEvidenceRecorded,
    RollbackBlocked,
    ManifestDigestChanged,
}

impl ExecutableSourceLifecycleReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OperatorEnabled => "executable_source.lifecycle.operator_enabled",
            Self::OperatorDisabled => "executable_source.lifecycle.operator_disabled",
            Self::RuntimeDegraded => "executable_source.lifecycle.runtime_degraded",
            Self::RuntimeRecovered => "executable_source.lifecycle.runtime_recovered",
            Self::RollbackEvidenceRecorded => {
                "executable_source.lifecycle.rollback_evidence_recorded"
            }
            Self::RollbackBlocked => "executable_source.lifecycle.rollback_blocked",
            Self::ManifestDigestChanged => "executable_source.lifecycle.manifest_digest_changed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutableSourceLifecycleEvidence {
    pub evidence_id: String,
    pub workspace_id: String,
    pub source_kind: String,
    pub source_id: String,
    pub tool_names: Vec<String>,
    pub action: String,
    pub previous_state: String,
    pub next_state: String,
    pub reason_code: String,
    pub reason: String,
    pub operator_intent_id: Option<String>,
    pub trust_state: Option<String>,
    pub credential_refs: Vec<String>,
    pub manifest_digest: String,
    pub tool_metadata_digest: String,
    pub rollback_posture: String,
    pub next_action: Option<String>,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutableSourceLifecycleSnapshot {
    pub source_kind: String,
    pub source_id: String,
    pub state: String,
    pub recoverable: bool,
    pub rollback_posture: String,
    pub latest_transition: Option<ExecutableSourceLifecycleEvidence>,
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillContextBlock {
    pub title: String,
    pub content: String,
}

impl SkillContextBlock {
    pub fn new(title: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            content: content.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillDescriptor {
    pub name: String,
    pub description: String,
    pub access_mode: ExtensionAccessMode,
    pub context_blocks: Vec<SkillContextBlock>,
    pub may_be_runtime_owner: bool,
}

impl SkillDescriptor {
    pub fn static_context(
        name: impl Into<String>,
        description: impl Into<String>,
        context_blocks: Vec<SkillContextBlock>,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            access_mode: ExtensionAccessMode::PromptContext,
            context_blocks,
            may_be_runtime_owner: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillPackageSourceKind {
    Workspace,
    Profile,
    Static,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillPackageFormat {
    DirectorySkillPackage,
    LegacyJsonDescriptor,
    StaticCompatibility,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillPackageScanVerdict {
    Allow,
    Warn,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillLinkedFileKind {
    Reference,
    Template,
    Script,
    Asset,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillLinkedFileScanState {
    Allow,
    Warn,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPackageSource {
    pub kind: SkillPackageSourceKind,
    pub root_label: String,
    pub relative_package_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPackageMetadata {
    pub name: String,
    pub description: String,
    pub version: String,
    pub category: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPackageConditionSummary {
    pub platforms: Vec<String>,
    pub requires_toolsets: Vec<String>,
    pub fallback_for_toolsets: Vec<String>,
    pub requires_tools: Vec<String>,
    pub fallback_for_tools: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPackageReadiness {
    pub required_environment_variables: Vec<String>,
    pub required_config_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillLinkedFileDescriptor {
    pub relative_path: String,
    pub kind: SkillLinkedFileKind,
    pub size_bytes: u64,
    pub scan_state: SkillLinkedFileScanState,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPackageScanReport {
    pub verdict: SkillPackageScanVerdict,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillPackageRuntimeState {
    Enabled,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillPackageReadinessReasonCode {
    Ready,
    SetupNeeded,
    Disabled,
    BlockedScan,
    WarnScan,
    NotAttachable,
    ScriptWarning,
    UnsafeLinkedFile,
    OversizedLinkedFile,
    MissingRequiredTool,
    MissingRequiredToolset,
    PlatformMismatch,
    PromptContextSourceOnly,
}

impl SkillPackageReadinessReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "skill.package.ready",
            Self::SetupNeeded => "skill.package.setup_needed",
            Self::Disabled => "skill.package.disabled",
            Self::BlockedScan => "skill.package.blocked_scan",
            Self::WarnScan => "skill.package.warn_scan",
            Self::NotAttachable => "skill.package.not_attachable",
            Self::ScriptWarning => "skill.package.script_warning",
            Self::UnsafeLinkedFile => "skill.package.unsafe_linked_file",
            Self::OversizedLinkedFile => "skill.package.oversized_linked_file",
            Self::MissingRequiredTool => "skill.package.missing_required_tool",
            Self::MissingRequiredToolset => "skill.package.missing_required_toolset",
            Self::PlatformMismatch => "skill.package.platform_mismatch",
            Self::PromptContextSourceOnly => "skill.package.prompt_context_source_only",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillAuthoringDiagnosticSeverity {
    Info,
    Warning,
    Error,
}

impl SkillAuthoringDiagnosticSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillAuthoringDiagnosticStatus {
    Clean,
    Warnings,
    Blocked,
}

impl SkillAuthoringDiagnosticStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Warnings => "warnings",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillAuthoringDiagnosticReasonCode {
    SkillMdMissing,
    SkillMdFrontmatterInvalid,
    SkillMetadataMissing,
    SkillStableNameInvalid,
    SkillDescriptionMissing,
    SkillLifecycleStateInvalid,
    SkillAttachabilityUnclear,
    LinkedFileUnsafe,
    LinkedFileOversized,
    ScriptFilePresent,
    ExecutableManifestInvalid,
    ExecutableManifestMissingToolMetadata,
    ExecutableEntrypointInvalid,
    ExecutableEnvValuePresent,
    ExecutableSecretValuePresent,
    ExecutableSandboxMissing,
    ExecutableApprovalHintMissing,
    ExecutableMaxResultBytesMissing,
    ExecutableCompactionRuleMissing,
    ExecutableTrustPolicyMissing,
}

impl SkillAuthoringDiagnosticReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SkillMdMissing => "skill.authoring.skill_md.missing",
            Self::SkillMdFrontmatterInvalid => "skill.authoring.skill_md.frontmatter_invalid",
            Self::SkillMetadataMissing => "skill.authoring.metadata.missing",
            Self::SkillStableNameInvalid => "skill.authoring.metadata.stable_name_invalid",
            Self::SkillDescriptionMissing => "skill.authoring.metadata.description_missing",
            Self::SkillLifecycleStateInvalid => "skill.authoring.lifecycle.invalid",
            Self::SkillAttachabilityUnclear => "skill.authoring.attachability.unclear",
            Self::LinkedFileUnsafe => "skill.authoring.linked_file.unsafe",
            Self::LinkedFileOversized => "skill.authoring.linked_file.oversized",
            Self::ScriptFilePresent => "skill.authoring.linked_file.script_present",
            Self::ExecutableManifestInvalid => "skill.authoring.executable.manifest_invalid",
            Self::ExecutableManifestMissingToolMetadata => {
                "skill.authoring.executable.manifest_missing_tool_metadata"
            }
            Self::ExecutableEntrypointInvalid => "skill.authoring.executable.entrypoint_invalid",
            Self::ExecutableEnvValuePresent => "skill.authoring.executable.env_value_present",
            Self::ExecutableSecretValuePresent => "skill.authoring.executable.secret_value_present",
            Self::ExecutableSandboxMissing => "skill.authoring.executable.sandbox_missing",
            Self::ExecutableApprovalHintMissing => {
                "skill.authoring.executable.approval_hint_missing"
            }
            Self::ExecutableMaxResultBytesMissing => {
                "skill.authoring.executable.max_result_bytes_missing"
            }
            Self::ExecutableCompactionRuleMissing => {
                "skill.authoring.executable.compaction_rule_missing"
            }
            Self::ExecutableTrustPolicyMissing => "skill.authoring.executable.trust_policy_missing",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillAuthoringDiagnosticIssue {
    pub severity: SkillAuthoringDiagnosticSeverity,
    pub reason_code: SkillAuthoringDiagnosticReasonCode,
    pub source: Option<String>,
    pub message: String,
    pub next_action: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillAuthoringDiagnostics {
    pub skill_name: String,
    pub package_path: String,
    pub status: SkillAuthoringDiagnosticStatus,
    pub issues: Vec<SkillAuthoringDiagnosticIssue>,
}

impl SkillAuthoringDiagnostics {
    pub fn status_for_issues(
        issues: &[SkillAuthoringDiagnosticIssue],
    ) -> SkillAuthoringDiagnosticStatus {
        if issues
            .iter()
            .any(|issue| issue.severity == SkillAuthoringDiagnosticSeverity::Error)
        {
            SkillAuthoringDiagnosticStatus::Blocked
        } else if issues
            .iter()
            .any(|issue| issue.severity == SkillAuthoringDiagnosticSeverity::Warning)
        {
            SkillAuthoringDiagnosticStatus::Warnings
        } else {
            SkillAuthoringDiagnosticStatus::Clean
        }
    }

    pub fn new(
        skill_name: impl Into<String>,
        package_path: impl Into<String>,
        issues: Vec<SkillAuthoringDiagnosticIssue>,
    ) -> Self {
        let status = Self::status_for_issues(&issues);
        Self {
            skill_name: skill_name.into(),
            package_path: package_path.into(),
            status,
            issues,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPackageStateRecord {
    pub workspace_id: WorkspaceId,
    pub skill_name: String,
    pub runtime_state: SkillPackageRuntimeState,
    pub disabled_reason: Option<String>,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPackageFileViewDescriptor {
    pub skill_name: String,
    pub relative_path: String,
    pub content: String,
    pub size_bytes: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPackageDescriptor {
    pub metadata: SkillPackageMetadata,
    pub source: SkillPackageSource,
    pub format: SkillPackageFormat,
    pub conditions: SkillPackageConditionSummary,
    pub readiness: SkillPackageReadiness,
    pub context_blocks: Vec<SkillContextBlock>,
    pub linked_files: Vec<SkillLinkedFileDescriptor>,
    pub scan: SkillPackageScanReport,
    pub is_attachable: bool,
    pub may_be_runtime_owner: bool,
}
