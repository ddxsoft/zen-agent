use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SkillCandidateId, SkillContextBlock};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SkillRegistryEntryId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SkillVersionId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillRegistryEntryState {
    Active,
    Disabled,
    Retired,
}

impl SkillRegistryEntryState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Disabled => "DISABLED",
            Self::Retired => "RETIRED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillVersionRolloutState {
    Inactive,
    Active,
    RolledBack,
}

impl SkillVersionRolloutState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inactive => "INACTIVE",
            Self::Active => "ACTIVE",
            Self::RolledBack => "ROLLED_BACK",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillLifecycleReadinessReasonCode {
    Ready,
    NoActiveVersions,
    RollbackAvailable,
    ReviewNeeded,
}

impl SkillLifecycleReadinessReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "skill.lifecycle.ready",
            Self::NoActiveVersions => "skill.lifecycle.no_active_versions",
            Self::RollbackAvailable => "skill.lifecycle.rollback_available",
            Self::ReviewNeeded => "skill.lifecycle.review_needed",
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillVersionEffectiveness {
    pub usage_count: u64,
    pub successful_usage_count: u64,
    pub failed_usage_count: u64,
    pub operator_correction_count: u64,
    pub latest_outcome: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillFilesystemProvenanceKind {
    ImportedPackage,
    ExportedPackage,
}

impl SkillFilesystemProvenanceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ImportedPackage => "IMPORTED_PACKAGE",
            Self::ExportedPackage => "EXPORTED_PACKAGE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillFilesystemProvenance {
    pub kind: SkillFilesystemProvenanceKind,
    pub package_name: String,
    pub package_version: String,
    pub source_package_path: Option<String>,
    pub exported_package_path: Option<String>,
    pub content_hash: String,
    pub operator_note: String,
    pub recorded_at: OffsetDateTime,
}

impl SkillFilesystemProvenance {
    pub fn validate(&self) -> Result<()> {
        if self.package_name.trim().is_empty() {
            return Err(anyhow!(
                "skill filesystem provenance package_name must not be empty"
            ));
        }
        if self.content_hash.trim().is_empty() {
            return Err(anyhow!(
                "skill filesystem provenance content_hash must not be empty"
            ));
        }
        if self.operator_note.trim().is_empty() {
            return Err(anyhow!(
                "skill filesystem provenance operator_note must not be empty"
            ));
        }
        match self.kind {
            SkillFilesystemProvenanceKind::ImportedPackage => {
                if self
                    .source_package_path
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .is_empty()
                {
                    return Err(anyhow!(
                        "imported skill filesystem provenance requires source_package_path"
                    ));
                }
            }
            SkillFilesystemProvenanceKind::ExportedPackage => {
                if self
                    .exported_package_path
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .is_empty()
                {
                    return Err(anyhow!(
                        "exported skill filesystem provenance requires exported_package_path"
                    ));
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillRegistryEntry {
    pub skill_registry_entry_id: SkillRegistryEntryId,
    pub stable_name: String,
    pub display_name: String,
    pub description: String,
    pub state: SkillRegistryEntryState,
    pub active_version_id: Option<SkillVersionId>,
    pub source_candidate_id: Option<SkillCandidateId>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl SkillRegistryEntry {
    pub fn validate(&self) -> Result<()> {
        if self.stable_name.trim().is_empty() {
            return Err(anyhow!(
                "skill registry entry stable_name must not be empty"
            ));
        }
        if self.display_name.trim().is_empty() {
            return Err(anyhow!(
                "skill registry entry display_name must not be empty"
            ));
        }
        if self.description.trim().is_empty() {
            return Err(anyhow!(
                "skill registry entry description must not be empty"
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillVersion {
    pub skill_version_id: SkillVersionId,
    pub skill_registry_entry_id: SkillRegistryEntryId,
    pub version: u32,
    pub source_candidate_id: Option<SkillCandidateId>,
    pub content_hash: String,
    pub context_blocks: Vec<SkillContextBlock>,
    pub rollout_state: SkillVersionRolloutState,
    pub rollback_target_version_id: Option<SkillVersionId>,
    pub operator_note: String,
    pub filesystem_provenance: Option<SkillFilesystemProvenance>,
    pub effectiveness: SkillVersionEffectiveness,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl SkillVersion {
    pub fn validate(&self) -> Result<()> {
        if self.version < 1 {
            return Err(anyhow!("skill version number must be >= 1"));
        }
        if self.content_hash.trim().is_empty() {
            return Err(anyhow!("skill version content_hash must not be empty"));
        }
        if self.context_blocks.is_empty() {
            return Err(anyhow!("skill version context_blocks must not be empty"));
        }
        if self
            .context_blocks
            .iter()
            .any(|block| block.title.trim().is_empty() || block.content.trim().is_empty())
        {
            return Err(anyhow!(
                "skill version context block title/content must not be empty"
            ));
        }
        if self.operator_note.trim().is_empty() {
            return Err(anyhow!("skill version operator_note must not be empty"));
        }
        if let Some(provenance) = &self.filesystem_provenance {
            provenance.validate()?;
        }
        Ok(())
    }
}
