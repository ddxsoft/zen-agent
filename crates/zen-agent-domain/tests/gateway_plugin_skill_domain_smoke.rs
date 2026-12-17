use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExtensionAccessMode, GatewayDescriptor, GatewaySessionBindingRecord, PluginDescriptor,
    SkillContextBlock, SkillDescriptor, SkillLinkedFileDescriptor, SkillLinkedFileKind,
    SkillLinkedFileScanState, SkillPackageConditionSummary, SkillPackageDescriptor,
    SkillPackageFileViewDescriptor, SkillPackageFormat, SkillPackageMetadata,
    SkillPackageReadiness, SkillPackageRuntimeState, SkillPackageScanReport,
    SkillPackageScanVerdict, SkillPackageSource, SkillPackageSourceKind, SkillPackageStateRecord,
    WorkspaceId,
};

#[test]
fn gateway_plugin_skill_descriptors_freeze_service_owned_contract() {
    let gateway = GatewayDescriptor::session_prompt_ingress(
        "gateway.loopback",
        "Loopback gateway ingress through control-plane RPC.",
    );
    let plugin = PluginDescriptor::control_plane_consumer(
        "plugin.control-plane-observer",
        vec!["GetSession".to_owned(), "WatchSessionEvents".to_owned()],
    );
    let skill = SkillDescriptor::static_context(
        "skill.safe-execution",
        "Keep tool usage aligned with personal runtime policy.",
        vec![SkillContextBlock::new(
            "policy",
            "Respect approval and budget boundaries.",
        )],
    );

    assert_eq!(gateway.access_mode, ExtensionAccessMode::GatewayIngress);
    assert_eq!(plugin.access_mode, ExtensionAccessMode::ControlPlaneGrpc);
    assert_eq!(skill.access_mode, ExtensionAccessMode::PromptContext);
    assert!(!gateway.may_be_runtime_owner);
    assert!(!plugin.may_be_runtime_owner);
    assert!(!skill.may_be_runtime_owner);
}

#[test]
fn skill_package_descriptor_freezes_v054_m1_package_contract() {
    let package = SkillPackageDescriptor {
        metadata: SkillPackageMetadata {
            name: "skill.workspace-research".to_owned(),
            description: "Bias the assistant toward workspace-grounded reasoning.".to_owned(),
            version: "1.0.0".to_owned(),
            category: "software-development".to_owned(),
            tags: vec!["workspace".to_owned(), "research".to_owned()],
        },
        source: SkillPackageSource {
            kind: SkillPackageSourceKind::Workspace,
            root_label: "workspace".to_owned(),
            relative_package_path: Some("skills/workspace-research".to_owned()),
            manifest_sha256: None,
        },
        format: SkillPackageFormat::DirectorySkillPackage,
        conditions: SkillPackageConditionSummary {
            platforms: vec!["windows".to_owned()],
            requires_toolsets: vec!["file".to_owned()],
            fallback_for_toolsets: vec![],
            requires_tools: vec![],
            fallback_for_tools: vec![],
            stages: vec![],
            exclusive_group: None,
        },
        readiness: SkillPackageReadiness {
            required_environment_variables: vec!["OPENAI_API_KEY".to_owned()],
            required_config_keys: vec!["model.default".to_owned()],
            required_references: vec![],
        },
        context_blocks: vec![SkillContextBlock::new(
            "Workspace Research",
            "Use workspace evidence before guessing.",
        )],
        linked_files: vec![SkillLinkedFileDescriptor {
            relative_path: "references/checklist.md".to_owned(),
            kind: SkillLinkedFileKind::Reference,
            size_bytes: 42,
            content_digest: "sha256:fixture".to_owned(),
            scan_state: SkillLinkedFileScanState::Allow,
            reasons: vec![],
        }],
        scan: SkillPackageScanReport {
            verdict: SkillPackageScanVerdict::Allow,
            reasons: vec![],
        },
        is_attachable: true,
        may_be_runtime_owner: false,
    };

    assert_eq!(package.metadata.name, "skill.workspace-research");
    assert_eq!(package.scan.verdict, SkillPackageScanVerdict::Allow);
    assert!(package.is_attachable);
    assert!(!package.may_be_runtime_owner);
    assert_eq!(
        package.readiness.required_environment_variables,
        vec!["OPENAI_API_KEY"]
    );
    assert_eq!(
        package.linked_files[0].relative_path,
        "references/checklist.md"
    );
}

