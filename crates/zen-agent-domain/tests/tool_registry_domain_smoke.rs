use zen_agent_domain::{
    normalize_mcp_network_scope, ManagedRuntimeKind, ManagedRuntimeReasonCode,
    McpRegistryCandidate, McpRegistryCandidateInput, McpRegistryCandidateState, McpRegistryDraft,
    McpRegistryDraftInput, McpServerId, McpToolGrant, McpToolRiskClass, McpTransport,
    RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode, ToolAvailability, ToolBackend, ToolCategory, ToolExecutionMode,
    ToolInputSchema, ToolPermissionLevel, ToolScope, ToolSource, ToolSpec,
};

fn mcp_registry_candidate() -> McpRegistryCandidate {
    McpRegistryCandidate::new(McpRegistryCandidateInput {
        registry_id: "official-registry".to_owned(),
        server_package_id: "docs-server".to_owned(),
        version: "1.2.3".to_owned(),
        manifest_digest: format!("sha256:{}", "a".repeat(64)),
        artifact_digest: Some(format!("sha256:{}", "b".repeat(64))),
        publisher_key_id: "publisher-docs".to_owned(),
        registry_key_id: "registry-root-1".to_owned(),
        state: McpRegistryCandidateState::Validated,
    })
    .expect("valid candidate")
}

#[test]
fn mcp_registry_candidate_requires_sha256_manifest_digest() {
    let mut input = McpRegistryCandidateInput {
        registry_id: "official-registry".to_owned(),
        server_package_id: "docs-server".to_owned(),
        version: "1.2.3".to_owned(),
        manifest_digest: format!("sha256:{}", "a".repeat(64)),
        artifact_digest: None,
        publisher_key_id: "publisher-docs".to_owned(),
        registry_key_id: "registry-root-1".to_owned(),
        state: McpRegistryCandidateState::Validated,
    };
    assert!(McpRegistryCandidate::new(input.clone()).is_ok());

    input.registry_id.clear();
    assert!(McpRegistryCandidate::new(input.clone()).is_err());
    input.registry_id = "official-registry".to_owned();
    input.version.clear();
    assert!(McpRegistryCandidate::new(input.clone()).is_err());
    input.version = "1.2.3".to_owned();
    input.manifest_digest = "not-a-sha256-digest".to_owned();
    assert!(McpRegistryCandidate::new(input).is_err());
}

#[test]
fn tool_input_schema_preserves_optional_properties_without_requiring_them() {
    let schema = ToolInputSchema::object_with_optional(
        vec![("query_text".to_owned(), "string".to_owned())],
        vec![("limit".to_owned(), "integer".to_owned())],
    );

    assert!(schema.requires_field("query_text"));
    assert!(!schema.requires_field("limit"));
    assert_eq!(schema.optional_fields[0].name, "limit");
}

#[test]
fn mcp_registry_candidate_identity_includes_publisher_and_artifact_digests() {
    let candidate = mcp_registry_candidate();
    let mut changed = McpRegistryCandidateInput {
        registry_id: candidate.registry_id().to_owned(),
        server_package_id: candidate.server_package_id().to_owned(),
        version: candidate.version().to_owned(),
        manifest_digest: candidate.manifest_digest().to_owned(),
        artifact_digest: Some(format!("sha256:{}", "c".repeat(64))),
        publisher_key_id: candidate.publisher_key_id().to_owned(),
        registry_key_id: candidate.registry_key_id().to_owned(),
        state: McpRegistryCandidateState::Validated,
    };
    let changed_artifact = McpRegistryCandidate::new(changed.clone()).expect("artifact change");
    changed.publisher_key_id = "publisher-other".to_owned();
    let changed_publisher = McpRegistryCandidate::new(changed).expect("publisher change");

    assert_ne!(candidate.candidate_id(), changed_artifact.candidate_id());
    assert_ne!(candidate.candidate_id(), changed_publisher.candidate_id());
}

