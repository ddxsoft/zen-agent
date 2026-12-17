use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{
    ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState, ManagedRuntimeKind,
    RuntimeResolutionEvidence, ToolPermissionLevel, ToolSource, WorkspaceId,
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

    pub fn parse(value: &str) -> anyhow::Result<Self> {
        match value {
            "skill_package" => Ok(Self::SkillPackage),
            "mcp_server" => Ok(Self::McpServer),
            "plugin_executable" => Ok(Self::PluginExecutable),
            "documentation_only" => Ok(Self::DocumentationOnly),
            _ => Err(anyhow::anyhow!(
                "unsupported remote catalog entry kind: {value}"
            )),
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
    FetchTimeout,
    FetchFailed,
    IndexTooLarge,
    IndexInvalid,
    EntryDigestInvalid,
    EntryReviewRequired,
    RefreshSucceeded,
    ReviewPending,
    ReviewApprovedForStaging,
    ReviewRejected,
    ReviewExpired,
    ProposalStaged,
    PluginExecutableStagingDeferred,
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
            Self::FetchTimeout => "remote_registry.fetch.timeout",
            Self::FetchFailed => "remote_registry.fetch.failed",
            Self::IndexTooLarge => "remote_registry.index.too_large",
            Self::IndexInvalid => "remote_registry.index.invalid",
            Self::EntryDigestInvalid => "remote_registry.entry.digest.invalid",
            Self::EntryReviewRequired => "remote_registry.entry.review_required",
            Self::RefreshSucceeded => "remote_registry.refresh.succeeded",
            Self::ReviewPending => "remote_registry.review.pending",
            Self::ReviewApprovedForStaging => "remote_registry.review.approved_for_staging",
            Self::ReviewRejected => "remote_registry.review.rejected",
            Self::ReviewExpired => "remote_registry.review.expired",
            Self::ProposalStaged => "remote_registry.proposal.staged",
            Self::PluginExecutableStagingDeferred => {
                "remote_registry.plugin_executable.staging_deferred"
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteCatalogEntryManifestSnapshot {
    pub entry_id: String,
    pub kind: RemoteCatalogEntryKind,
    pub state: RemoteCatalogEntryState,
    pub name: String,
    pub summary: String,
    pub publisher: String,
    pub publisher_url: Option<String>,
    pub provenance_url: Option<String>,
    pub source_url: Option<String>,
    pub version: String,
    pub digest_algorithm: String,
    pub digest: String,
    pub license: String,
    pub capability_declarations: Vec<String>,
    pub required_credentials: Vec<String>,
    pub required_transports: Vec<String>,
    pub declared_tools: Vec<String>,
    pub declared_resources: Vec<String>,
    pub declared_sandbox_profile: Option<String>,
    pub declared_approval_requirement: Option<String>,
    pub declared_budget_hint: Option<String>,
    pub compatibility: Vec<String>,
    pub reason_code: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteRegistryRefreshEvidence {
    pub evidence_id: String,
    pub registry_id: String,
    pub transport: RemoteRegistryTransport,
    pub index_url_summary: String,
    pub trust_policy_ref: Option<String>,
    pub credential_refs: Vec<String>,
    pub network_egress_allowed: bool,
    pub request_timeout_secs: u64,
    pub max_index_bytes: u64,
    pub index_digest_algorithm: String,
    pub index_digest: String,
    pub entry_count: usize,
    pub blocked_entry_count: usize,
    pub degraded_entry_count: usize,
    pub reason_code: String,
    pub redaction_marker: String,
    pub refreshed_at: String,
    pub entries: Vec<RemoteCatalogEntryManifestSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteRegistryInstallReviewRecord {
    pub review_id: String,
    pub registry_id: String,
    pub entry_id: String,
    pub entry_kind: String,
    pub entry_name: String,
    pub entry_version: String,
    pub entry_digest_algorithm: String,
    pub entry_digest: String,
    pub decision: InstallReviewDecision,
    pub target_kind: String,
    pub target_summary: String,
    pub reviewed_by: Option<String>,
    pub review_note: Option<String>,
    pub reason_code: String,
    pub created_at: String,
    pub decided_at: Option<String>,
    pub expires_at: Option<String>,
    pub redaction_marker: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteRegistryStagedInstallProposal {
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteRegistrySourceConfig {
    pub registry_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: RemoteRegistryTransport,
    pub index_url: String,
    pub trust_policy_ref: Option<String>,
    pub credential_ref: Option<String>,
    pub allowed_publishers: Vec<String>,
    pub allowed_entry_kinds: Vec<RemoteCatalogEntryKind>,
    pub allowed_license_ids: Vec<String>,
    pub required_digest_algorithm: String,
    pub max_index_bytes: u64,
    pub request_timeout_secs: u64,
    pub cache_ttl_secs: u64,
    pub network_egress_allowed: bool,
    pub allow_localhost: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRegistrySourceSpec {
    pub registry_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: RemoteRegistryTransport,
    pub index_url: String,
    pub trust_policy_ref: Option<String>,
    pub credential_ref: Option<String>,
    pub allowed_publishers: Vec<String>,
    pub allowed_entry_kinds: Vec<RemoteCatalogEntryKind>,
    pub allowed_license_ids: Vec<String>,
    pub required_digest_algorithm: String,
    pub max_index_bytes: u64,
    pub request_timeout_secs: u64,
    pub cache_ttl_secs: u64,
    pub network_egress_allowed: bool,
    pub allow_localhost: bool,
}

impl RemoteRegistrySourceConfig {
    pub fn from_spec(spec: RemoteRegistrySourceSpec) -> anyhow::Result<Self> {
        let config = Self {
            registry_id: spec.registry_id,
            display_name: spec.display_name,
            enabled: spec.enabled,
            transport: spec.transport,
            index_url: spec.index_url,
            trust_policy_ref: spec.trust_policy_ref,
            credential_ref: spec.credential_ref,
            allowed_publishers: spec.allowed_publishers,
            allowed_entry_kinds: spec.allowed_entry_kinds,
            allowed_license_ids: spec.allowed_license_ids,
            required_digest_algorithm: spec.required_digest_algorithm,
            max_index_bytes: spec.max_index_bytes,
            request_timeout_secs: spec.request_timeout_secs,
            cache_ttl_secs: spec.cache_ttl_secs,
            network_egress_allowed: spec.network_egress_allowed,
            allow_localhost: spec.allow_localhost,
        };
        config.validate()?;
        Ok(config)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        registry_id: impl Into<String>,
        display_name: impl Into<String>,
        enabled: bool,
        transport: RemoteRegistryTransport,
        index_url: impl Into<String>,
        trust_policy_ref: Option<String>,
        credential_ref: Option<String>,
        allowed_publishers: Vec<String>,
        allowed_entry_kinds: Vec<RemoteCatalogEntryKind>,
        allowed_license_ids: Vec<String>,
        required_digest_algorithm: impl Into<String>,
        max_index_bytes: u64,
        request_timeout_secs: u64,
        cache_ttl_secs: u64,
        network_egress_allowed: bool,
        allow_localhost: bool,
    ) -> anyhow::Result<Self> {
        Self::from_spec(RemoteRegistrySourceSpec {
            registry_id: registry_id.into(),
            display_name: display_name.into(),
            enabled,
            transport,
            index_url: index_url.into(),
            trust_policy_ref,
            credential_ref,
            allowed_publishers,
            allowed_entry_kinds,
            allowed_license_ids,
            required_digest_algorithm: required_digest_algorithm.into(),
            max_index_bytes,
            request_timeout_secs,
            cache_ttl_secs,
            network_egress_allowed,
            allow_localhost,
        })
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if self.registry_id.is_empty()
            || self.registry_id.len() > 128
            || !self
                .registry_id
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
        {
            return Err(anyhow::anyhow!(
                "registry_id must be 1-128 ASCII alnum, dash, underscore, or dot characters"
            ));
        }
        if self
            .trust_policy_ref
            .as_deref()
            .map(str::is_empty)
            .unwrap_or(true)
        {
            return Err(anyhow::anyhow!(
                "remote registry trust_policy_ref is required"
            ));
        }
        if self.allowed_publishers.is_empty() {
            return Err(anyhow::anyhow!(
                "remote registry must include at least one allowed publisher"
            ));
        }
        if self.allowed_entry_kinds.is_empty() {
            return Err(anyhow::anyhow!(
                "remote registry must include at least one allowed entry kind"
            ));
        }
        if self.allowed_license_ids.is_empty() {
            return Err(anyhow::anyhow!(
                "remote registry must include at least one allowed license"
            ));
        }
        if self.required_digest_algorithm != "sha256" {
            return Err(anyhow::anyhow!(
                "remote registry required_digest_algorithm must be sha256"
            ));
        }
        if self.max_index_bytes == 0 || self.max_index_bytes > 2 * 1024 * 1024 {
            return Err(anyhow::anyhow!(
                "remote registry max_index_bytes out of bounds"
            ));
        }
        if self.request_timeout_secs == 0 || self.request_timeout_secs > 30 {
            return Err(anyhow::anyhow!(
                "remote registry request_timeout_secs out of bounds"
            ));
        }
        if self.cache_ttl_secs == 0 || self.cache_ttl_secs > 86_400 {
            return Err(anyhow::anyhow!(
                "remote registry cache_ttl_secs out of bounds"
            ));
        }
        if self
            .credential_ref
            .as_deref()
            .is_some_and(looks_like_secret_value)
        {
            return Err(anyhow::anyhow!(
                "remote registry credential refs must be names only"
            ));
        }
        match self.transport {
            RemoteRegistryTransport::Http => {
                validate_registry_http_url(&self.index_url, self.allow_localhost)?;
                if !self.network_egress_allowed {
                    return Err(anyhow::anyhow!(
                        "remote registry HTTP source requires network egress"
                    ));
                }
            }
            RemoteRegistryTransport::File => {
                validate_registry_file_url(&self.index_url)?;
            }
        }
        Ok(())
    }
}

fn validate_registry_file_url(index_url: &str) -> anyhow::Result<()> {
    let raw_path = if let Some(rest) = index_url.strip_prefix("file://") {
        // Accept `file:///abs/path` or `file://localhost/abs/path`; reject remote hosts.
        if let Some(after_localhost) = rest.strip_prefix("localhost/") {
            format!("/{after_localhost}")
        } else if rest.starts_with('/') {
            rest.to_owned()
        } else {
            return Err(anyhow::anyhow!(
                "remote registry file source URL path is invalid"
            ));
        }
    } else {
        if index_url.contains("://") || !index_url.ends_with(".json") {
            return Err(anyhow::anyhow!(
                "remote registry file source requires file URL or JSON path"
            ));
        }
        index_url.to_owned()
    };
    if raw_path.contains('\0')
        || std::path::Path::new(&raw_path)
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(anyhow::anyhow!(
            "remote registry file source path must not contain parent traversal"
        ));
    }
    Ok(())
}

fn validate_registry_http_url(index_url: &str, allow_localhost: bool) -> anyhow::Result<()> {
    let (is_https, rest) = if let Some(rest) = index_url.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = index_url.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err(anyhow::anyhow!("remote registry index_url is invalid"));
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') || authority.chars().any(char::is_whitespace)
    {
        return Err(anyhow::anyhow!("remote registry index_url is invalid"));
    }
    let host = if let Some(after_bracket) = authority.strip_prefix('[') {
        let close = after_bracket
            .find(']')
            .ok_or_else(|| anyhow::anyhow!("remote registry index_url is invalid"))?;
        let remainder = &after_bracket[close + 1..];
        if !remainder.is_empty() {
            let port = remainder
                .strip_prefix(':')
                .ok_or_else(|| anyhow::anyhow!("remote registry index_url is invalid"))?;
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return Err(anyhow::anyhow!("remote registry index_url is invalid"));
            }
        }
        &authority[..=close + 1]
    } else if let Some((h, port)) = authority.rsplit_once(':') {
        if h.is_empty() || port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err(anyhow::anyhow!("remote registry index_url is invalid"));
        }
        h
    } else {
        authority
    };
    if host.is_empty() {
        return Err(anyhow::anyhow!("remote registry index_url is invalid"));
    }
    if is_https {
        return Ok(());
    }
    if allow_localhost
        && matches!(
            host.to_ascii_lowercase().as_str(),
            "localhost" | "127.0.0.1" | "[::1]"
        )
    {
        return Ok(());
    }
    Err(anyhow::anyhow!("remote registry public HTTP requires TLS"))
}

fn looks_like_secret_value(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.starts_with("sk-")
        || lower.contains("bearer ")
        || lower.contains("api_key=")
        || lower.contains("apikey=")
        || lower.contains("password=")
        || lower.contains("secret=")
        || lower.contains("token=")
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_kind: Option<ManagedRuntimeKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_entrypoint: Option<String>,
    #[serde(default, skip)]
    pub resolved_runtime_executable_path: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_resolution: Option<RuntimeResolutionEvidence>,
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

pub const MAX_SKILL_REFERENCE_PATH_BYTES: usize = 512;

pub fn is_valid_skill_reference_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_SKILL_REFERENCE_PATH_BYTES
        && path.trim() == path
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && !path
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..")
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_sha256: Option<String>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusive_group: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPackageReadiness {
    pub required_environment_variables: Vec<String>,
    pub required_config_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_references: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillLinkedFileDescriptor {
    pub relative_path: String,
    pub kind: SkillLinkedFileKind,
    pub size_bytes: u64,
    pub content_digest: String,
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
    FileTooLarge,
    NonRegularFile,
    PackageBudgetExceeded,
    CatalogBudgetExceeded,
    PackageUnreadable,
    InvalidDescriptor,
    SourceCoverageUnknown,
    SkillMdMissing,
    SkillMdFrontmatterInvalid,
    SkillMetadataMissing,
    SkillStableNameInvalid,
    SkillDescriptionMissing,
    SkillLifecycleStateInvalid,
    SkillAttachabilityUnclear,
    LinkedFileUnsafe,
    LinkedFileOversized,
    RequiredReferenceMissing,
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
            Self::FileTooLarge => "skill.io.file_too_large",
            Self::NonRegularFile => "skill.io.non_regular_file",
            Self::PackageBudgetExceeded => "skill.io.package_budget_exceeded",
            Self::CatalogBudgetExceeded => "skill.io.catalog_budget_exceeded",
            Self::PackageUnreadable => "skill.io.package_unreadable",
            Self::InvalidDescriptor => "skill.io.invalid_descriptor",
            Self::SourceCoverageUnknown => "skill.io.source_coverage_unknown",
            Self::SkillMdMissing => "skill.authoring.skill_md.missing",
            Self::SkillMdFrontmatterInvalid => "skill.authoring.skill_md.frontmatter_invalid",
            Self::SkillMetadataMissing => "skill.authoring.metadata.missing",
            Self::SkillStableNameInvalid => "skill.authoring.metadata.stable_name_invalid",
            Self::SkillDescriptionMissing => "skill.authoring.metadata.description_missing",
            Self::SkillLifecycleStateInvalid => "skill.authoring.lifecycle.invalid",
            Self::SkillAttachabilityUnclear => "skill.authoring.attachability.unclear",
            Self::LinkedFileUnsafe => "skill.authoring.linked_file.unsafe",
            Self::LinkedFileOversized => "skill.authoring.linked_file.oversized",
            Self::RequiredReferenceMissing => {
                "skill.authoring.linked_file.required_reference_missing"
            }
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
