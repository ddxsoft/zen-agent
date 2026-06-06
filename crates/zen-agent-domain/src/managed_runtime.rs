use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ManagedRuntimeKind {
    Node,
    Python,
}

impl ManagedRuntimeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Python => "python",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeResolutionSource {
    Disabled,
    ManualPath,
    SystemPath,
    ManagedCache,
    Unresolved,
}

impl RuntimeResolutionSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::ManualPath => "manual_path",
            Self::SystemPath => "system_path",
            Self::ManagedCache => "managed_cache",
            Self::Unresolved => "unresolved",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeResolutionState {
    Ready,
    SetupNeeded,
    DownloadDisabled,
    DownloadFailed,
    ChecksumFailed,
    ExtractFailed,
    UnsupportedPlatform,
    VersionMismatch,
    PathInvalid,
    Disabled,
}

impl RuntimeResolutionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::SetupNeeded => "setup_needed",
            Self::DownloadDisabled => "download_disabled",
            Self::DownloadFailed => "download_failed",
            Self::ChecksumFailed => "checksum_failed",
            Self::ExtractFailed => "extract_failed",
            Self::UnsupportedPlatform => "unsupported_platform",
            Self::VersionMismatch => "version_mismatch",
            Self::PathInvalid => "path_invalid",
            Self::Disabled => "disabled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ManagedRuntimeReasonCode {
    RuntimeReady,
    RuntimeDisabled,
    ManualPathInvalid,
    VersionMismatch,
    DownloadDisabled,
    DownloadFailed,
    ChecksumFailed,
    ExtractFailed,
    UnsupportedPlatform,
    SetupNeeded,
    SourcePolicyBlocked,
    SourcePolicyChecksumRequired,
    SourcePolicyOffline,
    SourcePolicyPlatformUnsupported,
}

impl ManagedRuntimeReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RuntimeReady => "runtime.ready",
            Self::RuntimeDisabled => "runtime.disabled",
            Self::ManualPathInvalid => "runtime.manual_path_invalid",
            Self::VersionMismatch => "runtime.version_mismatch",
            Self::DownloadDisabled => "runtime.download_disabled",
            Self::DownloadFailed => "runtime.download_failed",
            Self::ChecksumFailed => "runtime.checksum_failed",
            Self::ExtractFailed => "runtime.extract_failed",
            Self::UnsupportedPlatform => "runtime.unsupported_platform",
            Self::SetupNeeded => "runtime.setup_needed",
            Self::SourcePolicyBlocked => "runtime.source_policy.blocked",
            Self::SourcePolicyChecksumRequired => "runtime.source_policy.checksum_required",
            Self::SourcePolicyOffline => "runtime.source_policy.offline",
            Self::SourcePolicyPlatformUnsupported => "runtime.source_policy.platform_unsupported",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeSourcePolicyReasonCode {
    Allowed,
    Blocked,
    Offline,
    ChecksumRequired,
    PlatformUnsupported,
    NotConfigured,
}

impl RuntimeSourcePolicyReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "runtime.source_policy.allowed",
            Self::Blocked => "runtime.source_policy.blocked",
            Self::Offline => "runtime.source_policy.offline",
            Self::ChecksumRequired => "runtime.source_policy.checksum_required",
            Self::PlatformUnsupported => "runtime.source_policy.platform_unsupported",
            Self::NotConfigured => "runtime.source_policy.not_configured",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeSourcePolicyState {
    Allowed,
    Blocked,
}

