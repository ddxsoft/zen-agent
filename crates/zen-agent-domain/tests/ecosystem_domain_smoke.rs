use zen_agent_domain::{
    EcosystemReasonCode, EcosystemReasonMapping, EcosystemRollbackPosture, EcosystemSourceKind,
    EcosystemSourceSnapshot, EcosystemSourceState, EcosystemToolSnapshot, EcosystemToolVisibility,
    LocalEcosystemSnapshot,
};

#[test]
fn ecosystem_vocabulary_string_values_are_stable() {
    assert_eq!(EcosystemSourceKind::McpStdio.as_str(), "mcp.stdio");
    assert_eq!(EcosystemSourceKind::McpHttp.as_str(), "mcp.http");
    assert_eq!(EcosystemSourceKind::McpSse.as_str(), "mcp.sse");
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
    assert_eq!(
        EcosystemSourceKind::RemoteRegistryHttp.as_str(),
        "remote_registry.http"
    );
    assert_eq!(
        EcosystemSourceKind::RemoteRegistryFile.as_str(),
        "remote_registry.file"
    );

    assert_eq!(EcosystemSourceState::Configured.as_str(), "configured");
    assert_eq!(EcosystemSourceState::Disabled.as_str(), "disabled");
    assert_eq!(
        EcosystemSourceState::InvalidConfig.as_str(),
        "invalid_config"
    );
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
    assert_eq!(
        EcosystemSourceState::SandboxBlocked.as_str(),
        "sandbox_blocked"
    );
    assert_eq!(
        EcosystemSourceState::ApprovalRequired.as_str(),
        "approval_required"
    );
    assert_eq!(
        EcosystemSourceState::CatalogVisible.as_str(),
        "catalog_visible"
    );
    assert_eq!(
        EcosystemSourceState::CatalogHidden.as_str(),
        "catalog_hidden"
    );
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

    assert_eq!(
        EcosystemRollbackPosture::Unavailable.as_str(),
        "unavailable"
    );
    assert_eq!(
        EcosystemRollbackPosture::EvidenceOnly.as_str(),
        "evidence_only"
    );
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
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("mcp.transport.endpoint.invalid")
            .ecosystem_reason,
        EcosystemReasonCode::SourceConfigInvalid
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("mcp.transport.credential_ref_missing")
            .ecosystem_reason,
        EcosystemReasonCode::SourceCredentialMissing
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("mcp.trust.transport_denied").ecosystem_reason,
        EcosystemReasonCode::SourceTrustBlocked
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("mcp.trust.network_egress_denied")
            .ecosystem_reason,
        EcosystemReasonCode::SourceTrustBlocked
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("remote_registry.config.invalid")
            .ecosystem_reason,
        EcosystemReasonCode::SourceConfigInvalid
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("remote_registry.trust.blocked")
            .ecosystem_reason,
        EcosystemReasonCode::SourceTrustBlocked
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("remote_registry.credential.missing")
            .ecosystem_reason,
        EcosystemReasonCode::SourceCredentialMissing
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("remote_registry.network_egress.denied")
            .ecosystem_reason,
        EcosystemReasonCode::SourceTrustBlocked
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("remote_registry.entry.license.blocked")
            .ecosystem_reason,
        EcosystemReasonCode::SourceTrustBlocked
    );
    assert_eq!(
        EcosystemReasonMapping::from_source_reason("remote_registry.entry.publisher.blocked")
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

#[test]
fn ecosystem_snapshot_serializes_stable_fields() {
    let snapshot = LocalEcosystemSnapshot {
        ecosystem_ready: false,
        source_count: 2,
        visible_tool_count: 1,
        hidden_tool_count: 1,
        mcp_server_count: 1,
        skill_package_count: 1,
        plugin_source_count: 0,
        invalid_count: 0,
        trust_blocked_count: 1,
        credential_missing_count: 0,
        degraded_count: 0,
        conflicted_count: 0,
        side_effects: "none".to_owned(),
        next_actions: vec!["add trust policy for mcp.docs".to_owned()],
        sources: vec![EcosystemSourceSnapshot {
            source_id: "mcp.docs".to_owned(),
            display_name: "Docs MCP".to_owned(),
            source_kind: "mcp.stdio".to_owned(),
            state: EcosystemSourceState::TrustBlocked.as_str().to_owned(),
            reason_code: EcosystemReasonCode::SourceTrustBlocked.as_str().to_owned(),
            original_reason_code: Some("mcp.server.trust_blocked".to_owned()),
            trust_state: Some("blocked".to_owned()),
            credential_refs: vec!["mcp.docs.token".to_owned()],
            lifecycle_state: Some("configured".to_owned()),
            recoverable: false,
            rollback_posture: EcosystemRollbackPosture::EvidenceOnly.as_str().to_owned(),
            latest_evidence: Some("readiness static check".to_owned()),
            next_actions: vec!["review trust policy".to_owned()],
        }],
        tools: vec![EcosystemToolSnapshot {
            tool_name: "mcp.docs.search".to_owned(),
            source_id: "mcp.docs".to_owned(),
            visibility: EcosystemToolVisibility::Hidden.as_str().to_owned(),
            reason_code: EcosystemReasonCode::SourceTrustBlocked.as_str().to_owned(),
            original_reason_code: Some("mcp.server.trust_blocked".to_owned()),
            requires_approval: false,
            required_sandbox_capabilities: vec!["network".to_owned()],
            next_actions: vec!["review trust policy".to_owned()],
        }],
    };

    let value = serde_json::to_value(&snapshot).expect("serialize");
    assert_eq!(value["side_effects"], "none");
    assert_eq!(value["sources"][0]["source_kind"], "mcp.stdio");
    assert_eq!(value["tools"][0]["visibility"], "hidden");
    assert_eq!(
        value["tools"][0]["reason_code"],
        "ecosystem.source.trust.blocked"
    );
}

#[test]
fn ecosystem_snapshot_can_represent_mcp_http_and_sse_sources() {
    let snapshot = LocalEcosystemSnapshot {
        ecosystem_ready: false,
        source_count: 2,
        visible_tool_count: 0,
        hidden_tool_count: 0,
        mcp_server_count: 2,
        skill_package_count: 0,
        plugin_source_count: 0,
        invalid_count: 1,
        trust_blocked_count: 1,
        credential_missing_count: 0,
        degraded_count: 0,
        conflicted_count: 0,
        side_effects: "none".to_owned(),
        next_actions: vec![],
        sources: vec![
            EcosystemSourceSnapshot {
                source_id: "mcp.docs_http".to_owned(),
                display_name: "Docs HTTP".to_owned(),
                source_kind: "mcp.http".to_owned(),
                state: "invalid_config".to_owned(),
                reason_code: "ecosystem.source.config.invalid".to_owned(),
                original_reason_code: Some("mcp.transport.endpoint.invalid".to_owned()),
                trust_state: None,
                credential_refs: vec!["DOCS_TOKEN".to_owned()],
                lifecycle_state: Some("configured".to_owned()),
                recoverable: false,
                rollback_posture: "evidence_only".to_owned(),
                latest_evidence: Some("readiness static check".to_owned()),
                next_actions: vec!["Fix MCP endpoint URL.".to_owned()],
            },
            EcosystemSourceSnapshot {
                source_id: "mcp.docs_sse".to_owned(),
                display_name: "Docs SSE".to_owned(),
                source_kind: "mcp.sse".to_owned(),
                state: "trust_blocked".to_owned(),
                reason_code: "ecosystem.source.trust.blocked".to_owned(),
                original_reason_code: Some("mcp.trust.transport_denied".to_owned()),
                trust_state: Some("blocked".to_owned()),
                credential_refs: vec![],
                lifecycle_state: Some("configured".to_owned()),
                recoverable: false,
                rollback_posture: "evidence_only".to_owned(),
                latest_evidence: Some("readiness static check".to_owned()),
                next_actions: vec!["Review MCP trust policy.".to_owned()],
            },
        ],
        tools: vec![],
    };

    let value = serde_json::to_value(&snapshot).expect("serialize");
    assert_eq!(value["sources"][0]["source_kind"], "mcp.http");
    assert_eq!(value["sources"][1]["source_kind"], "mcp.sse");
}

#[test]
fn ecosystem_snapshot_can_represent_remote_registry_sources() {
    let snapshot = LocalEcosystemSnapshot {
        ecosystem_ready: false,
        source_count: 2,
        visible_tool_count: 0,
        hidden_tool_count: 0,
        mcp_server_count: 0,
        skill_package_count: 0,
        plugin_source_count: 0,
        invalid_count: 1,
        trust_blocked_count: 1,
        credential_missing_count: 0,
        degraded_count: 0,
        conflicted_count: 0,
        side_effects: "none".to_owned(),
        next_actions: vec!["Review remote registry policy.".to_owned()],
        sources: vec![
            EcosystemSourceSnapshot {
                source_id: "registry.docs".to_owned(),
                display_name: "Docs Registry".to_owned(),
                source_kind: "remote_registry.http".to_owned(),
                state: "invalid_config".to_owned(),
                reason_code: "ecosystem.source.config.invalid".to_owned(),
                original_reason_code: Some("remote_registry.tls.required".to_owned()),
                trust_state: Some("needs_review".to_owned()),
                credential_refs: vec!["credential.registry.docs".to_owned()],
                lifecycle_state: Some("configured".to_owned()),
                recoverable: false,
                rollback_posture: "evidence_only".to_owned(),
                latest_evidence: Some("static readiness".to_owned()),
                next_actions: vec!["Use HTTPS or explicit localhost policy.".to_owned()],
            },
            EcosystemSourceSnapshot {
                source_id: "registry.local".to_owned(),
                display_name: "Local Registry Fixture".to_owned(),
                source_kind: "remote_registry.file".to_owned(),
                state: "trust_blocked".to_owned(),
                reason_code: "ecosystem.source.trust.blocked".to_owned(),
                original_reason_code: Some("remote_registry.entry.publisher.blocked".to_owned()),
                trust_state: Some("blocked".to_owned()),
                credential_refs: vec![],
                lifecycle_state: Some("configured".to_owned()),
                recoverable: false,
                rollback_posture: "evidence_only".to_owned(),
                latest_evidence: Some("static readiness".to_owned()),
                next_actions: vec!["Allow publisher before refresh.".to_owned()],
            },
        ],
        tools: vec![],
    };

    let value = serde_json::to_value(&snapshot).expect("serialize");
    assert_eq!(value["sources"][0]["source_kind"], "remote_registry.http");
    assert_eq!(value["sources"][1]["source_kind"], "remote_registry.file");
    assert_eq!(value["visible_tool_count"], 0);
}
