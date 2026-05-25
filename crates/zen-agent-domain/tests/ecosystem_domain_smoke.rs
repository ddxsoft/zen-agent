use zen_agent_domain::{
    EcosystemReasonCode, EcosystemReasonMapping, EcosystemRollbackPosture, EcosystemSourceKind,
    EcosystemSourceState, EcosystemToolVisibility,
};

#[test]
fn ecosystem_vocabulary_string_values_are_stable() {
    assert_eq!(EcosystemSourceKind::McpStdio.as_str(), "mcp.stdio");
    assert_eq!(
        EcosystemSourceKind::SkillPackageContext.as_str(),
        "skill_package.context"
    );
    assert_eq!(
        EcosystemSourceKind::SkillPackageExecutable.as_str(),
        "skill_package.executable"
    );
    assert_eq!(
        EcosystemSourceKind::PluginLocalExecutable.as_str(),
        "plugin.local_executable"
    );

    assert_eq!(EcosystemSourceState::Configured.as_str(), "configured");
    assert_eq!(EcosystemSourceState::Disabled.as_str(), "disabled");
    assert_eq!(EcosystemSourceState::InvalidConfig.as_str(), "invalid_config");
    assert_eq!(
        EcosystemSourceState::InvalidManifest.as_str(),
        "invalid_manifest"
    );
    assert_eq!(EcosystemSourceState::SetupNeeded.as_str(), "setup_needed");
    assert_eq!(EcosystemSourceState::TrustBlocked.as_str(), "trust_blocked");
    assert_eq!(
        EcosystemSourceState::CredentialMissing.as_str(),
        "credential_missing"
    );
    assert_eq!(EcosystemSourceState::SandboxBlocked.as_str(), "sandbox_blocked");
    assert_eq!(
        EcosystemSourceState::ApprovalRequired.as_str(),
        "approval_required"
    );
    assert_eq!(EcosystemSourceState::CatalogVisible.as_str(), "catalog_visible");
    assert_eq!(EcosystemSourceState::CatalogHidden.as_str(), "catalog_hidden");
    assert_eq!(EcosystemSourceState::Degraded.as_str(), "degraded");
    assert_eq!(EcosystemSourceState::Conflicted.as_str(), "conflicted");
    assert_eq!(EcosystemSourceState::Recoverable.as_str(), "recoverable");
    assert_eq!(
        EcosystemSourceState::RollbackAvailable.as_str(),
        "rollback_available"
    );

    assert_eq!(EcosystemToolVisibility::Visible.as_str(), "visible");
    assert_eq!(EcosystemToolVisibility::Hidden.as_str(), "hidden");
    assert_eq!(EcosystemToolVisibility::Conflicted.as_str(), "conflicted");
    assert_eq!(EcosystemToolVisibility::Degraded.as_str(), "degraded");

    assert_eq!(
        EcosystemReasonCode::SourceConfigInvalid.as_str(),
        "ecosystem.source.config.invalid"
    );
    assert_eq!(
        EcosystemReasonCode::SourceConfigDisabled.as_str(),
        "ecosystem.source.config.disabled"
    );
    assert_eq!(
        EcosystemReasonCode::SourceManifestInvalid.as_str(),
        "ecosystem.source.manifest.invalid"
    );
    assert_eq!(
        EcosystemReasonCode::SourceManifestMissingMetadata.as_str(),
        "ecosystem.source.manifest.missing_metadata"
    );
    assert_eq!(
        EcosystemReasonCode::SourceTrustBlocked.as_str(),
        "ecosystem.source.trust.blocked"
    );
    assert_eq!(
        EcosystemReasonCode::SourceCredentialMissing.as_str(),
        "ecosystem.source.credential.missing"
    );
    assert_eq!(
        EcosystemReasonCode::SourceSandboxBlocked.as_str(),
        "ecosystem.source.sandbox.blocked"
    );
    assert_eq!(
        EcosystemReasonCode::SourceApprovalRequired.as_str(),
        "ecosystem.source.approval.required"
    );
    assert_eq!(
        EcosystemReasonCode::CatalogVisible.as_str(),
        "ecosystem.catalog.visible"
    );
    assert_eq!(
        EcosystemReasonCode::CatalogHidden.as_str(),
        "ecosystem.catalog.hidden"
    );
    assert_eq!(
        EcosystemReasonCode::CatalogConflict.as_str(),
        "ecosystem.catalog.conflict"
    );
    assert_eq!(
        EcosystemReasonCode::RuntimeDegraded.as_str(),
        "ecosystem.runtime.degraded"
    );
    assert_eq!(
        EcosystemReasonCode::RuntimeRecovered.as_str(),
        "ecosystem.runtime.recovered"
    );
    assert_eq!(
        EcosystemReasonCode::RollbackAvailable.as_str(),
        "ecosystem.rollback.available"
    );
    assert_eq!(
        EcosystemReasonCode::RollbackApplied.as_str(),
        "ecosystem.rollback.applied"
    );
    assert_eq!(
        EcosystemReasonCode::RollbackBlocked.as_str(),
        "ecosystem.rollback.blocked"
    );

    assert_eq!(EcosystemRollbackPosture::Unavailable.as_str(), "unavailable");
    assert_eq!(EcosystemRollbackPosture::EvidenceOnly.as_str(), "evidence_only");
    assert_eq!(EcosystemRollbackPosture::Available.as_str(), "available");
    assert_eq!(EcosystemRollbackPosture::Blocked.as_str(), "blocked");
}

#[test]
fn ecosystem_reason_mapping_normalizes_existing_source_reasons() {
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("mcp.catalog.conflict").ecosystem_reason,
        EcosystemReasonCode::CatalogConflict
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("mcp.server.trust_blocked").ecosystem_reason,
        EcosystemReasonCode::SourceTrustBlocked
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("skill.package.disabled").ecosystem_reason,
        EcosystemReasonCode::SourceConfigDisabled
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("skill.package.setup_needed").ecosystem_reason,
        EcosystemReasonCode::SourceManifestMissingMetadata
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("executable_source.catalog.conflict")
            .ecosystem_reason,
        EcosystemReasonCode::CatalogConflict
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("executable_source.trust.blocked")
            .ecosystem_reason,
        EcosystemReasonCode::SourceTrustBlocked
    );
}

#[test]
fn ecosystem_reason_mapping_preserves_original_reason() {
    let mapping = EcosystemReasonMapping::from_source_reason("custom.source.reason");
    assert_eq!(mapping.original_reason_code, "custom.source.reason");
    assert_eq!(
        mapping.ecosystem_reason,
        EcosystemReasonCode::RuntimeDegraded
    );
}
