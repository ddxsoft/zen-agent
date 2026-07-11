use zen_agent_ports::ExtensionCatalogPort;

pub(crate) use crate::extensions::skill_prompt_renderer::{
    build_skill_index_entries, render_available_skill_index, render_skill_context, SkillIndexEntry,
};

pub(crate) async fn load_skill_index_entries<K>(extension_catalog: &K) -> Vec<SkillIndexEntry>
where
    K: ExtensionCatalogPort + ?Sized,
{
    extension_catalog
        .list_skill_packages()
        .await
        .map(build_skill_index_entries)
        .unwrap_or_default()
}