#[test]
fn mcp_registry_draft_digest_changes_when_allowed_tool_name_changes() {
    let candidate = mcp_registry_candidate();
    let build_draft = |allowed_tool_names: Vec<String>| {
        McpRegistryDraft::new(McpRegistryDraftInput {
            candidate: candidate.clone(),
            transport: McpTransport::Stdio,
            endpoint_or_command: "zen-docs-mcp".to_owned(),
            args: vec!["--read-only".to_owned()],
            allowed_tool_names,
            trust_policy_digest: format!("sha256:{}", "c".repeat(64)),
            artifact_reference: "oci://example.invalid/docs@sha256:artifact".to_owned(),
            oauth_registration_id: None,
            expires_at: None,
        })
        .expect("valid immutable draft")
    };

    let first = build_draft(vec!["mcp.docs-server.search".to_owned()]);
    let changed = build_draft(vec!["mcp.docs-server.read".to_owned()]);
    assert_ne!(first.digest(), changed.digest());
}

#[test]
fn mcp_tool_grant_rejects_external_writes_without_external_mutation_profile_and_requires_stdio_sandbox() {
    let server_id = McpServerId::new("docs-server").expect("server id");
    assert!(McpToolGrant::new(
        server_id.clone(),
        "mcp.docs-server.write".to_owned(),
        McpToolRiskClass::WriteExternal,
        None,
    )
    .is_err());
    assert!(McpToolGrant::new(
        server_id.clone(),
        "mcp.docs-server.write".to_owned(),
        McpToolRiskClass::WriteExternal,
        Some("WORKSPACE_WRITE".to_owned()),
    )
    .is_err());
    assert!(McpToolGrant::new(
        server_id,
        "mcp.docs-server.write".to_owned(),
        McpToolRiskClass::WriteWorkspace,
        None,
    )
    .is_err());
}

#[test]
fn normalize_mcp_network_scope_enforces_tls_loopback_and_canonical_origin() {
    assert_eq!(
        normalize_mcp_network_scope("https://MCP.Example.COM:443/rpc?a=1", false)
            .expect("canonical https default port"),
        "https://mcp.example.com"
    );
    assert_eq!(
        normalize_mcp_network_scope("https://mcp.example.com:8443/v1", false)
            .expect("canonical https custom port"),
        "https://mcp.example.com:8443"
    );

    let err_no_localhost = normalize_mcp_network_scope("http://127.0.0.1:8080/mcp", false)
        .expect_err("http loopback must require allow_localhost");
    assert!(err_no_localhost
        .to_string()
        .contains("mcp.config.write_requires_tls"));

    assert_eq!(
        normalize_mcp_network_scope("http://127.0.0.1:8080/mcp", true)
            .expect("ipv4 loopback allowed"),
        "http://127.0.0.1:8080"
    );
    assert_eq!(
        normalize_mcp_network_scope("http://[::1]:8080/mcp", true)
            .expect("ipv6 loopback allowed"),
        "http://[::1]:8080"
    );
    assert_eq!(
        normalize_mcp_network_scope("http://localhost:8080/mcp", true)
            .expect("localhost allowed"),
        "http://localhost:8080"
    );

    let err_sub_localhost = normalize_mcp_network_scope("http://sub.localhost:8080/mcp", true)
        .expect_err("subdomain of localhost must be rejected");
    assert!(err_sub_localhost
        .to_string()
        .contains("mcp.config.write_requires_tls"));

    let err_userinfo = normalize_mcp_network_scope("https://user:pass@mcp.example.com/rpc", false)
        .expect_err("userinfo must be rejected");
    assert!(err_userinfo
        .to_string()
        .contains("mcp.network_scope.invalid"));
}

