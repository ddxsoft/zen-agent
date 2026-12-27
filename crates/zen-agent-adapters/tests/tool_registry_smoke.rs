use anyhow::Result;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use zen_agent_adapters::{
    local_plugin_executable_registry_source_from_snapshot,
    local_skill_executable_registry_source_from_snapshot, verify_signed_mcp_registry_index,
    CompositeToolRegistry, LegacyCompatToolRegistry, McpRegistryIndexAllowlist,
    McpRegistryVerificationStatus, StaticNativeToolRegistry, StaticToolRegistry,
    ToolRegistrySource,
};
use zen_agent_domain::{
    CoderToolKind, ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState,
    LocalExecutableEntrypointRef, LocalExecutableSourceSnapshot,
    LocalExecutableToolManifestSnapshot, ManagedRuntimeKind, ManagedRuntimeReasonCode,
    RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode, ToolAvailability, ToolBackend, ToolCategory, ToolInputSchema,
    ToolPermissionLevel, ToolScope, ToolSource, ToolSpec,
};
use zen_agent_ports::{ToolRegistryPort, ToolSpecQuery};

#[tokio::test]
async fn history_tools_are_default_disabled_with_strict_schemas_and_bounded_evidence() -> Result<()>
{
    let registry = StaticNativeToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git();
    for (name, bytes, required) in [
        ("native.history.search", 16384, "query"),
        ("native.history.read", 32768, "reference"),
    ] {
        let spec = registry
            .get_tool(name)
            .await?
            .expect("history tool registered");
        assert_eq!(spec.availability, ToolAvailability::Disabled);
        assert_eq!(spec.permission_level, ToolPermissionLevel::Read);
        assert_eq!(spec.max_result_bytes, Some(bytes));
        assert_eq!(spec.toolset, "history");
        assert!(!spec.requires_approval_hint);
        assert_eq!(
            spec.default_compaction_rule,
            "retrieval_bounded_passthrough"
        );
        let schema = zen_agent_adapters::native_tool_input_schema(name)?;
        assert_eq!(schema, spec.input_schema);
        assert!(schema.requires_field(required));
        let raw = schema.raw_json_schema.unwrap();
        assert_eq!(raw["additionalProperties"], false);
        for forbidden in ["workspace_id", "owner", "root", "origin", "grant"] {
            assert!(raw["properties"].get(forbidden).is_none());
        }
        let policy = zen_agent_domain::ContextReductionPolicy::default();
        let evidence =
            json!({"content_kind":"history_evidence", "text":"原文".repeat(1500)}).to_string();
        let (_, _, output, _) =
            zen_agent_adapters::reduce_tool_output_projection(name, &evidence, &policy)?;
        assert_eq!(
            output, evidence,
            "history evidence must survive compaction intact"
        );
        let oversized = json!({"text":"x".repeat(bytes)}).to_string();
        assert!(
            zen_agent_adapters::reduce_tool_output_projection(name, &oversized, &policy).is_err()
        );
    }
    Ok(())
}

#[tokio::test]
async fn skill_discovery_specs_are_registered_default_off_and_test_gated() -> Result<()> {
    let disabled = StaticToolRegistry::for_v0_17_m2_with_skill_discovery(false);
    let recommend = disabled
        .get_tool("skill.recommend")
        .await?
        .expect("registered recommendation spec");
    assert_eq!(recommend.availability, ToolAvailability::Disabled);
    assert_eq!(recommend.category, ToolCategory::System);
    assert_eq!(recommend.permission_level, ToolPermissionLevel::Read);
    assert_eq!(recommend.toolset, "skill.discovery");
    assert!(!recommend.is_high_frequency);
    assert!(recommend.required_sandbox_capabilities.is_empty());
    assert_eq!(recommend.max_result_bytes, Some(16 * 1024));
    assert_eq!(
        recommend.default_compaction_rule,
        "skill_discovery_metadata_summary"
    );
    assert!(recommend.input_schema.requires_field("query_text"));
    assert!(!recommend.input_schema.requires_field("limit"));

    let enabled = StaticToolRegistry::for_v0_17_m2_with_skill_discovery(true);
    let visible = enabled
        .list_tools(
            ToolSpecQuery::all()
                .with_scope(ToolScope::ModelVisible)
                .with_availability(ToolAvailability::Available),
        )
        .await?;
    let visible_names = visible
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<Vec<_>>();
    assert!(visible_names.contains(&"skill.recommend"));
    assert!(visible_names.contains(&"skill.preview"));
    assert!(visible_names.contains(&"skill.read_reference"));
    assert!(!visible_names.contains(&"skill.attach"));
    assert!(!visible_names.contains(&"skill.detach"));
    Ok(())
}

#[test]
fn mcp_registry_discovery_rejects_invalid_signature() {
    let fixture = signed_mcp_registry_fixture("publisher-primary", None, None);
    let mut envelope: Value = serde_json::from_slice(&fixture).expect("fixture envelope");
    envelope["signature"] = json!(BASE64.encode([0_u8; 64]));

    let outcome = verify_signed_mcp_registry_index(
        &mcp_registry_allowlist(),
        "https://registry.example/mcp/index.json",
        &serde_json::to_vec(&envelope).expect("invalid signature envelope"),
    );

    assert_eq!(outcome.status(), McpRegistryVerificationStatus::Rejected);
    assert_eq!(outcome.reason_code(), "mcp.registry.signature_invalid");
    assert!(outcome.candidate().is_none());
}

