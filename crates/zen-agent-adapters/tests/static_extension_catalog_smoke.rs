use anyhow::Result;
use zen_agent_adapters::StaticExtensionCatalog;
use zen_agent_domain::{SkillPackageFormat, SkillPackageScanVerdict, SkillPackageSourceKind};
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
