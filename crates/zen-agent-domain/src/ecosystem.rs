#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EcosystemSourceKind {
    McpStdio,
    McpHttp,
    McpSse,
    SkillPackageContext,
    SkillPackageExecutable,
    PluginLocalExecutable,
    RemoteRegistryHttp,
    RemoteRegistryFile,
}

impl EcosystemSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::McpStdio => "mcp.stdio",
            Self::McpHttp => "mcp.http",
            Self::McpSse => "mcp.sse",
            Self::SkillPackageContext => "skill_package.context",
            Self::SkillPackageExecutable => "skill_package.executable",
            Self::PluginLocalExecutable => "plugin.local_executable",
            Self::RemoteRegistryHttp => "remote_registry.http",
            Self::RemoteRegistryFile => "remote_registry.file",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EcosystemSourceState {
    Configured,
    Disabled,
    InvalidConfig,
    InvalidManifest,
    SetupNeeded,
    TrustBlocked,
    CredentialMissing,
    SandboxBlocked,
    ApprovalRequired,
    CatalogVisible,
    CatalogHidden,
    Degraded,
    Conflicted,
    Recoverable,
    RollbackAvailable,
}

impl EcosystemSourceState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Configured => "configured",
            Self::Disabled => "disabled",
            Self::InvalidConfig => "invalid_config",
            Self::InvalidManifest => "invalid_manifest",
            Self::SetupNeeded => "setup_needed",
            Self::TrustBlocked => "trust_blocked",
            Self::CredentialMissing => "credential_missing",
            Self::SandboxBlocked => "sandbox_blocked",
            Self::ApprovalRequired => "approval_required",
            Self::CatalogVisible => "catalog_visible",
            Self::CatalogHidden => "catalog_hidden",
            Self::Degraded => "degraded",
            Self::Conflicted => "conflicted",
            Self::Recoverable => "recoverable",
            Self::RollbackAvailable => "rollback_available",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EcosystemToolVisibility {
    Visible,
    Hidden,
    Conflicted,
    Degraded,
}

impl EcosystemToolVisibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Hidden => "hidden",
            Self::Conflicted => "conflicted",
            Self::Degraded => "degraded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EcosystemReasonCode {
    SourceConfigInvalid,
    SourceConfigDisabled,
    SourceManifestInvalid,
    SourceManifestMissingMetadata,
    SourceTrustBlocked,
    SourceCredentialMissing,
    SourceSandboxBlocked,
    SourceApprovalRequired,
    CatalogVisible,
    CatalogHidden,
    CatalogConflict,
    RuntimeDegraded,
    RuntimeRecovered,
    RollbackAvailable,
    RollbackApplied,
    RollbackBlocked,
}

impl EcosystemReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SourceConfigInvalid => "ecosystem.source.config.invalid",
            Self::SourceConfigDisabled => "ecosystem.source.config.disabled",
            Self::SourceManifestInvalid => "ecosystem.source.manifest.invalid",
            Self::SourceManifestMissingMetadata => "ecosystem.source.manifest.missing_metadata",
            Self::SourceTrustBlocked => "ecosystem.source.trust.blocked",
            Self::SourceCredentialMissing => "ecosystem.source.credential.missing",
            Self::SourceSandboxBlocked => "ecosystem.source.sandbox.blocked",
            Self::SourceApprovalRequired => "ecosystem.source.approval.required",
            Self::CatalogVisible => "ecosystem.catalog.visible",
            Self::CatalogHidden => "ecosystem.catalog.hidden",
            Self::CatalogConflict => "ecosystem.catalog.conflict",
            Self::RuntimeDegraded => "ecosystem.runtime.degraded",
            Self::RuntimeRecovered => "ecosystem.runtime.recovered",
            Self::RollbackAvailable => "ecosystem.rollback.available",
            Self::RollbackApplied => "ecosystem.rollback.applied",
            Self::RollbackBlocked => "ecosystem.rollback.blocked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EcosystemReasonMapping {
    pub original_reason_code: String,
    pub ecosystem_reason: EcosystemReasonCode,
}