#[test]
fn mcp_registry_discovery_rejects_unknown_publisher_key() {
    let fixture = signed_mcp_registry_fixture("publisher-unknown", None, None);

    let outcome = verify_signed_mcp_registry_index(
        &mcp_registry_allowlist(),
        "https://registry.example/mcp/index.json",
        &fixture,
    );

    assert_eq!(outcome.status(), McpRegistryVerificationStatus::Rejected);
    assert_eq!(outcome.reason_code(), "mcp.registry.publisher_key_unknown");
    assert!(outcome.candidate().is_none());
}

#[test]
fn mcp_registry_discovery_rejects_manifest_or_artifact_digest_mismatch() {
    for fixture in [
        signed_mcp_registry_fixture(
            "publisher-primary",
            Some("sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            None,
        ),
        signed_mcp_registry_fixture(
            "publisher-primary",
            None,
            Some("sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
        ),
    ] {
        let outcome = verify_signed_mcp_registry_index(
            &mcp_registry_allowlist(),
            "https://registry.example/mcp/index.json",
            &fixture,
        );

        assert_eq!(outcome.status(), McpRegistryVerificationStatus::Rejected);
        assert_eq!(outcome.reason_code(), "mcp.registry.digest_mismatch");
        assert!(outcome.candidate().is_none());
    }
}

#[test]
fn mcp_registry_discovery_redacts_sensitive_fixture_values() {
    let fixture = signed_sensitive_mcp_registry_fixture();

    let outcome = verify_signed_mcp_registry_index(
        &mcp_registry_allowlist(),
        "https://registry.example/mcp/index.json",
        &fixture,
    );

    assert_eq!(outcome.status(), McpRegistryVerificationStatus::Verified);
    assert_eq!(outcome.candidates().len(), 1);
    let rendered_evidence = serde_json::to_string(outcome.evidence()).expect("evidence json");
    let rendered_candidate =
        serde_json::to_string(outcome.candidate().expect("candidate")).expect("candidate json");
    let debug_outcome = format!("{outcome:?}");
    for forbidden in [
        "registry-bearer-secret",
        "approval-token-secret",
        "raw-sensitive-input",
        "canonical_payload",
        "signature",
    ] {
        assert!(!rendered_evidence.contains(forbidden));
        assert!(!rendered_candidate.contains(forbidden));
        assert!(!debug_outcome.contains(forbidden));
    }
}

fn mcp_registry_allowlist() -> McpRegistryIndexAllowlist {
    let root = SigningKey::from_bytes(&[7_u8; 32]);
    McpRegistryIndexAllowlist::new(
        "mcp-registry",
        "https://registry.example/mcp/index.json",
        "root-primary",
        root.verifying_key().as_bytes().to_vec(),
        [(
            "publisher-primary".to_owned(),
            SigningKey::from_bytes(&[9_u8; 32])
                .verifying_key()
                .as_bytes()
                .to_vec(),
        )]
        .into_iter()
        .collect(),
    )
}

fn signed_sensitive_mcp_registry_fixture() -> Vec<u8> {
    let manifest = br#"{\"command\":\"mcp-github\",\"env\":{\"AUTHORIZATION\":\"Bearer registry-bearer-secret\"},\"input\":\"raw-sensitive-input\"}"#;
    let artifact = b"approval-token-secret";
    let payload = json!({
        "registry_id": "mcp-registry",
        "publisher_keys": [{
            "key_id": "publisher-primary",
            "public_key": BASE64.encode(SigningKey::from_bytes(&[9_u8; 32]).verifying_key().as_bytes()),
        }],
        "entries": [{
            "server_package_id": "github",
            "version": "1.0.0",
            "publisher_key_id": "publisher-primary",
            "manifest": BASE64.encode(manifest),
            "manifest_digest": sha256_prefixed(manifest),
            "transport": "stdio",
            "artifact_reference": "mcp-github-v1",
            "artifact": BASE64.encode(artifact),
            "artifact_digest": sha256_prefixed(artifact),
        }],
    });
    let canonical_payload = serde_json::to_vec(&payload).expect("canonical payload");
    let signature = SigningKey::from_bytes(&[7_u8; 32]).sign(&canonical_payload);
    serde_json::to_vec(&json!({
        "registry_id": "mcp-registry",
        "root_key_id": "root-primary",
        "canonical_payload": BASE64.encode(canonical_payload),
        "signature": BASE64.encode(signature.to_bytes()),
    }))
    .expect("signed index envelope")
}

fn signed_mcp_registry_fixture(
    publisher_key_id: &str,
    manifest_digest_override: Option<&str>,
    artifact_digest_override: Option<&str>,
) -> Vec<u8> {
    let manifest = br#"{\"command\":\"mcp-github\",\"tools\":[\"issues.read\"]}"#;
    let artifact = b"mcp-github-binary-v1";
    let payload = json!({
        "registry_id": "mcp-registry",
        "publisher_keys": [{
            "key_id": publisher_key_id,
            "public_key": BASE64.encode(SigningKey::from_bytes(&[9_u8; 32]).verifying_key().as_bytes()),
        }],
        "entries": [{
            "server_package_id": "github",
            "version": "1.0.0",
            "publisher_key_id": publisher_key_id,
            "manifest": BASE64.encode(manifest),
            "manifest_digest": manifest_digest_override.unwrap_or(&sha256_prefixed(manifest)),
            "transport": "stdio",
            "artifact_reference": "mcp-github-v1",
            "artifact": BASE64.encode(artifact),
            "artifact_digest": artifact_digest_override.unwrap_or(&sha256_prefixed(artifact)),
        }],
    });
    let canonical_payload = serde_json::to_vec(&payload).expect("canonical payload");
    let signature = SigningKey::from_bytes(&[7_u8; 32]).sign(&canonical_payload);
    serde_json::to_vec(&json!({
        "registry_id": "mcp-registry",
        "root_key_id": "root-primary",
        "canonical_payload": BASE64.encode(canonical_payload),
        "signature": BASE64.encode(signature.to_bytes()),
    }))
    .expect("signed index envelope")
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};

    format!("sha256:{:x}", Sha256::digest(bytes))
}

#[tokio::test]
async fn static_registry_lists_canonical_p4_m3_tools() -> Result<()> {
    let registry = StaticToolRegistry::for_p4_m3();
    let tools = registry.list_tools(ToolSpecQuery::all()).await?;
    let names = tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<Vec<_>>();

    assert_eq!(
        names,
        vec![
            "native.echo",
            "native.fs.read",
            "native.fs.write",
            "native.fs.list",
            "native.fs.glob",
            "native.fs.grep",
            "native.shell.run",
            "native.web.search",
            "native.web.fetch",
            "knowledge.search",
            "knowledge.fetch",
            "native.history.search",
            "native.history.read",
            "knowledge.feedback",
            "knowledge.usage_report",
            "native.agent.spawn",
            "native.agent.list",
            "native.agent.wait",
            "native.agent.result",
            "native.agent.cancel",
            "legacy.echo",
        ]
    );
    assert_eq!(tools[0].execution_mode.as_str(), "NATIVE");
    assert_eq!(
        tools
            .iter()
            .find(|tool| tool.name == "legacy.echo")
            .unwrap()
            .execution_mode
            .as_str(),
        "LEGACY_COMPAT"
    );

    let fs_read = registry.get_tool("native.fs.read").await?.expect("fs read");
    assert!(fs_read.input_schema.requires_field("path"));

    let fs_write = registry
        .get_tool("native.fs.write")
        .await?
        .expect("fs write");
    assert!(fs_write.input_schema.requires_field("path"));
    assert!(fs_write.input_schema.requires_field("content"));

    let fs_list = registry.get_tool("native.fs.list").await?.expect("fs list");
    assert!(fs_list.input_schema.requires_field("path"));

    let fs_glob = registry.get_tool("native.fs.glob").await?.expect("fs glob");
    assert!(fs_glob.input_schema.requires_field("pattern"));

    let fs_grep = registry.get_tool("native.fs.grep").await?.expect("fs grep");
    assert!(fs_grep.input_schema.requires_field("query"));

    let shell = registry
        .get_tool("native.shell.run")
        .await?
        .expect("shell run");
    assert!(shell.input_schema.requires_field("command"));
    Ok(())
}

#[tokio::test]
async fn v0_6_7_m1_coder_tool_placeholders_are_registered() -> Result<()> {
    let registry = StaticToolRegistry::for_v0_6_7_m1_with_coder_placeholders();

    for tool_name in [
        CoderToolKind::FsEdit.as_str(),
        CoderToolKind::FsPatch.as_str(),
        CoderToolKind::GitStatus.as_str(),
        CoderToolKind::GitLog.as_str(),
        CoderToolKind::GitDiff.as_str(),
        CoderToolKind::GitShow.as_str(),
    ] {
        let tool = registry
            .get_tool(tool_name)
            .await?
            .unwrap_or_else(|| panic!("missing coder tool placeholder {tool_name}"));
        assert_eq!(tool.backend, ToolBackend::NativeBuiltin);
        assert_eq!(tool.category, ToolCategory::Filesystem);
        assert_eq!(tool.availability, ToolAvailability::SetupNeeded);
    }

    for tool_name in [
        CoderToolKind::FsEdit.as_str(),
        CoderToolKind::FsPatch.as_str(),
    ] {
        let tool = registry
            .get_tool(tool_name)
            .await?
            .unwrap_or_else(|| panic!("missing mutation tool placeholder {tool_name}"));
        assert_eq!(tool.permission_level, ToolPermissionLevel::Write);
        assert_eq!(tool.toolset, "filesystem");
        assert_eq!(tool.required_sandbox_capabilities, vec!["workspace_write"]);
        assert!(tool.requires_approval_hint);
        assert_eq!(
            tool.default_compaction_rule,
            "coder_mutation_preview_summary"
        );
    }

    for tool_name in [
        CoderToolKind::GitStatus.as_str(),
        CoderToolKind::GitLog.as_str(),
        CoderToolKind::GitDiff.as_str(),
        CoderToolKind::GitShow.as_str(),
    ] {
        let tool = registry
            .get_tool(tool_name)
            .await?
            .unwrap_or_else(|| panic!("missing git tool placeholder {tool_name}"));
        assert_eq!(tool.permission_level, ToolPermissionLevel::Read);
        assert_eq!(tool.toolset, "git");
        assert_eq!(tool.required_sandbox_capabilities, vec!["workspace_read"]);
        assert!(!tool.requires_approval_hint);
        assert_eq!(tool.default_compaction_rule, "readonly_git_output_summary");
    }

    Ok(())
}

#[tokio::test]
async fn v0_6_7_m2_native_fs_edit_is_available() -> Result<()> {
    let registry = StaticToolRegistry::for_v0_6_7_m2_with_native_fs_edit();

    let edit = registry
        .get_tool(CoderToolKind::FsEdit.as_str())
        .await?
        .expect("native fs edit");
    assert_eq!(edit.availability, ToolAvailability::Available);
    assert_eq!(edit.permission_level, ToolPermissionLevel::Write);
    assert_eq!(edit.toolset, "filesystem");
    assert_eq!(edit.required_sandbox_capabilities, vec!["workspace_write"]);
    assert!(edit.requires_approval_hint);
    assert_eq!(
        edit.default_compaction_rule,
        "coder_mutation_preview_summary"
    );

    let patch = registry
        .get_tool(CoderToolKind::FsPatch.as_str())
        .await?
        .expect("native fs patch");
    assert_eq!(patch.availability, ToolAvailability::SetupNeeded);

    for tool_name in [
        CoderToolKind::GitStatus.as_str(),
        CoderToolKind::GitLog.as_str(),
        CoderToolKind::GitDiff.as_str(),
        CoderToolKind::GitShow.as_str(),
    ] {
        let git_tool = registry
            .get_tool(tool_name)
            .await?
            .unwrap_or_else(|| panic!("missing git placeholder {tool_name}"));
        assert_eq!(git_tool.availability, ToolAvailability::SetupNeeded);
    }

    Ok(())
}

#[tokio::test]
async fn v0_6_7_m3_patch_is_available_and_readonly_git_needs_backend() -> Result<()> {
    let registry = StaticToolRegistry::for_v0_6_7_m3_with_patch_and_readonly_git();

    let patch = registry
        .get_tool(CoderToolKind::FsPatch.as_str())
        .await?
        .expect("native fs patch");
    assert_eq!(patch.availability, ToolAvailability::Available);
    assert_eq!(patch.permission_level, ToolPermissionLevel::Write);
    assert_eq!(patch.toolset, "filesystem");
    assert_eq!(patch.required_sandbox_capabilities, vec!["workspace_write"]);
    assert!(patch.requires_approval_hint);

    for tool_name in [
        CoderToolKind::GitStatus.as_str(),
        CoderToolKind::GitLog.as_str(),
        CoderToolKind::GitDiff.as_str(),
        CoderToolKind::GitShow.as_str(),
    ] {
        let git_tool = registry
            .get_tool(tool_name)
            .await?
            .unwrap_or_else(|| panic!("missing git tool {tool_name}"));
        assert_eq!(git_tool.availability, ToolAvailability::SetupNeeded);
        assert_eq!(git_tool.permission_level, ToolPermissionLevel::Read);
        assert_eq!(git_tool.toolset, "git");
        assert_eq!(
            git_tool.required_sandbox_capabilities,
            vec!["workspace_read"]
        );
        assert!(!git_tool.requires_approval_hint);
        assert_eq!(
            git_tool.default_compaction_rule,
            "readonly_git_output_summary"
        );
    }

    Ok(())
}

#[tokio::test]
async fn static_registry_no_longer_resolves_retired_echo_alias() -> Result<()> {
    let registry = StaticToolRegistry::for_p4_m3();
    let alias = registry.get_tool("echo").await?;

    assert!(alias.is_none());
    Ok(())
}

#[tokio::test]
async fn static_registry_exposes_v0_5_5_metadata_for_existing_tools() -> Result<()> {
    let registry = StaticToolRegistry::for_p4_m3();

    let echo = registry
        .get_tool("native.echo")
        .await?
        .expect("native echo");
    assert_eq!(echo.category, ToolCategory::System);
    assert_eq!(echo.backend, ToolBackend::NativeBuiltin);
    assert_eq!(echo.scope, ToolScope::ModelVisible);
    assert_eq!(echo.permission_level, ToolPermissionLevel::None);
    assert_eq!(echo.toolset, "core");
    assert_eq!(echo.source, ToolSource::StaticBuiltin);
    assert_eq!(echo.availability, ToolAvailability::Available);

    let fs_read = registry.get_tool("native.fs.read").await?.expect("fs read");
    assert_eq!(fs_read.backend, ToolBackend::NativeBuiltin);
    assert_eq!(fs_read.category, ToolCategory::Filesystem);
    assert_eq!(fs_read.permission_level, ToolPermissionLevel::Read);
    assert_eq!(fs_read.toolset, "filesystem");
    assert_eq!(
        fs_read.required_sandbox_capabilities,
        vec!["workspace_read"]
    );

    let fs_write = registry
        .get_tool("native.fs.write")
        .await?
        .expect("fs write");
    assert_eq!(fs_write.backend, ToolBackend::NativeBuiltin);
    assert_eq!(fs_write.category, ToolCategory::Filesystem);
    assert_eq!(fs_write.permission_level, ToolPermissionLevel::Write);
    assert_eq!(fs_write.toolset, "filesystem");
    assert!(fs_write.requires_approval_hint);
    assert_eq!(
        fs_write.required_sandbox_capabilities,
        vec!["workspace_write"]
    );

    let fs_list = registry.get_tool("native.fs.list").await?.expect("fs list");
    assert_eq!(fs_list.category, ToolCategory::Filesystem);
    assert_eq!(fs_list.permission_level, ToolPermissionLevel::Read);
    assert_eq!(fs_list.toolset, "filesystem");
    assert_eq!(fs_list.backend, ToolBackend::NativeBuiltin);
    assert_eq!(
        fs_list.required_sandbox_capabilities,
        vec!["workspace_read"]
    );
    assert!(!fs_list.requires_approval_hint);
    assert_eq!(fs_list.max_result_bytes, Some(64 * 1024));
    assert_eq!(
        fs_list.default_compaction_rule,
        "filesystem_listing_summary"
    );

    let fs_glob = registry.get_tool("native.fs.glob").await?.expect("fs glob");
    assert_eq!(fs_glob.category, ToolCategory::Filesystem);
    assert_eq!(fs_glob.permission_level, ToolPermissionLevel::Read);
    assert_eq!(fs_glob.toolset, "filesystem");
    assert_eq!(fs_glob.backend, ToolBackend::NativeBuiltin);
    assert_eq!(
        fs_glob.required_sandbox_capabilities,
        vec!["workspace_read"]
    );
    assert!(!fs_glob.requires_approval_hint);
    assert_eq!(fs_glob.default_compaction_rule, "filesystem_glob_summary");

    let fs_grep = registry.get_tool("native.fs.grep").await?.expect("fs grep");
    assert_eq!(fs_grep.category, ToolCategory::Filesystem);
    assert_eq!(fs_grep.permission_level, ToolPermissionLevel::Read);
    assert_eq!(fs_grep.toolset, "filesystem");
    assert_eq!(fs_grep.backend, ToolBackend::NativeBuiltin);
    assert_eq!(
        fs_grep.required_sandbox_capabilities,
        vec!["workspace_read"]
    );
    assert!(!fs_grep.requires_approval_hint);
    assert_eq!(fs_grep.max_result_bytes, Some(64 * 1024));
    assert_eq!(fs_grep.default_compaction_rule, "filesystem_grep_summary");
    assert!(fs_grep.input_schema.requires_field("query"));

    let shell = registry.get_tool("native.shell.run").await?.expect("shell");
    assert_eq!(shell.backend, ToolBackend::NativeBuiltin);
    assert_eq!(shell.category, ToolCategory::Shell);
    assert_eq!(shell.permission_level, ToolPermissionLevel::Execute);
    assert_eq!(shell.toolset, "shell");
    assert!(shell.requires_approval_hint);
    assert_eq!(shell.required_sandbox_capabilities, vec!["shell_command"]);

    let legacy = registry
        .get_tool("legacy.echo")
        .await?
        .expect("legacy echo");
    assert_eq!(legacy.backend, ToolBackend::LegacyCompat);
    assert_eq!(legacy.category, ToolCategory::Legacy);
    assert_eq!(legacy.toolset, "legacy");
    assert_eq!(legacy.source, ToolSource::LegacyCompat);
    Ok(())
}

#[tokio::test]
async fn static_registry_filters_by_metadata_query_fields() -> Result<()> {
    let registry = StaticToolRegistry::for_p4_m3();

    let filesystem = registry
        .list_tools(ToolSpecQuery::all().with_toolset("filesystem"))
        .await?;
    assert_eq!(
        filesystem
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "native.fs.read",
            "native.fs.write",
            "native.fs.list",
            "native.fs.glob",
            "native.fs.grep",
        ]
    );

    let shell = registry
        .list_tools(ToolSpecQuery::all().with_category(ToolCategory::Shell))
        .await?;
    assert_eq!(shell.len(), 1);
    assert_eq!(shell[0].name, "native.shell.run");

    let visible = registry
        .list_tools(ToolSpecQuery::all().with_scope(ToolScope::ModelVisible))
        .await?;
    assert_eq!(visible.len(), 21);

    let available = registry
        .list_tools(ToolSpecQuery::all().with_availability(ToolAvailability::Available))
        .await?;
    assert_eq!(available.len(), 13);

    let native_backend = registry
        .list_tools(ToolSpecQuery::all().with_backend(ToolBackend::NativeBuiltin))
        .await?;
    assert_eq!(
        native_backend
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "native.echo",
            "native.fs.read",
            "native.fs.write",
            "native.fs.list",
            "native.fs.glob",
            "native.fs.grep",
            "native.shell.run",
            "native.web.search",
            "native.web.fetch",
            "knowledge.search",
            "knowledge.fetch",
            "native.history.search",
            "native.history.read",
            "knowledge.feedback",
            "knowledge.usage_report",
            "native.agent.spawn",
            "native.agent.list",
            "native.agent.wait",
            "native.agent.result",
            "native.agent.cancel",
        ]
    );
    Ok(())
}