#[test]
fn mcp_tool_grant_remote_mutation_enforces_single_use_origin_and_serde_invariants() {
    let server_id = McpServerId::new("github_remote").expect("server id");
    let digest = format!("sha256:{}", "a".repeat(64));
    let future = "2099-01-01T00:00:00Z".to_owned();
    let now = time::OffsetDateTime::parse(
        "2026-12-27T12:00:00Z",
        &time::format_description::well_known::Rfc3339,
    )
    .expect("now");

    let write_ext = McpToolGrant::remote_mutation(
        server_id.clone(),
        "mcp.github_remote.create_issue".to_owned(),
        McpToolRiskClass::WriteExternal,
        "https://mcp.example.com",
        65_536,
        131_072,
        Some(future.clone()),
        "v0.34.0-mcp-remote-write",
    )
    .expect("valid WriteExternal remote grant")
    .with_config_digest(digest.clone())
    .expect("digest");

    assert_eq!(write_ext.sandbox_profile(), Some("EXTERNAL_MUTATION"));
    assert_eq!(write_ext.workspace_scope(), None);
    assert_eq!(write_ext.network_scope(), Some("https://mcp.example.com"));
    assert_eq!(write_ext.approval_mode(), Some("single_use"));
    assert!(write_ext.is_active_for_remote(now, &digest, "https://mcp.example.com"));
    assert!(!write_ext.is_active_for_remote(now, &digest, "https://other.example.com"));
    assert!(!write_ext.is_active_for_remote(
        now,
        &format!("sha256:{}", "b".repeat(64)),
        "https://mcp.example.com"
    ));

    let vcs_grant = McpToolGrant::remote_mutation(
        server_id.clone(),
        "mcp.github_remote.merge_pr".to_owned(),
        McpToolRiskClass::VcsMutation,
        "https://mcp.example.com",
        65_536,
        131_072,
        Some(future.clone()),
        "v0.34.0-mcp-remote-write",
    )
    .expect("valid VcsMutation remote grant")
    .with_config_digest(digest.clone())
    .expect("digest");
    assert!(vcs_grant.is_active_for_remote(now, &digest, "https://mcp.example.com"));

    // Rejects network_scope = "none" and Unknown risk class.
    assert!(McpToolGrant::remote_mutation(
        server_id.clone(),
        "mcp.github_remote.create_issue".to_owned(),
        McpToolRiskClass::WriteExternal,
        "none",
        65_536,
        131_072,
        Some(future.clone()),
        "v0.34.0-mcp-remote-write",
    )
    .is_err());
    assert!(McpToolGrant::remote_mutation(
        server_id.clone(),
        "mcp.github_remote.create_issue".to_owned(),
        McpToolRiskClass::Unknown,
        "https://mcp.example.com",
        65_536,
        131_072,
        Some(future.clone()),
        "v0.34.0-mcp-remote-write",
    )
    .is_err());

    // Serde round-trip for valid remote grant.
    let serialized = serde_json::to_string(&write_ext).expect("serialize remote grant");
    let deserialized: McpToolGrant =
        serde_json::from_str(&serialized).expect("deserialize valid remote grant");
    assert_eq!(deserialized, write_ext);

    // Serde try_from rejects tampered JSON (once_or_session, workspace_scope, wrong sandbox_profile).
    let tampered_mode = serialized.replace("\"single_use\"", "\"once_or_session\"");
    assert!(serde_json::from_str::<McpToolGrant>(&tampered_mode).is_err());

    let tampered_workspace =
        serialized.replace("\"workspace_scope\":null", "\"workspace_scope\":\"docs/out\"");
    assert!(serde_json::from_str::<McpToolGrant>(&tampered_workspace).is_err());

    let tampered_profile =
        serialized.replace("\"EXTERNAL_MUTATION\"", "\"WORKSPACE_WRITE\"");
    assert!(serde_json::from_str::<McpToolGrant>(&tampered_profile).is_err());

    // Preserves legacy WriteWorkspace JSON with network_scope = "no_external_access" or null.
    let legacy_json = serde_json::json!({
        "server_id": "patcher",
        "normalized_tool_name": "mcp.patcher.apply_patch",
        "risk_class": "WriteWorkspace",
        "sandbox_profile": "WORKSPACE_WRITE",
        "workspace_scope": "docs/out",
        "network_scope": "no_external_access",
        "max_input_bytes": 4096,
        "max_output_bytes": 16384,
        "approval_mode": "once_or_session",
        "expires_at": future,
        "policy_revision": "policy-v1",
        "config_digest": digest,
    })
    .to_string();
    let legacy: McpToolGrant =
        serde_json::from_str(&legacy_json).expect("legacy WriteWorkspace row must still load");
    assert_eq!(legacy.network_scope(), Some("no_external_access"));
}