#[test]
fn skill_package_descriptor_represents_warn_block_and_legacy_json_states() {
    let warned = SkillPackageDescriptor {
        metadata: SkillPackageMetadata {
            name: "skill.scripted".to_owned(),
            description: "Contains script support files.".to_owned(),
            version: "1.0.0".to_owned(),
            category: "automation".to_owned(),
            tags: vec![],
        },
        source: SkillPackageSource {
            kind: SkillPackageSourceKind::Profile,
            root_label: "profile".to_owned(),
            relative_package_path: Some("skills/scripted".to_owned()),
            manifest_sha256: None,
        },
        format: SkillPackageFormat::DirectorySkillPackage,
        conditions: SkillPackageConditionSummary::default(),
        readiness: SkillPackageReadiness::default(),
        context_blocks: vec![],
        linked_files: vec![SkillLinkedFileDescriptor {
            relative_path: "scripts/setup.ps1".to_owned(),
            kind: SkillLinkedFileKind::Script,
            size_bytes: 12,
            content_digest: "sha256:fixture".to_owned(),
            scan_state: SkillLinkedFileScanState::Warn,
            reasons: vec!["script file present".to_owned()],
        }],
        scan: SkillPackageScanReport {
            verdict: SkillPackageScanVerdict::Warn,
            reasons: vec!["script file present".to_owned()],
        },
        is_attachable: true,
        may_be_runtime_owner: false,
    };
    let blocked = SkillPackageDescriptor {
        metadata: SkillPackageMetadata {
            name: "invalid:skills/malformed".to_owned(),
            description: "Invalid skill package metadata.".to_owned(),
            version: "0.0.0".to_owned(),
            category: "invalid".to_owned(),
            tags: vec![],
        },
        source: SkillPackageSource {
            kind: SkillPackageSourceKind::Workspace,
            root_label: "workspace".to_owned(),
            relative_package_path: Some("skills/malformed".to_owned()),
            manifest_sha256: None,
        },
        format: SkillPackageFormat::DirectorySkillPackage,
        conditions: SkillPackageConditionSummary::default(),
        readiness: SkillPackageReadiness::default(),
        context_blocks: vec![],
        linked_files: vec![],
        scan: SkillPackageScanReport {
            verdict: SkillPackageScanVerdict::Block,
            reasons: vec!["missing required field: name".to_owned()],
        },
        is_attachable: false,
        may_be_runtime_owner: false,
    };
    let legacy = SkillPackageDescriptor {
        metadata: SkillPackageMetadata {
            name: "skill.safe-execution".to_owned(),
            description: "Legacy JSON skill.".to_owned(),
            version: "legacy-json".to_owned(),
            category: "legacy".to_owned(),
            tags: vec![],
        },
        source: SkillPackageSource {
            kind: SkillPackageSourceKind::Profile,
            root_label: "profile".to_owned(),
            relative_package_path: Some("safe.json".to_owned()),
            manifest_sha256: None,
        },
        format: SkillPackageFormat::LegacyJsonDescriptor,
        conditions: SkillPackageConditionSummary::default(),
        readiness: SkillPackageReadiness::default(),
        context_blocks: vec![SkillContextBlock::new("safe", "Respect policy.")],
        linked_files: vec![],
        scan: SkillPackageScanReport {
            verdict: SkillPackageScanVerdict::Allow,
            reasons: vec![],
        },
        is_attachable: true,
        may_be_runtime_owner: false,
    };

    assert_eq!(warned.scan.verdict, SkillPackageScanVerdict::Warn);
    assert!(warned.is_attachable);
    assert_eq!(blocked.scan.verdict, SkillPackageScanVerdict::Block);
    assert!(!blocked.is_attachable);
    assert_eq!(legacy.format, SkillPackageFormat::LegacyJsonDescriptor);
    assert!(!legacy.may_be_runtime_owner);
}