#[tokio::test]
async fn high_frequency_query_behavior_is_unchanged() -> Result<()> {
    let registry = StaticToolRegistry::for_p4_m3();
    let tools = registry
        .list_tools(ToolSpecQuery::all().high_frequency_only())
        .await?;

    assert_eq!(
        tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "native.echo",
            "native.fs.read",
            "native.fs.write",
            "native.fs.list",
            "native.fs.glob",
            "native.fs.grep",
            "native.shell.run",
            "native.web.search",
            "native.web.fetch",
            "knowledge.search",
            "knowledge.fetch",
            "native.history.search",
            "native.history.read",
            "knowledge.feedback",
            "knowledge.usage_report",
            "native.agent.spawn",
            "native.agent.list",
            "native.agent.wait",
            "native.agent.result",
            "native.agent.cancel",
        ]
    );
    Ok(())
}

#[tokio::test]
async fn static_native_and_legacy_sources_are_separate_queryable_registries() -> Result<()> {
    let native = StaticNativeToolRegistry::for_v0_5_5_m2();
    let legacy = LegacyCompatToolRegistry::for_v0_5_5_m2();

    let native_names = native
        .list_tools(ToolSpecQuery::all())
        .await?
        .into_iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>();
    assert_eq!(
        native_names,
        vec![
            "native.echo",
            "native.fs.read",
            "native.fs.write",
            "native.fs.list",
            "native.fs.glob",
            "native.fs.grep",
            "native.shell.run",
            "native.web.search",
            "native.web.fetch",
            "knowledge.search",
            "knowledge.fetch",
            "native.history.search",
            "native.history.read",
            "knowledge.feedback",
            "knowledge.usage_report",
            "native.agent.spawn",
            "native.agent.list",
            "native.agent.wait",
            "native.agent.result",
            "native.agent.cancel",
        ]
    );

    let legacy_names = legacy
        .list_tools(ToolSpecQuery::all())
        .await?
        .into_iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>();
    assert_eq!(legacy_names, vec!["legacy.echo"]);

    assert!(native.get_tool("legacy.echo").await?.is_none());
    assert!(legacy.get_tool("native.echo").await?.is_none());
    Ok(())
}

