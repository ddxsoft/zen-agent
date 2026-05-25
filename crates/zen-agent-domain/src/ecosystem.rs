#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EcosystemSourceKind {
    McpStdio,
    SkillPackageContext,
    SkillPackageExecutable,
    PluginLocalExecutable,
}

impl EcosystemSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::McpStdio => "mcp.stdio",
            Self::SkillPackageContext => "skill_package.context",
            Self::SkillPackageExecutable => "skill_package.executable",
            Self::PluginLocalExecutable => "plugin.local_executable",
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
            "skill.package.setup_needed"
            | "executable_source.manifest.missing_tool_metadata" => {
                EcosystemReasonCode::SourceManifestMissingMetadata
            }
            "mcp.config.invalid" | "mcp.static_config.invalid" => {
                EcosystemReasonCode::SourceConfigInvalid
            }
            "mcp.credential.missing" => EcosystemReasonCode::SourceCredentialMissing,
            "executable_source.sandbox.missing_capability" => {
                EcosystemReasonCode::SourceSandboxBlocked
            }
            "executable_source.approval.required" => {
                EcosystemReasonCode::SourceApprovalRequired
            }
            "mcp.catalog.visible"
            | "skill.package.ready"
            | "executable_source.catalog.visible" => EcosystemReasonCode::CatalogVisible,
            _ => EcosystemReasonCode::RuntimeDegraded,
        };
        Self {
            original_reason_code,
            ecosystem_reason,
        }
    }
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