impl EcosystemReasonMapping {
    pub fn from_source_reason(reason_code: impl Into<String>) -> Self {
        let original_reason_code = reason_code.into();
        let ecosystem_reason = match original_reason_code.as_str() {
            "mcp.catalog.conflict" | "executable_source.catalog.conflict" => {
                EcosystemReasonCode::CatalogConflict
            }
            "mcp.server.trust_blocked"
            | "mcp.trust.blocked"
            | "skill.package.trust_blocked"
            | "executable_source.trust.blocked" => EcosystemReasonCode::SourceTrustBlocked,
            "skill.package.disabled" | "executable_source.config.disabled" => {
                EcosystemReasonCode::SourceConfigDisabled
            }
            "skill.package.setup_needed" | "executable_source.manifest.missing_tool_metadata" => {
                EcosystemReasonCode::SourceManifestMissingMetadata
            }
            "mcp.config.invalid" | "mcp.static_config.invalid" => {
                EcosystemReasonCode::SourceConfigInvalid
            }
            "remote_registry.config.invalid" | "remote_registry.tls.required" => {
                EcosystemReasonCode::SourceConfigInvalid
            }
            "mcp.transport.endpoint.invalid"
            | "mcp.transport.tls_required"
            | "mcp.transport.localhost_denied"
            | "mcp.transport.unsupported" => EcosystemReasonCode::SourceConfigInvalid,
            "mcp.credential.missing" | "mcp.transport.credential_ref_missing" => {
                EcosystemReasonCode::SourceCredentialMissing
            }
            "remote_registry.credential.missing" => {
                EcosystemReasonCode::SourceCredentialMissing
            }
            "mcp.trust.transport_denied" | "mcp.trust.network_egress_denied" => {
                EcosystemReasonCode::SourceTrustBlocked
            }
            "remote_registry.trust.blocked"
            | "remote_registry.network_egress.denied"
            | "remote_registry.entry.kind.unsupported"
            | "remote_registry.entry.license.blocked"
            | "remote_registry.entry.publisher.blocked" => EcosystemReasonCode::SourceTrustBlocked,
            "executable_source.sandbox.missing_capability" => {
                EcosystemReasonCode::SourceSandboxBlocked
            }
            "executable_source.approval.required" => EcosystemReasonCode::SourceApprovalRequired,
            "mcp.catalog.visible" | "skill.package.ready" | "executable_source.catalog.visible" => {
                EcosystemReasonCode::CatalogVisible
            }
            _ => EcosystemReasonCode::RuntimeDegraded,
        };
        Self {
            original_reason_code,
            ecosystem_reason,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LocalEcosystemSnapshot {
    pub ecosystem_ready: bool,
    pub source_count: u32,
    pub visible_tool_count: u32,
    pub hidden_tool_count: u32,
    pub mcp_server_count: u32,
    pub skill_package_count: u32,
    pub plugin_source_count: u32,
    pub invalid_count: u32,
    pub trust_blocked_count: u32,
    pub credential_missing_count: u32,
    pub degraded_count: u32,
    pub conflicted_count: u32,
    pub side_effects: String,
    pub next_actions: Vec<String>,
    pub sources: Vec<EcosystemSourceSnapshot>,
    pub tools: Vec<EcosystemToolSnapshot>,
}

impl Default for LocalEcosystemSnapshot {
    fn default() -> Self {
        Self {
            ecosystem_ready: true,
            source_count: 0,
            visible_tool_count: 0,
            hidden_tool_count: 0,
            mcp_server_count: 0,
            skill_package_count: 0,
            plugin_source_count: 0,
            invalid_count: 0,
            trust_blocked_count: 0,
            credential_missing_count: 0,
            degraded_count: 0,
            conflicted_count: 0,
            side_effects: "none".to_owned(),
            next_actions: Vec::new(),
            sources: Vec::new(),
            tools: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EcosystemSourceSnapshot {
    pub source_id: String,
    pub display_name: String,
    pub source_kind: String,
    pub state: String,
    pub reason_code: String,
    pub original_reason_code: Option<String>,
    pub trust_state: Option<String>,
    pub credential_refs: Vec<String>,
    pub lifecycle_state: Option<String>,
    pub recoverable: bool,
    pub rollback_posture: String,
    pub latest_evidence: Option<String>,
    pub next_actions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EcosystemToolSnapshot {
    pub tool_name: String,
    pub source_id: String,
    pub visibility: String,
    pub reason_code: String,
    pub original_reason_code: Option<String>,
    pub requires_approval: bool,
    pub required_sandbox_capabilities: Vec<String>,
    pub next_actions: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EcosystemRollbackPosture {
    Unavailable,
    EvidenceOnly,
    Available,
    Blocked,
}

impl EcosystemRollbackPosture {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::EvidenceOnly => "evidence_only",
            Self::Available => "available",
            Self::Blocked => "blocked",
        }
    }
}