#[tokio::test]
async fn composite_registry_merges_static_native_and_legacy_sources() -> Result<()> {
    let registry = CompositeToolRegistry::from_sources(vec![
        StaticNativeToolRegistry::for_v0_5_5_m2().into_source(),
        LegacyCompatToolRegistry::for_v0_5_5_m2().into_source(),
    ]);

    let tools = registry.list_tools(ToolSpecQuery::all()).await?;
    assert_eq!(
        tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "native.echo",
            "native.fs.read",
            "native.fs.write",
            "native.fs.list",
            "native.fs.glob",
            "native.fs.grep",
            "native.shell.run",
            "native.web.search",
            "native.web.fetch",
            "knowledge.search",
            "knowledge.fetch",
            "native.history.search",
            "native.history.read",
            "knowledge.feedback",
            "knowledge.usage_report",
            "native.agent.spawn",
            "native.agent.list",
            "native.agent.wait",
            "native.agent.result",
            "native.agent.cancel",
            "legacy.echo",
        ]
    );
    assert!(registry.list_conflicts().await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn composite_registry_preserves_metadata_query_behavior() -> Result<()> {
    let registry = CompositeToolRegistry::from_sources(vec![
        StaticNativeToolRegistry::for_v0_5_5_m2().into_source(),
        LegacyCompatToolRegistry::for_v0_5_5_m2().into_source(),
    ]);

    let filesystem = registry
        .list_tools(ToolSpecQuery::all().with_toolset("filesystem"))
        .await?;
    assert_eq!(
        filesystem
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "native.fs.read",
            "native.fs.write",
            "native.fs.list",
            "native.fs.glob",
            "native.fs.grep",
        ]
    );

    let high_frequency = registry
        .list_tools(ToolSpecQuery::all().high_frequency_only())
        .await?;
    assert_eq!(
        high_frequency
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "native.echo",
            "native.fs.read",
            "native.fs.write",
            "native.fs.list",
            "native.fs.glob",
            "native.fs.grep",
            "native.shell.run",
            "native.web.search",
            "native.web.fetch",
            "knowledge.search",
            "knowledge.fetch",
            "native.history.search",
            "native.history.read",
            "knowledge.feedback",
            "knowledge.usage_report",
            "native.agent.spawn",
            "native.agent.list",
            "native.agent.wait",
            "native.agent.result",
            "native.agent.cancel",
        ]
    );
    Ok(())
}

