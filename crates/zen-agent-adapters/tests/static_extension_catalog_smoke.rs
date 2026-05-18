use anyhow::Result;
use zen_agent_adapters::StaticExtensionCatalog;
use zen_agent_domain::{
    SkillPackageFormat, SkillPackageScanVerdict, SkillPackageSourceKind,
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