#[test]
fn mcp_registry_reason_codes_are_stable() {
    assert_eq!(
        zen_agent_domain::McpRegistryReasonCode::SignatureInvalid.as_str(),
        "mcp.registry.signature_invalid"
    );
    assert_eq!(
        zen_agent_domain::McpRegistryReasonCode::DigestMismatch.as_str(),
        "mcp.registry.digest_mismatch"
    );
    assert_eq!(
        zen_agent_domain::McpRegistryReasonCode::DraftDigestMismatch.as_str(),
        "mcp.registry.draft_digest_mismatch"
    );
    assert_eq!(
        zen_agent_domain::McpRegistryReasonCode::ConfigRevisionConflict.as_str(),
        "mcp.registry.config_revision_conflict"
    );
}

#[test]
fn tool_spec_freezes_name_mode_and_schema_contract() {
    let spec = ToolSpec::native(
        "native.echo",
        "Echo text for smoke testing",
        ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
    );

    assert_eq!(spec.name, "native.echo");
    assert_eq!(spec.execution_mode, ToolExecutionMode::Native);
    assert_eq!(spec.backend, ToolBackend::NativeBuiltin);
    assert!(spec.input_schema.requires_field("text"));
    assert!(spec.is_high_frequency);
}

#[test]
fn tool_metadata_enum_string_values_are_stable() {
    assert_eq!(ToolBackend::NativeBuiltin.as_str(), "native_builtin");
    assert_eq!(ToolBackend::LegacyCompat.as_str(), "legacy_compat");
    assert_eq!(ToolBackend::Mcp.as_str(), "mcp");
    assert_eq!(
        ToolBackend::LocalPluginExecutable.as_str(),
        "local_plugin_executable"
    );
    assert_eq!(
        ToolBackend::LocalSkillExecutable.as_str(),
        "local_skill_executable"
    );

    assert_eq!(ToolCategory::System.as_str(), "system");
    assert_eq!(ToolCategory::Filesystem.as_str(), "filesystem");
    assert_eq!(ToolCategory::Shell.as_str(), "shell");
    assert_eq!(ToolCategory::Legacy.as_str(), "legacy");

    assert_eq!(ToolScope::ModelVisible.as_str(), "model_visible");
    assert_eq!(ToolScope::CliRpcOnly.as_str(), "cli_rpc_only");
    assert_eq!(ToolScope::InternalOnly.as_str(), "internal_only");

    assert_eq!(ToolPermissionLevel::None.as_str(), "none");
    assert_eq!(ToolPermissionLevel::Read.as_str(), "read");
    assert_eq!(ToolPermissionLevel::Write.as_str(), "write");
    assert_eq!(ToolPermissionLevel::Execute.as_str(), "execute");
    assert_eq!(ToolPermissionLevel::Dangerous.as_str(), "dangerous");

    assert_eq!(ToolSource::StaticBuiltin.as_str(), "static_builtin");
    assert_eq!(ToolSource::LegacyCompat.as_str(), "legacy_compat");
    assert_eq!(ToolSource::Mcp.as_str(), "mcp");
    assert_eq!(ToolSource::Plugin.as_str(), "plugin");
    assert_eq!(ToolSource::SkillPackage.as_str(), "skill_package");

    assert_eq!(ToolAvailability::Available.as_str(), "available");
    assert_eq!(ToolAvailability::Unavailable.as_str(), "unavailable");
    assert_eq!(ToolAvailability::SetupNeeded.as_str(), "setup_needed");
    assert_eq!(ToolAvailability::Disabled.as_str(), "disabled");
    assert_eq!(ToolAvailability::Degraded.as_str(), "degraded");
}

#[test]
fn native_tool_constructor_sets_metadata_defaults() {
    let spec = ToolSpec::native(
        "native.echo",
        "Echo text for smoke testing",
        ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
    );

    assert_eq!(spec.category, ToolCategory::System);
    assert_eq!(spec.backend, ToolBackend::NativeBuiltin);
    assert_eq!(spec.scope, ToolScope::ModelVisible);
    assert_eq!(spec.permission_level, ToolPermissionLevel::None);
    assert_eq!(spec.toolset, "core");
    assert!(spec.required_sandbox_capabilities.is_empty());
    assert!(!spec.requires_approval_hint);
    assert_eq!(spec.max_result_bytes, Some(16 * 1024));
    assert_eq!(spec.default_compaction_rule, "builtin_default");
    assert!(spec.concurrency_safe);
    assert_eq!(spec.source, ToolSource::StaticBuiltin);
    assert_eq!(spec.availability, ToolAvailability::Available);
}

