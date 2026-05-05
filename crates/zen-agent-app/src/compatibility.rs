use anyhow::Result;
use zen_agent_ports::CompatibilityCatalogPort;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatibilityMatrixSnapshot {
    pub entries: Vec<CompatibilityEntrySnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatibilityEntrySnapshot {
    pub entry_id: String,
    pub legacy_surface: String,
    pub replacement_surface: String,
    pub status: String,
    pub operator_action: String,
    pub evidence_ref: String,
}

#[derive(Debug, Clone)]
pub struct CompatibilityAppService<C> {
    catalog: C,
}

impl<C> CompatibilityAppService<C>
where
    C: CompatibilityCatalogPort,
{
    pub fn new(catalog: C) -> Self {
        Self { catalog }
    }

    pub async fn list_compatibility(&self) -> Result<CompatibilityMatrixSnapshot> {
        let entries = self.catalog.list_entries().await?;
        Ok(CompatibilityMatrixSnapshot {
            entries: entries
                .into_iter()
                .map(|entry| CompatibilityEntrySnapshot {
                    entry_id: entry.entry_id,
                    legacy_surface: entry.legacy_surface,
                    replacement_surface: entry.replacement_surface,
                    status: entry.status.as_str().to_owned(),
                    operator_action: entry.operator_action,
                    evidence_ref: entry.evidence_ref,
                })
                .collect(),
        })
    }
}
