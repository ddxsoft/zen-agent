use zen_agent_domain::{SkillContextBlock, SkillPackageDescriptor};
use zen_agent_ports::ExtensionCatalogPort;

const MAX_SKILL_INDEX_ENTRIES: usize = 16;
const MAX_SKILL_INDEX_DESCRIPTION_CHARS: usize = 160;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkillIndexEntry {
    pub name: String,
    pub description: String,
    pub source: String,
    pub category: String,
    pub scan_verdict: String,
    pub readiness_state: String,
    pub is_attachable: bool,
}

pub(crate) fn render_skill_context(blocks: &[SkillContextBlock]) -> String {
    if blocks.is_empty() {
        return String::new();
    }

    let mut rendered = String::from("\n\nLoaded skill blocks:\n");
    for block in blocks {
        rendered.push_str(&format!("- {}: {}\n", block.title, block.content));
    }
    rendered
}

pub(crate) fn render_available_skill_index(entries: &[SkillIndexEntry]) -> String {
    if entries.is_empty() {
        return String::new();
    }

    let mut rendered = String::from("\n\nAvailable local skills:\n");
    for entry in entries.iter().take(MAX_SKILL_INDEX_ENTRIES) {
        rendered.push_str(&format!(
            "- {} [source={} category={} scan={} readiness={} attachable={}]: {}\n",
            entry.name,
            entry.source,
            entry.category,
            entry.scan_verdict,
            entry.readiness_state,
            entry.is_attachable,
            truncate_description(&entry.description)
        ));
    }
    rendered
}

pub(crate) fn build_skill_index_entries(
    packages: Vec<SkillPackageDescriptor>,
) -> Vec<SkillIndexEntry> {
    let mut entries: Vec<SkillIndexEntry> = packages
        .into_iter()
        .map(|package| {
            let readiness_state = if package.readiness.required_environment_variables.is_empty()
                && package.readiness.required_config_keys.is_empty()
            {
                "ready"
            } else {
                "setup_required"
            };
            SkillIndexEntry {
                name: package.metadata.name,
                description: package.metadata.description,
                source: package.source.root_label,
                category: package.metadata.category,
                scan_verdict: format!("{:?}", package.scan.verdict),
                readiness_state: readiness_state.to_owned(),
                is_attachable: package.is_attachable,
            }
        })
        .collect();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    entries.truncate(MAX_SKILL_INDEX_ENTRIES);
    entries
}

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

fn truncate_description(description: &str) -> String {
    let mut chars = description.chars();
    let truncated: String = chars
        .by_ref()
        .take(MAX_SKILL_INDEX_DESCRIPTION_CHARS)
        .collect();
    if chars.next().is_some() {
        format!("{truncated}...")
    } else {
        truncated
    }
}
