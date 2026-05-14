use anyhow::Result;
use zen_agent_adapters::StaticToolRegistry;
use zen_agent_ports::{ToolRegistryPort, ToolSpecQuery};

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
            "native.shell.run",
            "legacy.echo",
        ]
    );
    assert_eq!(tools[0].execution_mode.as_str(), "NATIVE");
    assert_eq!(tools[4].execution_mode.as_str(), "LEGACY_COMPAT");

    let fs_read = registry.get_tool("native.fs.read").await?.expect("fs read");
    assert!(fs_read.input_schema.requires_field("path"));

    let fs_write = registry
        .get_tool("native.fs.write")
        .await?
        .expect("fs write");
    assert!(fs_write.input_schema.requires_field("path"));
    assert!(fs_write.input_schema.requires_field("content"));

    let shell = registry
        .get_tool("native.shell.run")
        .await?
        .expect("shell run");
    assert!(shell.input_schema.requires_field("command"));
    Ok(())
}

#[tokio::test]
async fn static_registry_no_longer_resolves_retired_echo_alias() -> Result<()> {
    let registry = StaticToolRegistry::for_p4_m3();
    let alias = registry.get_tool("echo").await?;

    assert!(alias.is_none());
    Ok(())
}
