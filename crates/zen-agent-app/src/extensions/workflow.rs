use std::collections::BTreeMap;

use zen_agent_domain::{
    SkillLinkedFileDescriptor, SkillPackageDescriptor, SkillPackageRuntimeState,
    SkillPackageStateRecord,
};

use crate::{
    extensions::snapshot::{
        SkillPackageInspectSnapshot, SkillPackageLinkedFileSnapshot, SkillPackageStateSnapshot,
        SkillPackageSummarySnapshot,
    },
    shared::time::format_rfc3339,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SkillPackageEvidenceSnapshot {
    pub kind: Option<String>,
    pub reason_code: Option<String>,
    pub reason: Option<String>,
}

pub(crate) fn state_records_by_skill_name(
    records: Vec<SkillPackageStateRecord>,
) -> BTreeMap<String, SkillPackageStateRecord> {
    records
        .into_iter()
        .map(|record| (record.skill_name.clone(), record))
        .collect()
}

pub(crate) fn default_enabled_state(skill_name: impl Into<String>) -> SkillPackageStateSnapshot {
    SkillPackageStateSnapshot {
        skill_name: skill_name.into(),
        runtime_state: "enabled".to_owned(),
        disabled_reason: None,
        updated_at: None,
    }
}

pub(crate) fn build_skill_package_state_snapshot(
    record: Option<SkillPackageStateRecord>,
    skill_name: impl Into<String>,
) -> SkillPackageStateSnapshot {
    match record {
        Some(record) => SkillPackageStateSnapshot {
            skill_name: record.skill_name,
            runtime_state: runtime_state_label(&record.runtime_state).to_owned(),
            disabled_reason: record.disabled_reason,
            updated_at: Some(format_rfc3339(record.updated_at).unwrap_or_default()),
        },
        None => default_enabled_state(skill_name),
    }
}

pub(crate) fn build_skill_package_summary_snapshot(
    package: SkillPackageDescriptor,
    state: SkillPackageStateSnapshot,
    evidence: SkillPackageEvidenceSnapshot,
) -> SkillPackageSummarySnapshot {
    let readiness_state = readiness_state(&package);
    SkillPackageSummarySnapshot {
        name: package.metadata.name,
        description: package.metadata.description,
        version: package.metadata.version,
        category: package.metadata.category,
        tags: package.metadata.tags,
        source: format!("{:?}", package.source.kind),
        format: format!("{:?}", package.format),
        runtime_state: state.runtime_state,
        disabled_reason: state.disabled_reason,
        scan_verdict: format!("{:?}", package.scan.verdict),
        is_attachable: package.is_attachable,
        readiness_state,
        linked_file_count: package.linked_files.len() as u32,
        latest_evidence_kind: evidence.kind,
        latest_evidence_reason_code: evidence.reason_code,
        latest_evidence_reason: evidence.reason,
    }
}

pub(crate) fn build_skill_package_inspect_snapshot(
    package: SkillPackageDescriptor,
    state: SkillPackageStateSnapshot,
    evidence: SkillPackageEvidenceSnapshot,
) -> SkillPackageInspectSnapshot {
    SkillPackageInspectSnapshot {
        name: package.metadata.name,
        description: package.metadata.description,
        version: package.metadata.version,
        category: package.metadata.category,
        tags: package.metadata.tags,
        source: format!("{:?}", package.source.kind),
        format: format!("{:?}", package.format),
        runtime_state: state.runtime_state,
        disabled_reason: state.disabled_reason,
        platforms: package.conditions.platforms,
        requires_toolsets: package.conditions.requires_toolsets,
        fallback_for_toolsets: package.conditions.fallback_for_toolsets,
        requires_tools: package.conditions.requires_tools,
        fallback_for_tools: package.conditions.fallback_for_tools,
        required_environment_variables: package.readiness.required_environment_variables,
        required_config_keys: package.readiness.required_config_keys,
        scan_verdict: format!("{:?}", package.scan.verdict),
        scan_reasons: package.scan.reasons,
        is_attachable: package.is_attachable,
        linked_files: package
            .linked_files
            .into_iter()
            .map(build_linked_file_snapshot)
            .collect(),
        latest_evidence_kind: evidence.kind,
        latest_evidence_reason_code: evidence.reason_code,
        latest_evidence_reason: evidence.reason,
    }
}

pub(crate) fn runtime_state_from_snapshot(
    state: &SkillPackageStateSnapshot,
) -> SkillPackageRuntimeState {
    match state.runtime_state.as_str() {
        "disabled" => SkillPackageRuntimeState::Disabled,
        _ => SkillPackageRuntimeState::Enabled,
    }
}

fn build_linked_file_snapshot(file: SkillLinkedFileDescriptor) -> SkillPackageLinkedFileSnapshot {
    SkillPackageLinkedFileSnapshot {
        relative_path: file.relative_path,
        kind: format!("{:?}", file.kind),
        size_bytes: file.size_bytes,
        scan_state: format!("{:?}", file.scan_state),
        reasons: file.reasons,
    }
}

fn runtime_state_label(state: &SkillPackageRuntimeState) -> &'static str {
    match state {
        SkillPackageRuntimeState::Enabled => "enabled",
        SkillPackageRuntimeState::Disabled => "disabled",
    }
}

fn readiness_state(package: &SkillPackageDescriptor) -> String {
    if package.readiness.required_environment_variables.is_empty()
        && package.readiness.required_config_keys.is_empty()
    {
        "ready".to_owned()
    } else {
        "setup_needed".to_owned()
    }
}