impl RuntimeSourcePolicyState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeSourcePolicyRule {
    pub source_label: String,
    pub url_prefix: String,
    #[serde(default)]
    pub required_checksum: bool,
    #[serde(default)]
    pub supported_platforms: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeSourcePolicy {
    pub enabled: bool,
    pub offline_mode: bool,
    pub allowlist: Vec<RuntimeSourcePolicyRule>,
}

impl Default for RuntimeSourcePolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            offline_mode: false,
            allowlist: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeSourcePolicyDecision {
    pub state: RuntimeSourcePolicyState,
    pub reason_code: RuntimeSourcePolicyReasonCode,
    pub source_label: Option<String>,
    pub operator_hint: Option<String>,
}

impl RuntimeSourcePolicyDecision {
    pub fn allowed(&self) -> bool {
        self.state == RuntimeSourcePolicyState::Allowed
    }
}

pub fn evaluate_runtime_source_policy(
    policy: &RuntimeSourcePolicy,
    source: Option<&str>,
    checksum: Option<&str>,
    platform: &str,
) -> RuntimeSourcePolicyDecision {
    if !policy.enabled {
        return RuntimeSourcePolicyDecision {
            state: RuntimeSourcePolicyState::Allowed,
            reason_code: RuntimeSourcePolicyReasonCode::Allowed,
            source_label: Some("policy_disabled".to_owned()),
            operator_hint: None,
        };
    }

    if policy.offline_mode {
        return RuntimeSourcePolicyDecision {
            state: RuntimeSourcePolicyState::Blocked,
            reason_code: RuntimeSourcePolicyReasonCode::Offline,
            source_label: None,
            operator_hint: Some("Runtime source policy is in offline mode.".to_owned()),
        };
    }

    let Some(source) = source.filter(|source| !source.trim().is_empty()) else {
        return RuntimeSourcePolicyDecision {
            state: RuntimeSourcePolicyState::Blocked,
            reason_code: RuntimeSourcePolicyReasonCode::NotConfigured,
            source_label: None,
            operator_hint: Some("Configure an allowlisted runtime source.".to_owned()),
        };
    };

    let Some(rule) = policy
        .allowlist
        .iter()
        .find(|rule| source.starts_with(&rule.url_prefix))
    else {
        return RuntimeSourcePolicyDecision {
            state: RuntimeSourcePolicyState::Blocked,
            reason_code: RuntimeSourcePolicyReasonCode::Blocked,
            source_label: None,
            operator_hint: Some("Runtime source is not allowlisted.".to_owned()),
        };
    };

    if !rule.supported_platforms.is_empty()
        && !rule
            .supported_platforms
            .iter()
            .any(|supported| supported == platform)
    {
        return RuntimeSourcePolicyDecision {
            state: RuntimeSourcePolicyState::Blocked,
            reason_code: RuntimeSourcePolicyReasonCode::PlatformUnsupported,
            source_label: Some(rule.source_label.clone()),
            operator_hint: Some("Runtime source policy does not allow this platform.".to_owned()),
        };
    }

    if rule.required_checksum && checksum.is_none_or(|checksum| checksum.trim().is_empty()) {
        return RuntimeSourcePolicyDecision {
            state: RuntimeSourcePolicyState::Blocked,
            reason_code: RuntimeSourcePolicyReasonCode::ChecksumRequired,
            source_label: Some(rule.source_label.clone()),
            operator_hint: Some("Configure a checksum for this runtime source.".to_owned()),
        };
    }

    RuntimeSourcePolicyDecision {
        state: RuntimeSourcePolicyState::Allowed,
        reason_code: RuntimeSourcePolicyReasonCode::Allowed,
        source_label: Some(rule.source_label.clone()),
        operator_hint: None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DependencyManagerKind {
    Npm,
    Pip,
}

impl DependencyManagerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::Pip => "pip",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DependencyReadinessState {
    NotDeclared,
    Declared,
    Missing,
    ProposalReady,
    PolicyBlocked,
    Ready,
    SetupNeeded,
}

impl DependencyReadinessState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotDeclared => "not_declared",
            Self::Declared => "declared",
            Self::Missing => "missing",
            Self::ProposalReady => "proposal_ready",
            Self::PolicyBlocked => "policy_blocked",
            Self::Ready => "ready",
            Self::SetupNeeded => "setup_needed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DependencyPreparationReasonCode {
    NotDeclared,
    Declared,
    Missing,
    SetupNeeded,
    ProposalReady,
    PolicyBlocked,
    RunDisabled,
    Approved,
    Rejected,
}

impl DependencyPreparationReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotDeclared => "dependency.prepare.not_declared",
            Self::Declared => "dependency.prepare.declared",
            Self::Missing => "dependency.prepare.missing",
            Self::SetupNeeded => "dependency.prepare.setup_needed",
            Self::ProposalReady => "dependency.prepare.proposal_ready",
            Self::PolicyBlocked => "dependency.prepare.policy_blocked",
            Self::RunDisabled => "dependency.prepare.run_disabled",
            Self::Approved => "dependency.prepare.approved",
            Self::Rejected => "dependency.prepare.rejected",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DependencyPreparationReviewDecision {
    Approved,
    Rejected,
}

impl DependencyPreparationReviewDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DependencyPreparationRunPolicy {
    Disabled,
    ProposalOnly,
}

impl DependencyPreparationRunPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::ProposalOnly => "proposal_only",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyPreparationDeclaration {
    pub manager: DependencyManagerKind,
    pub manifest_path_label: String,
    pub lockfile_path_label: Option<String>,
    pub dependency_root_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyPreparationSnapshot {
    pub manager: DependencyManagerKind,
    pub state: DependencyReadinessState,
    pub reason_code: DependencyPreparationReasonCode,
    pub manifest_path_label: String,
    pub lockfile_path_label: Option<String>,
    pub dependency_root_label: Option<String>,
    pub operator_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyPreparationCommandPreview {
    pub executable: String,
    pub args: Vec<String>,
    pub working_dir_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyPreparationProposal {
    pub proposal_id: String,
    pub manager: DependencyManagerKind,
    pub state: DependencyReadinessState,
    pub reason_code: DependencyPreparationReasonCode,
    pub command_preview: DependencyPreparationCommandPreview,
    pub workspace_impact_summary: String,
    pub required_sandbox_capabilities: Vec<String>,
    pub requires_approval: bool,
    pub run_policy: DependencyPreparationRunPolicy,
    pub review_decision: Option<DependencyPreparationReviewDecision>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeCacheManifestStatus {
    Present,
    Missing,
    Corrupt,
    Incompatible,
}

impl RuntimeCacheManifestStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::Missing => "missing",
            Self::Corrupt => "corrupt",
            Self::Incompatible => "incompatible",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeCacheVerificationState {
    Verified,
    ChecksumMissing,
    ChecksumMismatch,
    VersionMismatch,
    ExecutableMissing,
    ManifestCorrupt,
}

impl RuntimeCacheVerificationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::ChecksumMissing => "checksum_missing",
            Self::ChecksumMismatch => "checksum_mismatch",
            Self::VersionMismatch => "version_mismatch",
            Self::ExecutableMissing => "executable_missing",
            Self::ManifestCorrupt => "manifest_corrupt",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeCacheLifecycleReasonCode {
    Present,
    Missing,
    CorruptManifest,
    Orphan,
    Stale,
    ChecksumVerified,
    ChecksumMismatch,
    CleanupProposed,
    CleanupApplied,
    CleanupRejected,
    CleanupNoop,
}

impl RuntimeCacheLifecycleReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Present => "runtime.cache.present",
            Self::Missing => "runtime.cache.missing",
            Self::CorruptManifest => "runtime.cache.corrupt_manifest",
            Self::Orphan => "runtime.cache.orphan",
            Self::Stale => "runtime.cache.stale",
            Self::ChecksumVerified => "runtime.cache.checksum_verified",
            Self::ChecksumMismatch => "runtime.cache.checksum_mismatch",
            Self::CleanupProposed => "runtime.cache.cleanup_proposed",
            Self::CleanupApplied => "runtime.cache.cleanup_applied",
            Self::CleanupRejected => "runtime.cache.cleanup_rejected",
            Self::CleanupNoop => "runtime.cache.cleanup_noop",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeCacheEntrySnapshot {
    pub runtime_kind: ManagedRuntimeKind,
    pub cache_key: String,
    pub required_version: String,
    pub resolved_version: Option<String>,
    pub manifest_status: RuntimeCacheManifestStatus,
    pub verification_state: Option<RuntimeCacheVerificationState>,
    pub checksum_state: Option<String>,
    pub source_label: Option<String>,
    pub path_label: String,
    pub reason_code: RuntimeCacheLifecycleReasonCode,
    pub operator_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeCachePruneProposal {
    pub proposal_id: String,
    pub dry_run: bool,
    pub entries: Vec<RuntimeCacheEntrySnapshot>,
    pub reason_code: RuntimeCacheLifecycleReasonCode,
    pub requires_operator_intent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeCacheCleanupEvidence {
    pub proposal_id: String,
    pub applied: bool,
    pub deleted_cache_keys: Vec<String>,
    pub skipped_cache_keys: Vec<String>,
    pub reason_code: RuntimeCacheLifecycleReasonCode,
    pub operator_hint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeSideEffectMode {
    None,
    Download,
}

impl RuntimeSideEffectMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Download => "download",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeVersionRequirement {
    raw: String,
}

impl RuntimeVersionRequirement {
    pub fn parse(raw: impl Into<String>) -> anyhow::Result<Self> {
        let raw = raw.into();
        if raw.trim().is_empty() {
            anyhow::bail!("runtime version requirement cannot be empty");
        }
        Ok(Self { raw })
    }

    pub fn as_str(&self) -> &str {
        &self.raw
    }

    pub fn matches_version(&self, version_output: &str) -> bool {
        let normalized = version_output
            .trim()
            .trim_start_matches("Python ")
            .trim_start_matches('v');
        let parts = normalized.split('.').collect::<Vec<_>>();
        let required = self.raw.split('.').collect::<Vec<_>>();

        match required.as_slice() {
            [major, "x"] => parts.first().is_some_and(|actual| actual == major),
            [major, minor, "x"] => {
                parts.first().is_some_and(|actual| actual == major)
                    && parts.get(1).is_some_and(|actual| actual == minor)
            }
            _ => normalized == self.raw,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedRuntimeKindConfig {
    pub enabled: bool,
    pub required_version: RuntimeVersionRequirement,
    pub manual_path: Option<String>,
    pub download_source: Option<String>,
    pub checksum: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedRuntimeConfig {
    pub prefer_system: bool,
    pub auto_download_fallback: bool,
    pub cache_dir: Option<String>,
    pub node: ManagedRuntimeKindConfig,
    pub python: ManagedRuntimeKindConfig,
}

impl Default for ManagedRuntimeConfig {
    fn default() -> Self {
        Self {
            prefer_system: true,
            auto_download_fallback: false,
            cache_dir: None,
            node: ManagedRuntimeKindConfig {
                enabled: true,
                required_version: RuntimeVersionRequirement::parse("22.x")
                    .expect("valid default node requirement"),
                manual_path: None,
                download_source: None,
                checksum: None,
            },
            python: ManagedRuntimeKindConfig {
                enabled: true,
                required_version: RuntimeVersionRequirement::parse("3.12.x")
                    .expect("valid default python requirement"),
                manual_path: None,
                download_source: None,
                checksum: None,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeResolutionEvidence {
    pub runtime_kind: ManagedRuntimeKind,
    pub required_version: String,
    pub resolved_version: Option<String>,
    pub source: RuntimeResolutionSource,
    pub state: RuntimeResolutionState,
    pub path_label: Option<String>,
    pub cache_key: Option<String>,
    pub checksum_state: Option<String>,
    pub download_source_label: Option<String>,
    pub reason_code: ManagedRuntimeReasonCode,
    pub operator_hint: Option<String>,
    pub side_effects: RuntimeSideEffectMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeBootstrapEvidence {
    pub runtime_kind: ManagedRuntimeKind,
    pub required_version: String,
    pub resolved_version: Option<String>,
    pub state: RuntimeResolutionState,
    pub source: RuntimeResolutionSource,
    pub cache_key: Option<String>,
    pub checksum_state: Option<String>,
    pub download_source_label: Option<String>,
    pub path_label: Option<String>,
    pub reason_code: ManagedRuntimeReasonCode,
    pub operator_hint: Option<String>,
    pub side_effects: RuntimeSideEffectMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_policy_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_policy_reason_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_policy_label: Option<String>,
}