#[test]
fn legacy_compat_constructor_sets_legacy_metadata_defaults() {
    let spec = ToolSpec::legacy_compat(
        "legacy.echo",
        "Echo text through legacy compatibility",
        ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
    );

    assert_eq!(spec.category, ToolCategory::Legacy);
    assert_eq!(spec.backend, ToolBackend::LegacyCompat);
    assert_eq!(spec.scope, ToolScope::ModelVisible);
    assert_eq!(spec.permission_level, ToolPermissionLevel::None);
    assert_eq!(spec.toolset, "legacy");
    assert_eq!(spec.source, ToolSource::LegacyCompat);
    assert_eq!(spec.availability, ToolAvailability::Available);
    assert!(!spec.is_high_frequency);
}

#[test]
fn tool_spec_metadata_customizers_keep_constructor_calls_small() {
    let spec = ToolSpec::native(
        "native.fs.read",
        "Read a UTF-8 workspace file",
        ToolInputSchema::object(vec![("path".to_owned(), "string".to_owned())]),
    )
    .with_category(ToolCategory::Filesystem)
    .with_permission_level(ToolPermissionLevel::Read)
    .with_toolset("filesystem")
    .with_required_sandbox_capabilities(vec!["workspace_read".to_owned()])
    .with_max_result_bytes(Some(64 * 1024))
    .with_default_compaction_rule("text_file_preview")
    .with_requires_approval_hint(false)
    .with_concurrency_safe(true);

    assert_eq!(spec.category, ToolCategory::Filesystem);
    assert_eq!(spec.permission_level, ToolPermissionLevel::Read);
    assert_eq!(spec.toolset, "filesystem");
    assert_eq!(spec.required_sandbox_capabilities, vec!["workspace_read"]);
    assert_eq!(spec.max_result_bytes, Some(64 * 1024));
    assert_eq!(spec.default_compaction_rule, "text_file_preview");
    assert!(!spec.requires_approval_hint);
    assert!(spec.concurrency_safe);
}

#[test]
fn tool_output_reduction_tiers_have_stable_names_and_bytes_freed() {
    assert_eq!(
        zen_agent_domain::ToolOutputReductionTier::InlineBudget.canonical_name(),
        "inline_budget"
    );
    assert_eq!(
        zen_agent_domain::ToolOutputReductionTier::RuleCompaction.canonical_name(),
        "rule_compaction"
    );
    assert_eq!(
        zen_agent_domain::ToolOutputReductionTier::MarkdownProjection.canonical_name(),
        "markdown_projection"
    );
    assert_eq!(
        zen_agent_domain::ToolOutputReductionTier::HardTruncate.canonical_name(),
        "hard_truncate"
    );

    let evidence = zen_agent_domain::ToolOutputCompactionEvidence::new(
        "tool-call-1",
        "native.shell.run",
        zen_agent_domain::ToolOutputCompactionRule::ShellOutputHeadTail,
        100,
        40,
        None,
    )
    .expect("valid evidence")
    .with_reduction_tier(zen_agent_domain::ToolOutputReductionTier::RuleCompaction);

    assert_eq!(
        evidence.reduction_tier,
        Some(zen_agent_domain::ToolOutputReductionTier::RuleCompaction)
    );
    assert_eq!(evidence.bytes_freed(), 60);
}

