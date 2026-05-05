use anyhow::Result;
use zen_agent_adapters::StaticSandboxProfileCatalog;
use zen_agent_domain::SandboxCapability;
use zen_agent_ports::SandboxProfileCatalogPort;

#[tokio::test]
async fn p4_m4_sandbox_catalog_exposes_no_external_access_only() -> Result<()> {
    let catalog = StaticSandboxProfileCatalog::for_p4_m4();
    let profile = catalog.get_sandbox_profile("NO_EXTERNAL_ACCESS").await?;

    assert!(!profile.allows(SandboxCapability::Network));
    assert!(!profile.allows(SandboxCapability::FilesystemRead));
    assert!(!profile.allows(SandboxCapability::FilesystemWrite));
    assert!(!profile.allows(SandboxCapability::Shell));
    Ok(())
}