#[test]
fn gateway_session_binding_tracks_external_thread_to_session_contract() {
    let now = OffsetDateTime::now_utc();
    let binding = GatewaySessionBindingRecord::new(
        Uuid::nil(),
        "gateway.loopback",
        "thread-1",
        "session-1",
        "default",
        now,
    );

    assert_eq!(binding.gateway_name, "gateway.loopback");
    assert_eq!(binding.external_thread_id, "thread-1");
    assert_eq!(binding.session_id, "session-1");
    assert_eq!(binding.workspace_id, "default");
}

#[test]
fn skill_package_management_contract_tracks_state_and_bounded_file_view() {
    let now = OffsetDateTime::now_utc();
    let enabled = SkillPackageStateRecord {
        workspace_id: WorkspaceId("workspace-a".to_owned()),
        skill_name: "skill.workspace-research".to_owned(),
        runtime_state: SkillPackageRuntimeState::Enabled,
        disabled_reason: None,
        updated_at: now,
    };
    let disabled = SkillPackageStateRecord {
        workspace_id: WorkspaceId("workspace-a".to_owned()),
        skill_name: "skill.workspace-research".to_owned(),
        runtime_state: SkillPackageRuntimeState::Disabled,
        disabled_reason: Some("operator disabled".to_owned()),
        updated_at: now,
    };
    let view = SkillPackageFileViewDescriptor {
        skill_name: "skill.workspace-research".to_owned(),
        relative_path: "SKILL.md".to_owned(),
        content: "# Skill".to_owned(),
        size_bytes: 7,
        truncated: false,
    };

    assert_eq!(enabled.runtime_state, SkillPackageRuntimeState::Enabled);
    assert_eq!(disabled.runtime_state, SkillPackageRuntimeState::Disabled);
    assert_eq!(
        disabled.disabled_reason.as_deref(),
        Some("operator disabled")
    );
    assert_eq!(view.relative_path, "SKILL.md");
    assert!(!view.truncated);
}

#[test]
fn skill_package_readiness_reason_code_strings_are_stable() {
    use zen_agent_domain::SkillPackageReadinessReasonCode;

    assert_eq!(
        SkillPackageReadinessReasonCode::Ready.as_str(),
        "skill.package.ready"
    );
    assert_eq!(
        SkillPackageReadinessReasonCode::SetupNeeded.as_str(),
        "skill.package.setup_needed"
    );
    assert_eq!(
        SkillPackageReadinessReasonCode::Disabled.as_str(),
        "skill.package.disabled"
    );
    assert_eq!(
        SkillPackageReadinessReasonCode::BlockedScan.as_str(),
        "skill.package.blocked_scan"
    );
    assert_eq!(
        SkillPackageReadinessReasonCode::ScriptWarning.as_str(),
        "skill.package.script_warning"
    );
    assert_eq!(
        SkillPackageReadinessReasonCode::PromptContextSourceOnly.as_str(),
        "skill.package.prompt_context_source_only"
    );
}

