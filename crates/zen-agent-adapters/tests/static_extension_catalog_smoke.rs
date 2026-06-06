use anyhow::Result;
use zen_agent_adapters::StaticExtensionCatalog;
use zen_agent_domain::{
    ManagedRuntimeKind, RemoteCatalogEntryKind, RemoteCatalogEntryState,
    RemoteRegistrySourceConfig, RemoteRegistryTransport, SkillPackageFormat,
    SkillPackageScanVerdict, SkillPackageSourceKind,
};
use zen_agent_ports::ExtensionCatalogPort;

#[tokio::test]
async fn p5_m1_static_catalog_exposes_loopback_gateway_plugin_and_skills() -> Result<()> {
    let catalog = StaticExtensionCatalog::for_p5_m1();

    assert_eq!(catalog.list_gateways().await?[0].name, "gateway.loopback");
    assert_eq!(
        catalog.list_plugins().await?[0].name,
        "plugin.control-plane-observer"
    );
    assert_eq!(catalog.list_skills().await?[0].name, "skill.safe-execution");
    Ok(())
}

#[tokio::test]
async fn static_catalog_exposes_builtin_skills_as_v054_m1_packages() -> Result<()> {
    let catalog = StaticExtensionCatalog::for_p5_m1();
    let packages = catalog.list_skill_packages().await?;
    let package = packages
        .iter()
        .find(|package| package.metadata.name == "skill.safe-execution")
        .expect("safe execution package");

    assert_eq!(package.source.kind, SkillPackageSourceKind::Static);
    assert_eq!(package.format, SkillPackageFormat::StaticCompatibility);
    assert_eq!(package.scan.verdict, SkillPackageScanVerdict::Allow);
    assert!(package.is_attachable);
    assert!(package.linked_files.is_empty());
    assert_eq!(package.context_blocks[0].title, "skill.safe-execution");
    assert!(catalog
        .get_skill_package("skill.workspace-research")
        .await?
        .is_some());
    Ok(())
}

#[tokio::test]
async fn static_catalog_exposes_v066_m2_local_plugin_executable_source() -> Result<()> {
    let catalog = StaticExtensionCatalog::for_v0_6_6_m2_local_plugin_executable();

    let sources = catalog.list_local_executable_sources().await?;

    assert_eq!(sources.len(), 1);
    let source = &sources[0];
    assert_eq!(source.source_kind.as_str(), "plugin.local");
    assert_eq!(source.source_id, "plugin.local.echo");
    assert_eq!(source.source_version, "0.1.0");
    assert_eq!(source.display_name, "Echo Plugin");
    assert!(source.enabled);
    assert_eq!(source.state.as_str(), "catalog_visible");
    assert_eq!(
        source.reason_code.as_str(),
        "executable_source.catalog.visible"
    );
    assert_eq!(
        source.trust_policy_ref.as_deref(),
        Some("trust.plugin.local.echo")
    );
    assert_eq!(source.required_sandbox_capabilities, vec!["local_process"]);
    assert_eq!(source.requires_approval_count, 1);
    assert_eq!(source.tool_count, 1);
    assert_eq!(source.next_action, None);

    let tool = &source.tools[0];
    assert_eq!(tool.normalized_tool_name, "plugin.echo.run");
    assert_eq!(tool.source.as_str(), "plugin");
    assert_eq!(tool.permission_level.as_str(), "execute");
    assert_eq!(tool.toolset, "plugin.local");
    assert_eq!(tool.required_sandbox_capabilities, vec!["local_process"]);
    assert!(tool.requires_approval_hint);
    assert_eq!(tool.max_result_bytes, Some(8192));
    assert_eq!(tool.timeout_ms, 3_000);
    assert_eq!(tool.required_env_names, vec!["ECHO_TOKEN"]);
    assert_eq!(tool.required_config_keys, vec!["echo.endpoint"]);
    assert_eq!(tool.redaction_marker, "[REDACTED:plugin.local.echo]");
    Ok(())
}

