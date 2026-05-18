use zen_agent_domain::{SkillCandidate, SkillRegistryEntry, SkillVersion};

use crate::learning::snapshot::{SkillRegistryEntrySnapshot, SkillVersionSnapshot};

pub(crate) fn build_skill_registry_entry_snapshot(
    entry: SkillRegistryEntry,
    versions: Vec<SkillVersion>,
) -> SkillRegistryEntrySnapshot {
    SkillRegistryEntrySnapshot {
        skill_registry_entry_id: entry.skill_registry_entry_id.0.to_string(),
        stable_name: entry.stable_name,
        display_name: entry.display_name,
        description: entry.description,
        state: entry.state.as_str().to_owned(),
        active_version_id: entry.active_version_id.map(|id| id.0.to_string()),
        source_candidate_id: entry.source_candidate_id.map(|id| id.0.to_string()),
        versions: versions
            .into_iter()
            .map(build_skill_version_snapshot)
            .collect(),
    }
}

pub(crate) fn build_skill_version_snapshot(version: SkillVersion) -> SkillVersionSnapshot {
    SkillVersionSnapshot {
        skill_version_id: version.skill_version_id.0.to_string(),
        version: version.version,
        rollout_state: version.rollout_state.as_str().to_owned(),
        source_candidate_id: version.source_candidate_id.map(|id| id.0.to_string()),
        content_hash: version.content_hash,
        context_titles: version
            .context_blocks
            .into_iter()
            .map(|block| block.title)
            .collect(),
        usage_count: version.effectiveness.usage_count,
        successful_usage_count: version.effectiveness.successful_usage_count,
        failed_usage_count: version.effectiveness.failed_usage_count,
        operator_correction_count: version.effectiveness.operator_correction_count,
        latest_outcome: version.effectiveness.latest_outcome,
    }
}

pub(crate) fn derive_skill_registry_stable_name(candidate: &SkillCandidate) -> String {
    let source = candidate
        .dedupe_key
        .strip_prefix("skill-candidate:")
        .unwrap_or(candidate.dedupe_key.as_str());
    format!("skill.lifecycle.{}", source.replace(':', "."))
}

pub(crate) fn derive_skill_version_content_hash(candidate: &SkillCandidate, version: u32) -> String {
    format!(
        "candidate:{}:v{}:{}",
        candidate.skill_candidate_id.0,
        version,
        candidate.proposed_blocks.len()
    )
}