#[test]
fn executable_source_vocabulary_string_values_are_stable() {
    use zen_agent_domain::{
        ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState,
    };

    assert_eq!(ExecutableSourceKind::PluginLocal.as_str(), "plugin.local");
    assert_eq!(
        ExecutableSourceKind::SkillPackageLocal.as_str(),
        "skill_package.local"
    );

    assert_eq!(ExecutableSourceState::Configured.as_str(), "configured");
    assert_eq!(ExecutableSourceState::Disabled.as_str(), "disabled");
    assert_eq!(
        ExecutableSourceState::InvalidManifest.as_str(),
        "invalid_manifest"
    );
    assert_eq!(ExecutableSourceState::SetupNeeded.as_str(), "setup_needed");
    assert_eq!(
        ExecutableSourceState::TrustBlocked.as_str(),
        "trust_blocked"
    );
    assert_eq!(
        ExecutableSourceState::SandboxBlocked.as_str(),
        "sandbox_blocked"
    );
    assert_eq!(
        ExecutableSourceState::ApprovalRequired.as_str(),
        "approval_required"
    );
    assert_eq!(
        ExecutableSourceState::CatalogVisible.as_str(),
        "catalog_visible"
    );
    assert_eq!(ExecutableSourceState::Degraded.as_str(), "degraded");
    assert_eq!(ExecutableSourceState::Conflicted.as_str(), "conflicted");

    assert_eq!(
        ExecutableSourceReasonCode::ConfigDisabled.as_str(),
        "executable_source.config.disabled"
    );
    assert_eq!(
        ExecutableSourceReasonCode::ManifestInvalidShape.as_str(),
        "executable_source.manifest.invalid_shape"
    );
    assert_eq!(
        ExecutableSourceReasonCode::ManifestMissingToolMetadata.as_str(),
        "executable_source.manifest.missing_tool_metadata"
    );
    assert_eq!(
        ExecutableSourceReasonCode::TrustMissingPolicy.as_str(),
        "executable_source.trust.missing_policy"
    );
    assert_eq!(
        ExecutableSourceReasonCode::TrustBlocked.as_str(),
        "executable_source.trust.blocked"
    );
    assert_eq!(
        ExecutableSourceReasonCode::SandboxMissingCapability.as_str(),
        "executable_source.sandbox.missing_capability"
    );
    assert_eq!(
        ExecutableSourceReasonCode::ApprovalRequired.as_str(),
        "executable_source.approval.required"
    );
    assert_eq!(
        ExecutableSourceReasonCode::CatalogConflict.as_str(),
        "executable_source.catalog.conflict"
    );
    assert_eq!(
        ExecutableSourceReasonCode::CatalogVisible.as_str(),
        "executable_source.catalog.visible"
    );
    assert_eq!(
        ExecutableSourceReasonCode::RuntimeDegraded.as_str(),
        "executable_source.runtime.degraded"
    );
    assert_eq!(
        ExecutableSourceReasonCode::RuntimeSetupNeeded.as_str(),
        "executable_source.runtime.setup_needed"
    );
    assert_eq!(
        ExecutableSourceReasonCode::OutputTruncated.as_str(),
        "executable_source.output.truncated"
    );
    assert_eq!(
        ExecutableSourceReasonCode::ExecutionSucceeded.as_str(),
        "executable_source.execution.succeeded"
    );
    assert_eq!(
        ExecutableSourceReasonCode::ExecutionFailed.as_str(),
        "executable_source.execution.failed"
    );
}

#[test]
fn runtime_declared_local_executable_manifest_carries_redacted_runtime_evidence() {
    use zen_agent_domain::{
        ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState,
        LocalExecutableEntrypointRef, LocalExecutableToolManifestSnapshot,
    };

    let runtime_resolution = RuntimeResolutionEvidence {
        runtime_kind: ManagedRuntimeKind::Node,
        required_version: "22.x".to_owned(),
        resolved_version: Some("v22.11.0".to_owned()),
        source: RuntimeResolutionSource::ManagedCache,
        state: RuntimeResolutionState::Ready,
        path_label: Some("managed-cache".to_owned()),
        cache_key: Some("runtime-node/test-platform/22.x".to_owned()),
        checksum_state: Some("verified".to_owned()),
        download_source_label: Some("fixture:node".to_owned()),
        reason_code: ManagedRuntimeReasonCode::RuntimeReady,
        operator_hint: None,
        side_effects: RuntimeSideEffectMode::None,
    };

    let manifest = LocalExecutableToolManifestSnapshot {
        source_kind: ExecutableSourceKind::SkillPackageLocal,
        source_id: "skill.runtime".to_owned(),
        source_version: "1.0.0".to_owned(),
        tool_stable_id: "node-echo".to_owned(),
        display_name: "Node Echo".to_owned(),
        normalized_tool_name: "skill.runtime.node_echo".to_owned(),
        source: ToolSource::SkillPackage,
        entrypoint: LocalExecutableEntrypointRef {
            command: String::new(),
            args: vec!["--json".to_owned()],
            working_dir_ref: None,
            runtime_kind: Some(ManagedRuntimeKind::Node),
            script_entrypoint: Some("bin/echo.js".to_owned()),
            resolved_runtime_executable_path: None,
        },
        input_schema_version: "json-schema-draft7".to_owned(),
        output_contract_version: "local-executable-v1".to_owned(),
        permission_level: ToolPermissionLevel::Execute,
        toolset: "local-runtime".to_owned(),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval_hint: true,
        max_result_bytes: Some(8192),
        timeout_ms: 1000,
        default_compaction_rule: "local_executable_summary".to_owned(),
        concurrency_safe: true,
        required_env_names: vec![],
        required_config_keys: vec![],
        trust_policy_ref: Some("trust.skill.runtime".to_owned()),
        state: ExecutableSourceState::CatalogVisible,
        reason_code: ExecutableSourceReasonCode::CatalogVisible,
        redaction_marker: "[redacted:skill.runtime]".to_owned(),
        runtime_resolution: Some(runtime_resolution),
    };

    let rendered = format!("{manifest:?}");
    assert_eq!(
        manifest.entrypoint.runtime_kind,
        Some(ManagedRuntimeKind::Node)
    );
    assert_eq!(
        manifest.entrypoint.script_entrypoint.as_deref(),
        Some("bin/echo.js")
    );
    assert!(rendered.contains("managed-cache"));
    assert!(!rendered.contains("C:\\Users"));
    assert!(!rendered.contains("/home/"));
}