#[tokio::test]
async fn static_catalog_lists_remote_registry_fixture_sources() -> Result<()> {
    let catalog = StaticExtensionCatalog::for_v0_7_2_m2_remote_registry_fixture(
        "file://tmp/registry-index.json",
    )?;
    let sources = catalog.list_remote_registry_sources().await?;

    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].registry_id, "registry.docs");
    assert_eq!(sources[0].transport.as_str(), "file");
    assert_eq!(sources[0].allowed_publishers, vec!["docs-team"]);
    Ok(())
}

#[tokio::test]
async fn local_plugin_manifest_projects_to_redaction_safe_tool_spec() -> Result<()> {
    let catalog = StaticExtensionCatalog::for_v0_6_6_m2_local_plugin_executable();
    let source = catalog.list_local_executable_sources().await?.remove(0);

    let tool =
        zen_agent_adapters::local_plugin_executable_tool_spec_from_manifest(&source.tools[0]);

    assert_eq!(tool.name, "plugin.echo.run");
    assert_eq!(tool.description, "Echo Plugin Run");
    assert_eq!(tool.backend.as_str(), "local_plugin_executable");
    assert_eq!(tool.source.as_str(), "plugin");
    assert_eq!(tool.category.as_str(), "integration");
    assert_eq!(tool.scope.as_str(), "model_visible");
    assert_eq!(tool.permission_level.as_str(), "execute");
    assert_eq!(tool.toolset, "plugin.local");
    assert_eq!(tool.required_sandbox_capabilities, vec!["local_process"]);
    assert!(tool.requires_approval_hint);
    assert_eq!(tool.max_result_bytes, Some(8192));
    assert_eq!(tool.default_compaction_rule, "executable_text_summary");
    assert!(!tool.concurrency_safe);
    assert_eq!(tool.availability.as_str(), "available");
    assert!(!format!("{tool:?}").contains("SECRET_VALUE"));
    Ok(())
}

#[tokio::test]
async fn runtime_declared_plugin_executable_manifest_carries_runtime_metadata() -> Result<()> {
    let catalog = StaticExtensionCatalog::for_v0_7_9_m1_runtime_declared_plugin_executable();
    let sources = catalog.list_local_executable_sources().await?;

    assert_eq!(sources.len(), 1);
    let source = &sources[0];
    assert_eq!(source.source_kind.as_str(), "plugin.local");
    assert_eq!(source.source_id, "plugin.runtime.echo");
    assert_eq!(source.state.as_str(), "catalog_visible");

    let tool = &source.tools[0];
    assert_eq!(tool.normalized_tool_name, "plugin.runtime.echo.run");
    assert_eq!(tool.source.as_str(), "plugin");
    assert_eq!(tool.entrypoint.command, "");
    assert_eq!(tool.entrypoint.runtime_kind, Some(ManagedRuntimeKind::Node));
    assert_eq!(
        tool.entrypoint.script_entrypoint.as_deref(),
        Some("bin/echo.js")
    );
    assert_eq!(tool.entrypoint.resolved_runtime_executable_path, None);
    assert_eq!(tool.entrypoint.args, vec!["--json"]);
    assert!(tool.runtime_resolution.is_none());

    let command_only = StaticExtensionCatalog::for_v0_6_6_m2_local_plugin_executable()
        .list_local_executable_sources()
        .await?
        .remove(0)
        .tools
        .remove(0);
    assert_eq!(command_only.entrypoint.command, "echo-plugin");
    assert_eq!(command_only.entrypoint.runtime_kind, None);
    assert_eq!(command_only.entrypoint.script_entrypoint, None);
    Ok(())
}

