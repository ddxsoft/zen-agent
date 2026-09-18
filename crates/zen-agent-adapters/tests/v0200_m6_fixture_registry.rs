use anyhow::Result;
use zen_agent_adapters::StaticToolRegistry;
use zen_agent_ports::ToolRegistryPort;

#[tokio::test]
async fn fixture_tool_is_visible_only_in_explicit_fixture_registry() -> Result<()> {
    let default = StaticToolRegistry::for_v0_17_m2_with_skill_discovery(false);
    assert!(default
        .get_tool("constrained.snapshot.test")
        .await?
        .is_none());

    let mut fixture = default
        .get_tool("native.shell.run")
        .await?
        .expect("known native fixture source");
    fixture.name = "constrained.snapshot.test".to_owned();
    let isolated =
        StaticToolRegistry::for_v0_17_m2_with_skill_discovery_and_fixture(false, fixture.clone());
    assert_eq!(isolated.get_tool(&fixture.name).await?, Some(fixture));
    assert!(default
        .get_tool("constrained.snapshot.test")
        .await?
        .is_none());
    Ok(())
}