#[test]
fn plugin_runtime_declared_manifest_uses_same_runtime_contract_as_skill_and_mcp() {
    use zen_agent_domain::{
        ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState,
        LocalExecutableEntrypointRef, LocalExecutableToolManifestSnapshot,
    };

    let manifest = LocalExecutableToolManifestSnapshot {
        source_kind: ExecutableSourceKind::PluginLocal,
        source_id: "plugin.runtime.echo".to_owned(),
        source_version: "0.1.0".to_owned(),
        tool_stable_id: "plugin.runtime.echo/run".to_owned(),
        display_name: "Runtime Plugin Echo".to_owned(),
        normalized_tool_name: "plugin.runtime.echo.run".to_owned(),
        source: ToolSource::Plugin,
        entrypoint: LocalExecutableEntrypointRef {
            command: String::new(),
            args: vec!["--json".to_owned()],
            working_dir_ref: Some("plugin_root".to_owned()),
            runtime_kind: Some(ManagedRuntimeKind::Node),
            script_entrypoint: Some("bin/echo.js".to_owned()),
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
        required_env_names: Vec::new(),
        required_config_keys: Vec::new(),
        trust_policy_ref: Some("trust.plugin.runtime.echo".to_owned()),
        state: ExecutableSourceState::SetupNeeded,
        reason_code: ExecutableSourceReasonCode::RuntimeSetupNeeded,
        redaction_marker: "[REDACTED:plugin.runtime.echo]".to_owned(),
        runtime_resolution: Some(RuntimeResolutionEvidence {
            runtime_kind: ManagedRuntimeKind::Node,
            required_version: "22.x".to_owned(),
            resolved_version: None,
            source: RuntimeResolutionSource::Unresolved,
            state: RuntimeResolutionState::SetupNeeded,
            path_label: None,
            cache_key: None,
            checksum_state: None,
            download_source_label: None,
            reason_code: ManagedRuntimeReasonCode::SetupNeeded,
            operator_hint: Some("bootstrap node runtime".to_owned()),
            side_effects: RuntimeSideEffectMode::None,
        }),
    };

    assert_eq!(manifest.source_kind, ExecutableSourceKind::PluginLocal);
    assert_eq!(manifest.source, ToolSource::Plugin);
    assert_eq!(
        manifest.entrypoint.runtime_kind,
        Some(ManagedRuntimeKind::Node)
    );
    assert_eq!(
        manifest.entrypoint.script_entrypoint.as_deref(),
        Some("bin/echo.js")
    );
    assert_eq!(
        manifest.reason_code.as_str(),
        "executable_source.runtime.setup_needed"
    );
    assert_eq!(
        manifest
            .runtime_resolution
            .as_ref()
            .expect("runtime evidence")
            .side_effects
            .as_str(),
        "none"
    );
}