#[test]
fn local_executable_tool_manifest_snapshot_is_redaction_safe() {
    use zen_agent_domain::{
        ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState,
        LocalExecutableEntrypointRef, LocalExecutableToolManifestSnapshot, ToolPermissionLevel,
        ToolSource,
    };

    let manifest = LocalExecutableToolManifestSnapshot {
        source_kind: ExecutableSourceKind::PluginLocal,
        source_id: "plugin.local.echo".to_owned(),
        source_version: "0.1.0".to_owned(),
        tool_stable_id: "plugin.local.echo/run".to_owned(),
        display_name: "Echo".to_owned(),
        normalized_tool_name: "plugin_echo_run".to_owned(),
        source: ToolSource::Plugin,
        entrypoint: LocalExecutableEntrypointRef {
            command: "echo-tool".to_owned(),
            args: vec!["--json".to_owned()],
            working_dir_ref: Some("plugin_root".to_owned()),
            runtime_kind: None,
            script_entrypoint: None,
            resolved_runtime_executable_path: None,
        },
        input_schema_version: "json_schema.v1".to_owned(),
        output_contract_version: "tool_output.v1".to_owned(),
        permission_level: ToolPermissionLevel::Execute,
        toolset: "plugin.local".to_owned(),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval_hint: true,
        max_result_bytes: Some(8192),
        timeout_ms: 3_000,
        default_compaction_rule: "executable_text_summary".to_owned(),
        concurrency_safe: false,
        required_env_names: vec!["ECHO_TOKEN".to_owned()],
        required_config_keys: vec!["echo.endpoint".to_owned()],
        trust_policy_ref: Some("trust.plugin.local.echo".to_owned()),
        state: ExecutableSourceState::ApprovalRequired,
        reason_code: ExecutableSourceReasonCode::ApprovalRequired,
        redaction_marker: "[REDACTED:plugin.local.echo]".to_owned(),
        runtime_resolution: None,
    };

    assert_eq!(manifest.source_kind.as_str(), "plugin.local");
    assert_eq!(manifest.source, ToolSource::Plugin);
    assert_eq!(manifest.normalized_tool_name, "plugin_echo_run");
    assert_eq!(manifest.required_env_names, vec!["ECHO_TOKEN"]);
    assert_eq!(manifest.required_config_keys, vec!["echo.endpoint"]);
    assert_eq!(
        manifest.reason_code.as_str(),
        "executable_source.approval.required"
    );
    assert!(!format!("{manifest:?}").contains("SECRET_VALUE"));
}

#[test]
fn remote_registry_vocabulary_string_values_are_stable() {
    use zen_agent_domain::{
        InstallReviewDecision, RemoteCatalogEntryKind, RemoteCatalogEntryState,
        RemoteRegistryReasonCode, RemoteRegistryTransport,
    };

    assert_eq!(RemoteRegistryTransport::Http.as_str(), "http");
    assert_eq!(RemoteRegistryTransport::File.as_str(), "file");
    assert_eq!(
        RemoteRegistryTransport::parse("http").unwrap(),
        RemoteRegistryTransport::Http
    );
    assert_eq!(
        RemoteRegistryTransport::parse("file").unwrap(),
        RemoteRegistryTransport::File
    );
    assert!(RemoteRegistryTransport::parse("git").is_err());

    assert_eq!(
        RemoteCatalogEntryKind::SkillPackage.as_str(),
        "skill_package"
    );
    assert_eq!(RemoteCatalogEntryKind::McpServer.as_str(), "mcp_server");
    assert_eq!(
        RemoteCatalogEntryKind::PluginExecutable.as_str(),
        "plugin_executable"
    );
    assert_eq!(
        RemoteCatalogEntryKind::DocumentationOnly.as_str(),
        "documentation_only"
    );

    assert_eq!(RemoteCatalogEntryState::Listed.as_str(), "listed");
    assert_eq!(RemoteCatalogEntryState::Blocked.as_str(), "blocked");
    assert_eq!(
        RemoteCatalogEntryState::ReviewRequired.as_str(),
        "review_required"
    );
    assert_eq!(
        RemoteCatalogEntryState::ProposalStaged.as_str(),
        "proposal_staged"
    );
    assert_eq!(
        RemoteCatalogEntryState::ImportedLocally.as_str(),
        "imported_locally"
    );
    assert_eq!(RemoteCatalogEntryState::Superseded.as_str(), "superseded");
    assert_eq!(RemoteCatalogEntryState::Degraded.as_str(), "degraded");

    assert_eq!(InstallReviewDecision::Pending.as_str(), "pending");
    assert_eq!(
        InstallReviewDecision::ApprovedForStaging.as_str(),
        "approved_for_staging"
    );
    assert_eq!(InstallReviewDecision::Rejected.as_str(), "rejected");
    assert_eq!(InstallReviewDecision::Expired.as_str(), "expired");

    assert_eq!(
        RemoteRegistryReasonCode::ConfigInvalid.as_str(),
        "remote_registry.config.invalid"
    );
    assert_eq!(
        RemoteRegistryReasonCode::TrustBlocked.as_str(),
        "remote_registry.trust.blocked"
    );
    assert_eq!(
        RemoteRegistryReasonCode::CredentialMissing.as_str(),
        "remote_registry.credential.missing"
    );
    assert_eq!(
        RemoteRegistryReasonCode::NetworkEgressDenied.as_str(),
        "remote_registry.network_egress.denied"
    );
    assert_eq!(
        RemoteRegistryReasonCode::TlsRequired.as_str(),
        "remote_registry.tls.required"
    );
    assert_eq!(
        RemoteRegistryReasonCode::EntryKindUnsupported.as_str(),
        "remote_registry.entry.kind.unsupported"
    );
    assert_eq!(
        RemoteRegistryReasonCode::EntryLicenseBlocked.as_str(),
        "remote_registry.entry.license.blocked"
    );
    assert_eq!(
        RemoteRegistryReasonCode::EntryPublisherBlocked.as_str(),
        "remote_registry.entry.publisher.blocked"
    );
}