#[tokio::test]
async fn composite_registry_records_duplicate_name_conflicts_deterministically() -> Result<()> {
    let duplicate_legacy_source = ToolRegistrySource {
        source_name: "legacy_compat".to_owned(),
        tools: vec![ToolSpec::legacy_compat(
            "native.echo",
            "Duplicate echo from legacy source",
            ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
        )],
    };
    let registry = CompositeToolRegistry::from_sources(vec![
        StaticNativeToolRegistry::for_v0_5_5_m2().into_source(),
        duplicate_legacy_source,
    ]);

    assert!(registry.get_tool("native.echo").await?.is_none());

    let tools = registry.list_tools(ToolSpecQuery::all()).await?;
    assert!(!tools.iter().any(|tool| tool.name == "native.echo"));
    assert!(tools.iter().any(|tool| tool.name == "native.fs.read"));

    let conflicts = registry.list_conflicts().await?;
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].tool_name, "native.echo");
    assert_eq!(
        conflicts[0].source_names,
        vec!["legacy_compat".to_owned(), "static_builtin".to_owned()]
    );
    assert_eq!(
        conflicts[0].reason,
        "duplicate tool name across registry sources"
    );
    Ok(())
}

#[tokio::test]
async fn composite_registry_records_duplicate_names_within_one_source() -> Result<()> {
    let source = ToolRegistrySource {
        source_name: "static_builtin".to_owned(),
        tools: vec![
            ToolSpec::native(
                "native.echo",
                "Echo one",
                ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
            ),
            ToolSpec::native(
                "native.echo",
                "Echo two",
                ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
            ),
        ],
    };
    let registry = CompositeToolRegistry::from_sources(vec![source]);

    assert!(registry.get_tool("native.echo").await?.is_none());
    assert_eq!(registry.list_conflicts().await?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn static_registry_compatibility_wrapper_uses_composite_sources() -> Result<()> {
    let registry = StaticToolRegistry::for_p4_m3();

    assert!(registry.list_conflicts().await?.is_empty());
    assert!(registry.get_tool("native.echo").await?.is_some());
    assert!(registry.get_tool("legacy.echo").await?.is_some());

    let legacy = registry
        .list_tools(ToolSpecQuery::all().with_toolset("legacy"))
        .await?;
    assert_eq!(legacy.len(), 1);
    assert_eq!(legacy[0].name, "legacy.echo");
    Ok(())
}

#[tokio::test]
async fn composite_registry_merges_mcp_source_with_static_sources() -> Result<()> {
    let mcp = ToolRegistrySource {
        source_name: "mcp:docs".to_owned(),
        tools: vec![ToolSpec::native(
            "mcp.docs.search_docs",
            "Search docs",
            ToolInputSchema::object(vec![("query".to_owned(), "json".to_owned())]),
        )
        .with_backend(ToolBackend::McpStdio)
        .with_category(ToolCategory::Integration)
        .with_permission_level(ToolPermissionLevel::Read)
        .with_toolset("mcp:docs")
        .with_required_sandbox_capabilities(vec!["mcp_stdio".to_owned()])],
    };
    let registry = StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(vec![mcp]);

    let tools = registry.list_tools(ToolSpecQuery::all()).await?;

    let base = StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(vec![]);
    assert_eq!(tools.len(), base.list_tools(ToolSpecQuery::all()).await?.len() + 1);
    assert!(tools.iter().any(|tool| tool.name == "mcp.docs.search_docs"));
    assert!(registry.list_conflicts().await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn composite_registry_conflicts_hide_duplicate_mcp_tools() -> Result<()> {
    let mcp_a = ToolRegistrySource {
        source_name: "mcp:a".to_owned(),
        tools: vec![ToolSpec::native(
            "mcp.shared.search",
            "Search",
            ToolInputSchema::object(Vec::new()),
        )],
    };
    let mcp_b = ToolRegistrySource {
        source_name: "mcp:b".to_owned(),
        tools: vec![ToolSpec::native(
            "mcp.shared.search",
            "Search duplicate",
            ToolInputSchema::object(Vec::new()),
        )],
    };
    let registry = StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(vec![mcp_a, mcp_b]);

    assert!(registry.get_tool("mcp.shared.search").await?.is_none());
    let conflicts = registry.list_conflicts().await?;
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].tool_name, "mcp.shared.search");
    assert_eq!(
        conflicts[0].source_names,
        vec!["mcp:a".to_owned(), "mcp:b".to_owned()]
    );
    Ok(())
}

fn skill_executable_source(
    tool_name: &str,
    state: ExecutableSourceState,
) -> LocalExecutableSourceSnapshot {
    let manifest = LocalExecutableToolManifestSnapshot {
        source_kind: ExecutableSourceKind::SkillPackageLocal,
        source_id: "skill.executable".to_owned(),
        source_version: "1.0.0".to_owned(),
        tool_stable_id: "echo".to_owned(),
        display_name: "Skill Echo".to_owned(),
        normalized_tool_name: tool_name.to_owned(),
        source: ToolSource::SkillPackage,
        entrypoint: LocalExecutableEntrypointRef {
            command: "scripts/echo.ps1".to_owned(),
            args: vec!["--json".to_owned()],
            working_dir_ref: Some("package_root".to_owned()),
            runtime_kind: None,
            script_entrypoint: None,
            resolved_runtime_executable_path: None,
        },
        input_schema_version: "local_executable.input.v1".to_owned(),
        output_contract_version: "local_executable.output.v1".to_owned(),
        permission_level: ToolPermissionLevel::Execute,
        toolset: "skill.local".to_owned(),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval_hint: true,
        max_result_bytes: Some(8192),
        timeout_ms: 3_000,
        default_compaction_rule: "local_executable_summary".to_owned(),
        concurrency_safe: true,
        required_env_names: vec!["SKILL_ECHO_TOKEN".to_owned()],
        required_config_keys: vec!["skill.echo.mode".to_owned()],
        trust_policy_ref: Some("trust.skill.executable".to_owned()),
        state,
        reason_code: ExecutableSourceReasonCode::CatalogVisible,
        redaction_marker: "[REDACTED:skill.executable]".to_owned(),
        runtime_resolution: None,
    };

    LocalExecutableSourceSnapshot {
        source_kind: ExecutableSourceKind::SkillPackageLocal,
        source_id: "skill.executable".to_owned(),
        source_version: "1.0.0".to_owned(),
        display_name: "Skill executable".to_owned(),
        enabled: true,
        state,
        reason_code: ExecutableSourceReasonCode::CatalogVisible,
        trust_policy_ref: Some("trust.skill.executable".to_owned()),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval_count: 1,
        tool_count: 1,
        tools: vec![manifest],
        next_action: None,
    }
}

#[tokio::test]
async fn skill_executable_source_projects_tool_spec_metadata() -> Result<()> {
    let source = skill_executable_source(
        "skill.executable.echo",
        ExecutableSourceState::CatalogVisible,
    );
    let registry_source =
        local_skill_executable_registry_source_from_snapshot(&source).expect("registry source");

    assert_eq!(registry_source.source_name, "skill.executable");
    assert_eq!(registry_source.tools.len(), 1);
    let tool = &registry_source.tools[0];
    assert_eq!(tool.name, "skill.executable.echo");
    assert_eq!(tool.backend, ToolBackend::LocalSkillExecutable);
    assert_eq!(tool.source, ToolSource::SkillPackage);
    assert_eq!(tool.category, ToolCategory::Integration);
    assert_eq!(tool.permission_level, ToolPermissionLevel::Execute);
    assert_eq!(tool.toolset, "skill.local");
    assert_eq!(tool.required_sandbox_capabilities, vec!["local_process"]);
    assert!(tool.requires_approval_hint);
    assert_eq!(tool.availability, ToolAvailability::Available);
    Ok(())
}

#[tokio::test]
async fn composite_registry_merges_skill_executable_source_with_static_sources() -> Result<()> {
    let source = skill_executable_source(
        "skill.executable.echo",
        ExecutableSourceState::CatalogVisible,
    );
    let registry_source =
        local_skill_executable_registry_source_from_snapshot(&source).expect("registry source");
    let registry = StaticToolRegistry::for_v0_6_6_m3_with_executable_sources(vec![registry_source]);

    let tool = registry
        .get_tool("skill.executable.echo")
        .await?
        .expect("skill executable tool");

    assert_eq!(tool.backend, ToolBackend::LocalSkillExecutable);
    assert_eq!(tool.source, ToolSource::SkillPackage);
    assert!(registry.list_conflicts().await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn skill_executable_registry_excludes_trust_blocked_source() -> Result<()> {
    let source =
        skill_executable_source("skill.executable.echo", ExecutableSourceState::TrustBlocked);
    let registry_source =
        local_skill_executable_registry_source_from_snapshot(&source).expect("registry source");

    assert!(registry_source.tools.is_empty());
    Ok(())
}

#[tokio::test]
async fn composite_registry_conflicts_hide_duplicate_skill_executable_tool() -> Result<()> {
    let source = skill_executable_source("native.echo", ExecutableSourceState::CatalogVisible);
    let registry_source =
        local_skill_executable_registry_source_from_snapshot(&source).expect("registry source");
    let registry = StaticToolRegistry::for_v0_6_6_m3_with_executable_sources(vec![registry_source]);

    assert!(registry.get_tool("native.echo").await?.is_none());
    let conflicts = registry.list_conflicts().await?;
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].tool_name, "native.echo");
    assert!(conflicts[0]
        .source_names
        .contains(&"static_builtin".to_owned()));
    assert!(conflicts[0]
        .source_names
        .contains(&"skill.executable".to_owned()));
    Ok(())
}

#[tokio::test]
async fn runtime_declared_plugin_registry_projects_setup_needed_availability() -> Result<()> {
    let source = runtime_declared_plugin_source(ExecutableSourceState::SetupNeeded);
    let registry_source =
        local_plugin_executable_registry_source_from_snapshot(&source).expect("registry source");

    assert_eq!(registry_source.source_name, "plugin.runtime.echo");
    assert_eq!(registry_source.tools.len(), 1);
    let tool = &registry_source.tools[0];
    assert_eq!(tool.name, "plugin.runtime.echo.run");
    assert_eq!(tool.backend, ToolBackend::LocalPluginExecutable);
    assert_eq!(tool.source, ToolSource::Plugin);
    assert_eq!(tool.availability, ToolAvailability::SetupNeeded);
    Ok(())
}

fn runtime_declared_plugin_source(state: ExecutableSourceState) -> LocalExecutableSourceSnapshot {
    let runtime_state = if state == ExecutableSourceState::CatalogVisible {
        RuntimeResolutionState::Ready
    } else {
        RuntimeResolutionState::SetupNeeded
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
        input_schema_version: "local_executable.input.v1".to_owned(),
        output_contract_version: "local_executable.output.v1".to_owned(),
        permission_level: ToolPermissionLevel::Execute,
        toolset: "plugin.local".to_owned(),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval_hint: true,
        max_result_bytes: Some(8192),
        timeout_ms: 3_000,
        default_compaction_rule: "local_executable_summary".to_owned(),
        concurrency_safe: true,
        required_env_names: Vec::new(),
        required_config_keys: Vec::new(),
        trust_policy_ref: Some("trust.plugin.runtime.echo".to_owned()),
        state,
        reason_code: if state == ExecutableSourceState::CatalogVisible {
            ExecutableSourceReasonCode::CatalogVisible
        } else {
            ExecutableSourceReasonCode::RuntimeSetupNeeded
        },
        redaction_marker: "[REDACTED:plugin.runtime.echo]".to_owned(),
        runtime_resolution: Some(RuntimeResolutionEvidence {
            runtime_kind: ManagedRuntimeKind::Node,
            required_version: "22.x".to_owned(),
            resolved_version: None,
            source: RuntimeResolutionSource::Unresolved,
            state: runtime_state,
            path_label: None,
            cache_key: None,
            checksum_state: None,
            download_source_label: None,
            reason_code: ManagedRuntimeReasonCode::SetupNeeded,
            operator_hint: Some("Run explicit managed runtime bootstrap.".to_owned()),
            side_effects: RuntimeSideEffectMode::None,
        }),
    };

    LocalExecutableSourceSnapshot {
        source_kind: ExecutableSourceKind::PluginLocal,
        source_id: "plugin.runtime.echo".to_owned(),
        source_version: "0.1.0".to_owned(),
        display_name: "Runtime plugin".to_owned(),
        enabled: true,
        state,
        reason_code: manifest.reason_code,
        trust_policy_ref: Some("trust.plugin.runtime.echo".to_owned()),
        required_sandbox_capabilities: vec!["local_process".to_owned()],
        requires_approval_count: 1,
        tool_count: 1,
        tools: vec![manifest],
        next_action: None,
    }
}
