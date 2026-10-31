use anyhow::Result;
use zen_agent_adapters::StaticSandboxProfileCatalog;
use zen_agent_domain::SandboxCapability;
use zen_agent_ports::SandboxProfileCatalogPort;

#[tokio::test]
async fn p4_m4_sandbox_catalog_exposes_workspace_profiles() -> Result<()> {
    let catalog = StaticSandboxProfileCatalog::for_p4_m4();
    let profile = catalog.get_sandbox_profile("NO_EXTERNAL_ACCESS").await?;
    let read = catalog.get_sandbox_profile("WORKSPACE_READ").await?;
    let write = catalog.get_sandbox_profile("WORKSPACE_WRITE").await?;
    let shell = catalog.get_sandbox_profile("WORKSPACE_SHELL").await?;

    assert!(!profile.allows(SandboxCapability::Network));
    assert!(!profile.allows(SandboxCapability::FilesystemRead));
    assert!(!profile.allows(SandboxCapability::FilesystemWrite));
    assert!(!profile.allows(SandboxCapability::Shell));
    assert!(read.allows(SandboxCapability::FilesystemRead));
    assert!(!read.allows(SandboxCapability::FilesystemWrite));
    assert!(!read.allows(SandboxCapability::Shell));
    assert!(!read.allows(SandboxCapability::Network));
    assert!(write.allows(SandboxCapability::FilesystemRead));
    assert!(write.allows(SandboxCapability::FilesystemWrite));
    assert!(!write.allows(SandboxCapability::Shell));
    assert!(!write.allows(SandboxCapability::Network));
    assert!(shell.allows(SandboxCapability::FilesystemRead));
    assert!(shell.allows(SandboxCapability::FilesystemWrite));
    assert!(shell.allows(SandboxCapability::Shell));
    assert!(!shell.allows(SandboxCapability::Network));
    Ok(())
}

#[tokio::test]
async fn configured_knowledge_declares_read_and_network_but_no_write_or_process() -> Result<()> {
    let profile = StaticSandboxProfileCatalog::for_p4_m4()
        .get_sandbox_profile("KNOWLEDGE_CONFIGURED")
        .await?;
    assert_eq!(
        profile,
        zen_agent_domain::SandboxProfile::knowledge_configured()
    );
    assert!(profile.allows(SandboxCapability::Network));
    assert!(profile.allows(SandboxCapability::FilesystemRead));
    assert!(!profile.allows(SandboxCapability::FilesystemWrite));
    assert!(!profile.allows(SandboxCapability::LocalProcess));
    assert!(!zen_agent_domain::SandboxProfile::filesystem_read().allows(SandboxCapability::Network));
    Ok(())
}
