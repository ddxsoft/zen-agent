use anyhow::{anyhow, Result};
use zen_agent_domain::SkillRegistryEntry;

pub(crate) fn ensure_skill_entry_can_activate(entry: &SkillRegistryEntry) -> Result<()> {
    if entry.state == zen_agent_domain::SkillRegistryEntryState::Retired {
        return Err(anyhow!(
            "retired skill registry entry cannot activate new versions"
        ));
    }
    Ok(())
}