#[test]
fn remote_registry_source_config_accepts_governed_https_registry() -> anyhow::Result<()> {
    use zen_agent_domain::{
        RemoteCatalogEntryKind, RemoteRegistrySourceConfig, RemoteRegistryTransport,
    };

    let config = RemoteRegistrySourceConfig::new(
        "registry.docs",
        "Docs Registry",
        true,
        RemoteRegistryTransport::Http,
        "https://registry.example.test/index.json",
        Some("trust.registry.docs".to_owned()),
        Some("credential.registry.docs".to_owned()),
        vec!["docs-team".to_owned()],
        vec![
            RemoteCatalogEntryKind::SkillPackage,
            RemoteCatalogEntryKind::McpServer,
        ],
        vec!["MIT".to_owned(), "Apache-2.0".to_owned()],
        "sha256",
        512 * 1024,
        10,
        3600,
        true,
        false,
    )?;

    assert_eq!(config.registry_id, "registry.docs");
    assert_eq!(config.transport, RemoteRegistryTransport::Http);
    assert_eq!(
        config.credential_ref.as_deref(),
        Some("credential.registry.docs")
    );
    assert!(!format!("{config:?}").contains("sk-live-secret"));
    Ok(())
}

#[test]
fn remote_registry_source_config_rejects_unsafe_or_unbounded_values() {
    use zen_agent_domain::{
        RemoteCatalogEntryKind, RemoteRegistrySourceConfig, RemoteRegistryTransport,
    };

    let missing_trust = RemoteRegistrySourceConfig::new(
        "registry.docs",
        "Docs Registry",
        true,
        RemoteRegistryTransport::Http,
        "https://registry.example.test/index.json",
        None,
        None,
        vec!["docs-team".to_owned()],
        vec![RemoteCatalogEntryKind::SkillPackage],
        vec!["MIT".to_owned()],
        "sha256",
        512 * 1024,
        10,
        3600,
        true,
        false,
    );
    assert!(missing_trust
        .unwrap_err()
        .to_string()
        .contains("trust_policy_ref"));

    let insecure_public_http = RemoteRegistrySourceConfig::new(
        "registry.docs",
        "Docs Registry",
        true,
        RemoteRegistryTransport::Http,
        "http://registry.example.test/index.json",
        Some("trust.registry.docs".to_owned()),
        None,
        vec!["docs-team".to_owned()],
        vec![RemoteCatalogEntryKind::SkillPackage],
        vec!["MIT".to_owned()],
        "sha256",
        512 * 1024,
        10,
        3600,
        true,
        false,
    );
    assert!(insecure_public_http
        .unwrap_err()
        .to_string()
        .contains("TLS"));

    let secret_credential = RemoteRegistrySourceConfig::new(
        "registry.docs",
        "Docs Registry",
        true,
        RemoteRegistryTransport::Http,
        "https://registry.example.test/index.json",
        Some("trust.registry.docs".to_owned()),
        Some("sk-live-secret".to_owned()),
        vec!["docs-team".to_owned()],
        vec![RemoteCatalogEntryKind::SkillPackage],
        vec!["MIT".to_owned()],
        "sha256",
        512 * 1024,
        10,
        3600,
        true,
        false,
    );
    assert!(secret_credential
        .unwrap_err()
        .to_string()
        .contains("credential refs must be names only"));

    let localhost_prefix_bypass = RemoteRegistrySourceConfig::new(
        "registry.docs",
        "Docs Registry",
        true,
        RemoteRegistryTransport::Http,
        "http://localhost.evil.com/index.json",
        Some("trust.registry.docs".to_owned()),
        None,
        vec!["docs-team".to_owned()],
        vec![RemoteCatalogEntryKind::SkillPackage],
        vec!["MIT".to_owned()],
        "sha256",
        512 * 1024,
        10,
        3600,
        true,
        true,
    );
    assert!(localhost_prefix_bypass
        .unwrap_err()
        .to_string()
        .contains("TLS"));

    let loopback_prefix_bypass = RemoteRegistrySourceConfig::new(
        "registry.docs",
        "Docs Registry",
        true,
        RemoteRegistryTransport::Http,
        "http://127.0.0.1.evil.com/index.json",
        Some("trust.registry.docs".to_owned()),
        None,
        vec!["docs-team".to_owned()],
        vec![RemoteCatalogEntryKind::SkillPackage],
        vec!["MIT".to_owned()],
        "sha256",
        512 * 1024,
        10,
        3600,
        true,
        true,
    );
    assert!(loopback_prefix_bypass
        .unwrap_err()
        .to_string()
        .contains("TLS"));

    let file_traversal = RemoteRegistrySourceConfig::new(
        "registry.docs",
        "Docs Registry",
        true,
        RemoteRegistryTransport::File,
        "../../secret.json",
        Some("trust.registry.docs".to_owned()),
        None,
        vec!["docs-team".to_owned()],
        vec![RemoteCatalogEntryKind::SkillPackage],
        vec!["MIT".to_owned()],
        "sha256",
        512 * 1024,
        10,
        3600,
        false,
        false,
    );
    assert!(file_traversal.is_err());

    let file_http_scheme = RemoteRegistrySourceConfig::new(
        "registry.docs",
        "Docs Registry",
        true,
        RemoteRegistryTransport::File,
        "http://evil.com/index.json",
        Some("trust.registry.docs".to_owned()),
        None,
        vec!["docs-team".to_owned()],
        vec![RemoteCatalogEntryKind::SkillPackage],
        vec!["MIT".to_owned()],
        "sha256",
        512 * 1024,
        10,
        3600,
        false,
        false,
    );
    assert!(file_http_scheme.is_err());
}

