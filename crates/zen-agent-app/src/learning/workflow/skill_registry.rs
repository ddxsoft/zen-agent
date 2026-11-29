use std::collections::BTreeSet;

use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    SkillCandidate, SkillContextBlock, SkillFilesystemProvenance, SkillFilesystemProvenanceKind,
    SkillLifecycleReadinessReasonCode, SkillPackageDescriptor, SkillRegistryEntry,
    SkillRegistryEntryId, SkillVersion, SkillVersionEffectiveness, SkillVersionId,
    SkillVersionRolloutState,
};

use crate::learning::snapshot::{
    SkillCandidateSnapshot, SkillLifecycleReadinessEntrySnapshot, SkillLifecycleReadinessSnapshot,
    SkillRegistryEntrySnapshot, SkillVersionSnapshot,
};

pub(crate) fn ensure_skill_entry_can_activate(entry: &SkillRegistryEntry) -> anyhow::Result<()> {
    if entry.state == zen_agent_domain::SkillRegistryEntryState::Retired {
        return Err(anyhow::anyhow!(
            "retired skill registry entry cannot activate new versions"
        ));
    }
    Ok(())
}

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
    let filesystem_provenance = version.filesystem_provenance;
    let (
        filesystem_provenance_kind,
        filesystem_package_name,
        filesystem_package_version,
        filesystem_package_path,
        filesystem_operator_note,
    ) = filesystem_provenance
        .map(|provenance| {
            (
                Some(provenance.kind.as_str().to_owned()),
                Some(provenance.package_name),
                Some(provenance.package_version),
                provenance
                    .source_package_path
                    .or(provenance.exported_package_path),
                Some(provenance.operator_note),
            )
        })
        .unwrap_or((None, None, None, None, None));

    SkillVersionSnapshot {
        skill_version_id: version.skill_version_id.0.to_string(),
        version: version.version,
        rollout_state: version.rollout_state.as_str().to_owned(),
        source_candidate_id: version.source_candidate_id.map(|id| id.0.to_string()),
        content_hash: version.content_hash,
        filesystem_provenance_kind,
        filesystem_package_name,
        filesystem_package_version,
        filesystem_package_path,
        filesystem_operator_note,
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

pub(crate) fn build_skill_lifecycle_readiness_snapshot_from_snapshots(
    candidates: Vec<SkillCandidateSnapshot>,
    entries: Vec<SkillRegistryEntrySnapshot>,
) -> SkillLifecycleReadinessSnapshot {
    let mut snapshot = SkillLifecycleReadinessSnapshot::default();
    let mut reason_codes = BTreeSet::new();
    let mut latest_evidence = None;

    for candidate in candidates {
        match candidate.state.as_str() {
            "PROPOSED" => snapshot.candidate_proposed_count += 1,
            "NEEDS_REVIEW" => snapshot.candidate_needs_review_count += 1,
            "ACCEPTED" => snapshot.candidate_accepted_count += 1,
            "REJECTED" => snapshot.candidate_rejected_count += 1,
            _ => {}
        }
    }
    if snapshot.candidate_needs_review_count > 0 {
        reason_codes.insert(
            SkillLifecycleReadinessReasonCode::ReviewNeeded
                .as_str()
                .to_owned(),
        );
    }

    for entry in entries {
        match entry.state.as_str() {
            "ACTIVE" => snapshot.active_entry_count += 1,
            "DISABLED" => snapshot.disabled_entry_count += 1,
            "RETIRED" => snapshot.retired_entry_count += 1,
            _ => {}
        }

        let active_version_count = entry
            .versions
            .iter()
            .filter(|version| version.rollout_state == "ACTIVE")
            .count() as u32;
        let inactive_version_count = entry
            .versions
            .iter()
            .filter(|version| version.rollout_state == "INACTIVE")
            .count() as u32;
        let rolled_back_version_count = entry
            .versions
            .iter()
            .filter(|version| version.rollout_state == "ROLLED_BACK")
            .count() as u32;
        let filesystem_imported_version_count = entry
            .versions
            .iter()
            .filter(|version| {
                version.filesystem_provenance_kind.as_deref() == Some("IMPORTED_PACKAGE")
            })
            .count() as u32;
        let inactive_imported_filesystem_version_count = entry
            .versions
            .iter()
            .filter(|version| {
                version.rollout_state == "INACTIVE"
                    && version.filesystem_provenance_kind.as_deref() == Some("IMPORTED_PACKAGE")
            })
            .count() as u32;
        let content_hash_present = entry
            .versions
            .iter()
            .any(|version| !version.content_hash.trim().is_empty());
        let latest_filesystem_provenance_kind = entry
            .versions
            .iter()
            .rev()
            .find_map(|version| version.filesystem_provenance_kind.clone());
        let latest_effectiveness_outcome = entry
            .versions
            .iter()
            .rev()
            .find_map(|version| version.latest_outcome.clone());
        let rollback_capable = rolled_back_version_count > 0
            || (entry.active_version_id.is_some()
                && entry.versions.iter().any(|version| {
                    Some(version.skill_version_id.as_str()) != entry.active_version_id.as_deref()
                }));

        snapshot.active_version_count += active_version_count;
        snapshot.inactive_version_count += inactive_version_count;
        snapshot.rolled_back_version_count += rolled_back_version_count;
        snapshot.inactive_imported_filesystem_version_count +=
            inactive_imported_filesystem_version_count;
        if rollback_capable {
            snapshot.rollback_capable_entry_count += 1;
        }
        if content_hash_present {
            snapshot.content_hash_present_count += 1;
        }

        let reason_code = if rollback_capable {
            SkillLifecycleReadinessReasonCode::RollbackAvailable.as_str()
        } else if active_version_count == 0 || entry.active_version_id.is_none() {
            SkillLifecycleReadinessReasonCode::NoActiveVersions.as_str()
        } else {
            SkillLifecycleReadinessReasonCode::Ready.as_str()
        }
        .to_owned();
        reason_codes.insert(reason_code.clone());

        latest_evidence = latest_effectiveness_outcome
            .clone()
            .or(latest_filesystem_provenance_kind.clone())
            .or(latest_evidence);
        snapshot.entries.push(SkillLifecycleReadinessEntrySnapshot {
            skill_registry_entry_id: entry.skill_registry_entry_id,
            stable_name: entry.stable_name,
            state: entry.state,
            active_version_id: entry.active_version_id,
            active_version_count,
            inactive_version_count,
            rolled_back_version_count,
            filesystem_imported_version_count,
            rollback_capable,
            content_hash_present,
            latest_filesystem_provenance_kind,
            latest_effectiveness_outcome,
            reason_code,
        });
    }

    snapshot.reason_codes = reason_codes.into_iter().collect();
    snapshot.latest_evidence = latest_evidence;
    snapshot.evidence_json = serde_json::json!({
        "candidate_counts": {
            "proposed": snapshot.candidate_proposed_count,
            "needs_review": snapshot.candidate_needs_review_count,
            "accepted": snapshot.candidate_accepted_count,
            "rejected": snapshot.candidate_rejected_count,
        },
        "entry_counts": {
            "active": snapshot.active_entry_count,
            "disabled": snapshot.disabled_entry_count,
            "retired": snapshot.retired_entry_count,
        },
        "active_version_count": snapshot.active_version_count,
        "inactive_version_count": snapshot.inactive_version_count,
        "rolled_back_version_count": snapshot.rolled_back_version_count,
        "inactive_imported_filesystem_version_count": snapshot.inactive_imported_filesystem_version_count,
        "rollback_capable_entry_count": snapshot.rollback_capable_entry_count,
        "content_hash_present_count": snapshot.content_hash_present_count,
        "reason_codes": snapshot.reason_codes,
        "entries": snapshot.entries.iter().map(|entry| serde_json::json!({
            "skill_registry_entry_id": entry.skill_registry_entry_id,
            "stable_name": entry.stable_name,
            "state": entry.state,
            "active_version_id": entry.active_version_id,
            "rollback_capable": entry.rollback_capable,
            "content_hash_present": entry.content_hash_present,
            "reason_code": entry.reason_code,
        })).collect::<Vec<_>>(),
        "side_effects": "none",
    })
    .to_string();
    snapshot
}

pub(crate) fn derive_skill_registry_stable_name(candidate: &SkillCandidate) -> String {
    let source = candidate
        .dedupe_key
        .strip_prefix("skill-candidate:")
        .unwrap_or(candidate.dedupe_key.as_str());
    format!("skill.lifecycle.{}", source.replace(':', "."))
}

pub(crate) fn derive_skill_version_content_hash(
    candidate: &SkillCandidate,
    version: u32,
) -> String {
    format!(
        "candidate:{}:v{}:{}",
        candidate.skill_candidate_id.0,
        version,
        candidate.proposed_blocks.len()
    )
}

pub(crate) fn stable_name_for_filesystem_package(package_name: &str) -> String {
    let mut normalized = String::new();
    let mut last_was_separator = false;
    for ch in package_name.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() {
            normalized.push(ch);
            last_was_separator = false;
        } else if !last_was_separator {
            normalized.push('.');
            last_was_separator = true;
        }
    }
    let normalized = normalized.trim_matches('.');
    if normalized.is_empty() {
        "skill.package.unnamed".to_owned()
    } else {
        format!("skill.package.{normalized}")
    }
}

