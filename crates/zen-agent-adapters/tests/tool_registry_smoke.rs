use anyhow::Result;
use zen_agent_adapters::StaticToolRegistry;
use zen_agent_ports::{ToolRegistryPort, ToolSpecQuery};

#[tokio::test]
async fn static_registry_lists_canonical_p4_m3_tools() -> Result<()> {
    let registry = StaticToolRegistry::for_p4_m3();
    let tools = registry.list_tools(ToolSpecQuery::all()).await?;

    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0].name, "native.echo");
    assert_eq!(tools[0].execution_mode.as_str(), "NATIVE");
    assert_eq!(tools[1].name, "legacy.echo");
    assert_eq!(tools[1].execution_mode.as_str(), "LEGACY_COMPAT");
    Ok(())
}

#[tokio::test]
async fn static_registry_resolves_legacy_echo_alias_without_listing_it() -> Result<()> {
    let registry = StaticToolRegistry::for_p4_m3();
    let alias = registry
        .get_tool("echo")
        .await?
        .expect("legacy alias should resolve");
    let listed = registry.list_tools(ToolSpecQuery::all()).await?;

    assert_eq!(alias.name, "legacy.echo");
    assert!(!listed.iter().any(|tool| tool.name == "echo"));
    Ok(())
}