#[test]
fn remote_catalog_entry_and_refresh_evidence_are_redaction_safe() {
    use zen_agent_domain::{
        RemoteCatalogEntryKind, RemoteCatalogEntryManifestSnapshot, RemoteCatalogEntryState,
        RemoteRegistryRefreshEvidence, RemoteRegistryTransport,
    };

    let entry = RemoteCatalogEntryManifestSnapshot {
        entry_id: "skill.docs-search".to_owned(),
        kind: RemoteCatalogEntryKind::SkillPackage,
        state: RemoteCatalogEntryState::ReviewRequired,
        name: "Docs Search".to_owned(),
        summary: "Search internal documentation.".to_owned(),
        publisher: "docs-team".to_owned(),
        publisher_url: Some("https://registry.example.test/publishers/docs-team".to_owned()),
        provenance_url: Some("https://registry.example.test/provenance/docs-search".to_owned()),
        source_url: Some("https://registry.example.test/sources/docs-search".to_owned()),
        version: "1.0.0".to_owned(),
        digest_algorithm: "sha256".to_owned(),
        digest: "0123456789abcdef".repeat(4),
        license: "MIT".to_owned(),
        capability_declarations: vec!["prompt_context".to_owned()],
        required_credentials: vec!["credential.registry.docs".to_owned()],
        required_transports: vec!["http".to_owned()],
        declared_tools: vec![],
        declared_resources: vec![],
        declared_sandbox_profile: Some("workspace_read".to_owned()),
        declared_approval_requirement: Some("operator_review".to_owned()),
        declared_budget_hint: Some("low".to_owned()),
        compatibility: vec!["zen-agent>=0.7.2".to_owned()],
        reason_code: "remote_registry.entry.review_required".to_owned(),
        created_at: Some("2026-05-26T00:00:00Z".to_owned()),
        updated_at: Some("2026-05-26T00:00:00Z".to_owned()),
    };

    let evidence = RemoteRegistryRefreshEvidence {
        evidence_id: "evidence.registry.docs.1".to_owned(),
        registry_id: "registry.docs".to_owned(),
        transport: RemoteRegistryTransport::Http,
        index_url_summary: "https://registry.example.test".to_owned(),
        trust_policy_ref: Some("trust.registry.docs".to_owned()),
        credential_refs: vec!["credential.registry.docs".to_owned()],
        network_egress_allowed: true,
        request_timeout_secs: 10,
        max_index_bytes: 524288,
        index_digest_algorithm: "sha256".to_owned(),
        index_digest: "abcdef".repeat(10),
        entry_count: 1,
        blocked_entry_count: 0,
        degraded_entry_count: 0,
        reason_code: "remote_registry.refresh.succeeded".to_owned(),
        redaction_marker: "names_only".to_owned(),
        refreshed_at: "2026-05-26T00:00:00Z".to_owned(),
        entries: vec![entry],
    };

    let json = serde_json::to_string(&evidence).expect("serialize");
    assert!(json.contains("skill.docs-search"));
    assert!(json.contains("\"redaction_marker\":\"names_only\""));
    assert!(!json.contains("sk-live-secret"));
    assert!(!json.contains("TOKEN_VALUE"));
}

