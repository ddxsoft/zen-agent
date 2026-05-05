use anyhow::Result;
use zen_agent_adapters::StaticCompatibilityCatalog;
use zen_agent_ports::CompatibilityCatalogPort;

#[tokio::test]
async fn p5_m4_static_catalog_exposes_retired_replaced_and_supported_entries() -> Result<()> {
    let catalog = StaticCompatibilityCatalog::for_p5_m4();
    let entries = catalog.list_entries().await?;

    assert!(entries
        .iter()
        .any(|entry| entry.entry_id == "tool.echo_alias" && entry.status.as_str() == "RETIRED"));
    assert!(entries.iter().any(|entry| {
        entry.entry_id == "tool.legacy.echo" && entry.status.as_str() == "RETAINED_COMPAT"
    }));
    assert!(entries
        .iter()
        .any(|entry| entry.entry_id == "module.tui_gateway"));
    Ok(())
}