#[test]
fn remote_registry_manifest_normalization_accepts_valid_entry() -> Result<()> {
    use zen_agent_adapters::normalize_remote_registry_index;

    let source = remote_registry_source_config()?;
    let normalized = normalize_remote_registry_index(
        &source,
        br#"{
          "entries": [{
            "entry_id": "skill.docs-search",
            "kind": "skill_package",
            "name": "Docs Search",
            "summary": "Search documentation.",
            "publisher": "docs-team",
            "version": "1.0.0",
            "digest_algorithm": "sha256",
            "digest": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "license": "MIT",
            "capability_declarations": ["prompt_context"],
            "required_credentials": ["credential.registry.docs"],
            "required_transports": ["http"]
          }]
        }"#,
    )?;

    assert_eq!(normalized.entries.len(), 1);
    assert_eq!(normalized.entries[0].entry_id, "skill.docs-search");
    assert_eq!(
        normalized.entries[0].state,
        RemoteCatalogEntryState::ReviewRequired
    );
    assert_eq!(
        normalized.entries[0].reason_code,
        "remote_registry.entry.review_required"
    );
    Ok(())
}

#[test]
fn remote_registry_manifest_normalization_blocks_policy_violations() -> Result<()> {
    use zen_agent_adapters::normalize_remote_registry_index;

    let source = remote_registry_source_config()?;
    let normalized = normalize_remote_registry_index(
        &source,
        br#"{
          "entries": [{
            "entry_id": "plugin.unsafe",
            "kind": "plugin_executable",
            "name": "Unsafe Plugin",
            "summary": "Should stay blocked.",
            "publisher": "unknown-team",
            "version": "1.0.0",
            "digest_algorithm": "sha512",
            "digest": "bad",
            "license": "Proprietary",
            "capability_declarations": ["local_process"],
            "required_credentials": ["sk-live-secret"],
            "required_transports": ["http"]
          }]
        }"#,
    )?;

    assert_eq!(normalized.blocked_entry_count, 1);
    assert_eq!(normalized.entries[0].state.as_str(), "blocked");
    assert!(
        matches!(
            normalized.entries[0].reason_code.as_str(),
            "remote_registry.entry.kind.unsupported"
                | "remote_registry.entry.publisher.blocked"
                | "remote_registry.entry.license.blocked"
                | "remote_registry.entry.digest.invalid"
        ),
        "unexpected reason: {}",
        normalized.entries[0].reason_code
    );
    assert!(!serde_json::to_string(&normalized)?.contains("sk-live-secret"));
    Ok(())
}

#[tokio::test]
async fn remote_registry_http_refresh_enforces_tls_for_public_http() -> Result<()> {
    let source = RemoteRegistrySourceConfig::new(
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

    assert!(source.unwrap_err().to_string().contains("TLS"));
    Ok(())
}

#[tokio::test]
async fn remote_registry_http_refresh_records_fetch_failure_without_secret_leak() -> Result<()> {
    use zen_agent_adapters::HttpRemoteRegistryCatalog;
    use zen_agent_ports::{RemoteRegistryCatalogPort, RemoteRegistryRefreshRequest};

    let source = remote_registry_source_config()?;
    let outcome = HttpRemoteRegistryCatalog::default()
        .refresh_registry_catalog(RemoteRegistryRefreshRequest { source })
        .await?;

    assert!(matches!(
        outcome.evidence.reason_code.as_str(),
        "remote_registry.fetch.failed" | "remote_registry.fetch.timeout"
    ));
    assert!(!serde_json::to_string(&outcome.evidence)?.contains("sk-live-secret"));
    Ok(())
}

fn remote_registry_source_config() -> Result<RemoteRegistrySourceConfig> {
    RemoteRegistrySourceConfig::new(
        "registry.docs",
        "Docs Registry",
        true,
        RemoteRegistryTransport::Http,
        "https://registry.example.test/index.json",
        Some("trust.registry.docs".to_owned()),
        Some("credential.registry.docs".to_owned()),
        vec!["docs-team".to_owned()],
        vec![RemoteCatalogEntryKind::SkillPackage],
        vec!["MIT".to_owned()],
        "sha256",
        512 * 1024,
        10,
        3600,
        true,
        false,
    )
}