#[test]
fn remote_registry_m2_reason_codes_are_stable() {
    use zen_agent_domain::RemoteRegistryReasonCode;

    assert_eq!(
        RemoteRegistryReasonCode::FetchTimeout.as_str(),
        "remote_registry.fetch.timeout"
    );
    assert_eq!(
        RemoteRegistryReasonCode::FetchFailed.as_str(),
        "remote_registry.fetch.failed"
    );
    assert_eq!(
        RemoteRegistryReasonCode::IndexTooLarge.as_str(),
        "remote_registry.index.too_large"
    );
    assert_eq!(
        RemoteRegistryReasonCode::IndexInvalid.as_str(),
        "remote_registry.index.invalid"
    );
    assert_eq!(
        RemoteRegistryReasonCode::EntryDigestInvalid.as_str(),
        "remote_registry.entry.digest.invalid"
    );
    assert_eq!(
        RemoteRegistryReasonCode::EntryReviewRequired.as_str(),
        "remote_registry.entry.review_required"
    );
    assert_eq!(
        RemoteRegistryReasonCode::RefreshSucceeded.as_str(),
        "remote_registry.refresh.succeeded"
    );
}

#[test]
fn remote_registry_install_review_and_staged_proposal_are_redaction_safe() {
    use zen_agent_domain::{
        InstallReviewDecision, RemoteRegistryInstallReviewRecord,
        RemoteRegistryStagedInstallProposal,
    };

    let review = RemoteRegistryInstallReviewRecord {
        review_id: "review.registry.docs.1".to_owned(),
        registry_id: "registry.docs".to_owned(),
        entry_id: "skill.docs-search".to_owned(),
        entry_kind: "skill_package".to_owned(),
        entry_name: "Docs Search".to_owned(),
        entry_version: "1.0.0".to_owned(),
        entry_digest_algorithm: "sha256".to_owned(),
        entry_digest: "0123456789abcdef".repeat(4),
        decision: InstallReviewDecision::Pending,
        target_kind: "skill_package.import_candidate".to_owned(),
        target_summary: "stage inactive skill package import candidate".to_owned(),
        reviewed_by: None,
        review_note: None,
        reason_code: "remote_registry.review.pending".to_owned(),
        created_at: "2026-05-26T00:00:00Z".to_owned(),
        decided_at: None,
        expires_at: Some("2026-05-27T00:00:00Z".to_owned()),
        redaction_marker: "names_only".to_owned(),
    };
    let proposal = RemoteRegistryStagedInstallProposal {
        proposal_id: "proposal.registry.docs.1".to_owned(),
        review_id: review.review_id.clone(),
        registry_id: review.registry_id.clone(),
        entry_id: review.entry_id.clone(),
        source_digest_algorithm: review.entry_digest_algorithm.clone(),
        source_digest: review.entry_digest.clone(),
        target_kind: review.target_kind.clone(),
        target_summary: review.target_summary.clone(),
        state: "staged".to_owned(),
        next_action: "Inspect and consume through a future explicit local import workflow."
            .to_owned(),
        created_at: "2026-05-26T00:00:00Z".to_owned(),
        redaction_marker: "names_only".to_owned(),
    };

    assert_eq!(review.decision.as_str(), "pending");
    assert_eq!(proposal.state, "staged");
    let json = serde_json::to_string(&(review, proposal)).expect("serialize");
    assert!(!json.contains("sk-live-secret"));
    assert!(!json.contains("password="));
}

