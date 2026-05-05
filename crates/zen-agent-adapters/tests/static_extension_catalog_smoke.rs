use anyhow::Result;
use zen_agent_adapters::StaticExtensionCatalog;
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