pub(crate) fn content_hash_for_filesystem_package(
    package_name: &str,
    package_version: &str,
    skill_md_body: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(package_name.as_bytes());
    hasher.update(b"\n");
    hasher.update(package_version.as_bytes());
    hasher.update(b"\n");
    hasher.update(skill_md_body.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

pub(crate) fn context_blocks_for_filesystem_package(
    package: &SkillPackageDescriptor,
    body: String,
) -> Vec<SkillContextBlock> {
    vec![SkillContextBlock::new(
        package.metadata.name.clone(),
        body.trim().to_owned(),
    )]
}

pub(crate) fn build_imported_skill_version(
    entry_id: SkillRegistryEntryId,
    package: &SkillPackageDescriptor,
    skill_md_body: String,
    version: u32,
    operator_note: String,
    recorded_at: OffsetDateTime,
) -> SkillVersion {
    let content_hash = content_hash_for_filesystem_package(
        &package.metadata.name,
        &package.metadata.version,
        &skill_md_body,
    );
    SkillVersion {
        skill_version_id: SkillVersionId(Uuid::new_v4()),
        skill_registry_entry_id: entry_id,
        version,
        source_candidate_id: None,
        content_hash: content_hash.clone(),
        context_blocks: context_blocks_for_filesystem_package(package, skill_md_body),
        rollout_state: SkillVersionRolloutState::Inactive,
        rollback_target_version_id: None,
        operator_note: operator_note.clone(),
        filesystem_provenance: Some(SkillFilesystemProvenance {
            kind: SkillFilesystemProvenanceKind::ImportedPackage,
            package_name: package.metadata.name.clone(),
            package_version: package.metadata.version.clone(),
            source_package_path: package.source.relative_package_path.clone(),
            exported_package_path: None,
            content_hash,
            operator_note,
            recorded_at,
        }),
        effectiveness: SkillVersionEffectiveness::default(),
        created_at: recorded_at,
        updated_at: recorded_at,
    }
}

pub(crate) fn skill_md_body_from_package_file(content: &str) -> String {
    let normalized = content.replace("\r\n", "\n");
    let mut lines = normalized.lines();
    if lines.next() != Some("---") {
        return normalized;
    }
    for line in lines.by_ref() {
        if line == "---" {
            return lines.collect::<Vec<_>>().join("\n");
        }
    }
    normalized
}

#[derive(serde::Serialize)]
struct ExportedSkillFrontmatter<'a> {
    name: &'a str,
    description: &'a str,
    version: u32,
    category: &'a str,
    tags: &'a [&'a str],
    platforms: &'a [&'a str],
    requires_toolsets: &'a [&'a str],
    fallback_for_toolsets: &'a [&'a str],
    requires_tools: &'a [&'a str],
    fallback_for_tools: &'a [&'a str],
    required_environment_variables: &'a [&'a str],
    required_config: &'a [&'a str],
    source_registry_entry_id: String,
    source_skill_version_id: String,
    source_content_hash: &'a str,
    operator_note: &'a str,
    generated_at: String,
}