#[test]
fn remote_registry_m3_reason_codes_are_stable() {
    use zen_agent_domain::RemoteRegistryReasonCode;

    assert_eq!(
        RemoteRegistryReasonCode::ReviewPending.as_str(),
        "remote_registry.review.pending"
    );
    assert_eq!(
        RemoteRegistryReasonCode::ReviewApprovedForStaging.as_str(),
        "remote_registry.review.approved_for_staging"
    );
    assert_eq!(
        RemoteRegistryReasonCode::ReviewRejected.as_str(),
        "remote_registry.review.rejected"
    );
    assert_eq!(
        RemoteRegistryReasonCode::ReviewExpired.as_str(),
        "remote_registry.review.expired"
    );
    assert_eq!(
        RemoteRegistryReasonCode::ProposalStaged.as_str(),
        "remote_registry.proposal.staged"
    );
    assert_eq!(
        RemoteRegistryReasonCode::PluginExecutableStagingDeferred.as_str(),
        "remote_registry.plugin_executable.staging_deferred"
    );
}

#[test]
fn skill_package_readiness_keeps_legacy_json_and_serializes_required_references() {
    let legacy: SkillPackageReadiness = serde_json::from_str(
        r#"{"required_environment_variables":["OPENAI_API_KEY"],"required_config_keys":["model.default"]}"#,
    )
    .expect("legacy readiness without required_references");
    assert!(legacy.required_references.is_empty());
    let serialized = serde_json::to_value(&legacy).expect("serialize legacy readiness");
    assert!(serialized.get("required_references").is_none());

    let with_refs = SkillPackageReadiness {
        required_references: vec!["references/common.md".to_owned()],
        ..legacy
    };
    let serialized = serde_json::to_value(&with_refs).expect("serialize readiness");
    assert_eq!(serialized["required_references"][0], "references/common.md");
}
