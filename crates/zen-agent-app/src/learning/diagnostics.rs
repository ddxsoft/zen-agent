use anyhow::Result;
use zen_agent_domain::SkillVersion;
use zen_agent_ports::{ExtensionCatalogPort, SkillRegistryStorePort};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ActiveSkillFilesystemDiagnostics {
    pub content_hash: Option<String>,
    pub filesystem_provenance_kind: Option<String>,
    pub filesystem_package_name: Option<String>,
    pub filesystem_package_path: Option<String>,
    pub exported_package_path: Option<String>,
}

pub(crate) async fn collect_active_skill_filesystem_diagnostics<R, K>(
    active_skill_versions: &[SkillVersion],
    skill_registry_store: &R,
    extension_catalog: &K,
) -> Result<ActiveSkillFilesystemDiagnostics>
where
    R: SkillRegistryStorePort + ?Sized,
    K: ExtensionCatalogPort + ?Sized,
{
    let Some(version) = active_skill_versions
        .iter()
        .max_by_key(|version| version.created_at)
    else {
        return Ok(ActiveSkillFilesystemDiagnostics::default());
    };
    let provenance = version.filesystem_provenance.as_ref();
    let entry = skill_registry_store
        .get_skill_registry_entry(&version.skill_registry_entry_id)
        .await?;
    let exported_package_path = match entry {
        Some(entry) => extension_catalog
            .list_skill_packages()
            .await?
            .into_iter()
            .find(|package| {
                package.metadata.name == entry.stable_name
                    && package.metadata.category == "lifecycle-export"
            })
            .and_then(|package| package.source.relative_package_path),
        None => None,
    };

    Ok(ActiveSkillFilesystemDiagnostics {
        content_hash: Some(version.content_hash.clone()),
        filesystem_provenance_kind: provenance
            .map(|provenance| provenance.kind.as_str().to_owned()),
        filesystem_package_name: provenance.map(|provenance| provenance.package_name.clone()),
        filesystem_package_path: provenance.and_then(|provenance| {
            provenance
                .source_package_path
                .clone()
                .or_else(|| provenance.exported_package_path.clone())
        }),
        exported_package_path,
    })
}