pub(crate) fn render_exported_skill_md(
    entry: &SkillRegistryEntry,
    version: &SkillVersion,
    operator_note: &str,
    generated_at: OffsetDateTime,
) -> String {
    let generated_at = generated_at
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned());
    let frontmatter = ExportedSkillFrontmatter {
        name: &entry.stable_name,
        description: &entry.description,
        version: version.version,
        category: "lifecycle-export",
        tags: &["lifecycle", "exported"],
        platforms: &[],
        requires_toolsets: &[],
        fallback_for_toolsets: &[],
        requires_tools: &[],
        fallback_for_tools: &[],
        required_environment_variables: &[],
        required_config: &[],
        source_registry_entry_id: entry.skill_registry_entry_id.0.to_string(),
        source_skill_version_id: version.skill_version_id.0.to_string(),
        source_content_hash: &version.content_hash,
        operator_note,
        generated_at,
    };
    let yaml = serde_yaml::to_string(&frontmatter).unwrap_or_default();
    let yaml = yaml.trim_start_matches("---\n");
    let mut output = format!("---\n{yaml}---\n\n# {}\n", entry.display_name);
    for block in &version.context_blocks {
        output.push_str("\n## ");
        output.push_str(&block.title);
        output.push_str("\n\n");
        output.push_str(block.content.trim());
        output.push('\n');
    }
    output
}
