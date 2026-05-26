use std::collections::{BTreeMap, BTreeSet};

use zen_agent_domain::{
    ExecutableSourceKind, ExecutableSourceReasonCode, ExecutableSourceState,
    LocalExecutableSourceSnapshot, SkillLinkedFileDescriptor, SkillLinkedFileKind,
    SkillLinkedFileScanState, RemoteRegistryRefreshEvidence,
    SkillAuthoringDiagnosticSeverity, SkillAuthoringDiagnostics, SkillPackageDescriptor,
    SkillPackageFormat, SkillPackageReadinessReasonCode, SkillPackageRuntimeState,
    SkillPackageScanVerdict, SkillPackageSourceKind, SkillPackageStateRecord,
};

use crate::{
    extensions::snapshot::{
        SkillAuthoringDiagnosticIssueSnapshot, SkillAuthoringDiagnosticsSnapshot,
        SkillPackageInspectSnapshot, SkillPackageLinkedFileSnapshot,
        SkillPackageReadinessPackageSnapshot, SkillPackageReadinessSnapshot,
        SkillPackageStateSnapshot, SkillPackageSummarySnapshot, RemoteRegistryRefreshSnapshot,
    },
    session::workflow::skill_attachment::{
        evaluate_skill_package_attachment, SkillAttachmentDecision, SkillAttachmentPolicy,
        SkillRuntimeEnvironment,
    },
    shared::time::format_rfc3339,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SkillPackageEvidenceSnapshot {
    pub kind: Option<String>,
    pub reason_code: Option<String>,
    pub reason: Option<String>,
}

pub(crate) fn build_remote_registry_refresh_snapshot(
    evidence: RemoteRegistryRefreshEvidence,
) -> RemoteRegistryRefreshSnapshot {
    RemoteRegistryRefreshSnapshot {
        evidence_id: evidence.evidence_id,
        registry_id: evidence.registry_id,
        transport: evidence.transport.as_str().to_owned(),
        reason_code: evidence.reason_code,
        index_url_summary: evidence.index_url_summary,
        entry_count: evidence.entry_count,
        blocked_entry_count: evidence.blocked_entry_count,
        degraded_entry_count: evidence.degraded_entry_count,
        redaction_marker: evidence.redaction_marker,
        refreshed_at: evidence.refreshed_at,
    }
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
    authoring_diagnostics: Option<SkillAuthoringDiagnosticsSnapshot>,
) -> SkillPackageSummarySnapshot {
    let readiness_state = readiness_state(&package);
    let linked_file_counts = linked_file_readiness_counts(&package);
    let reason_code = summary_reason_code(&package, &state, &readiness_state, linked_file_counts);
    let attach_decision = if reason_code == SkillPackageReadinessReasonCode::Ready.as_str() {
        "attachable".to_owned()
    } else {
        "skipped".to_owned()
    };
    let authoring_counts = authoring_counts(authoring_diagnostics.as_ref());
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
        reason_code,
        attach_decision,
        script_warning_count: linked_file_counts.script_warning_count,
        unsafe_linked_file_count: linked_file_counts.unsafe_linked_file_count,
        oversized_linked_file_count: linked_file_counts.oversized_linked_file_count,
        redaction_marker: "names_only".to_owned(),
        authoring_status: authoring_diagnostics
            .as_ref()
            .map(|diagnostics| diagnostics.status.clone())
            .unwrap_or_else(|| "clean".to_owned()),
        authoring_issue_count: authoring_counts.issue_count,
        authoring_error_count: authoring_counts.error_count,
        authoring_warning_count: authoring_counts.warning_count,
    }
}

pub(crate) fn build_skill_package_inspect_snapshot(
    package: SkillPackageDescriptor,
    state: SkillPackageStateSnapshot,
    evidence: SkillPackageEvidenceSnapshot,
    authoring_diagnostics: Option<SkillAuthoringDiagnosticsSnapshot>,
) -> SkillPackageInspectSnapshot {
    let readiness_state = readiness_state(&package);
    let linked_file_counts = linked_file_readiness_counts(&package);
    let reason_code = summary_reason_code(&package, &state, &readiness_state, linked_file_counts);
    let attach_decision = if reason_code == SkillPackageReadinessReasonCode::Ready.as_str() {
        "attachable".to_owned()
    } else {
        "skipped".to_owned()
    };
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
        reason_code,
        attach_decision,
        script_warning_count: linked_file_counts.script_warning_count,
        unsafe_linked_file_count: linked_file_counts.unsafe_linked_file_count,
        oversized_linked_file_count: linked_file_counts.oversized_linked_file_count,
        redaction_marker: "names_only".to_owned(),
        authoring_diagnostics,
    }
}

pub(crate) fn build_skill_authoring_diagnostics_snapshot(
    diagnostics: SkillAuthoringDiagnostics,
) -> SkillAuthoringDiagnosticsSnapshot {
    SkillAuthoringDiagnosticsSnapshot {
        skill_name: diagnostics.skill_name,
        package_path: diagnostics.package_path,
        status: diagnostics.status.as_str().to_owned(),
        issue_count: diagnostics.issues.len(),
        issues: diagnostics
            .issues
            .into_iter()
            .map(|issue| SkillAuthoringDiagnosticIssueSnapshot {
                severity: issue.severity.as_str().to_owned(),
                reason_code: issue.reason_code.as_str().to_owned(),
                source: issue.source,
                message: issue.message,
                next_action: issue.next_action,
            })
            .collect(),
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct SkillAuthoringCounts {
    issue_count: usize,
    error_count: usize,
    warning_count: usize,
}

fn authoring_counts(
    diagnostics: Option<&SkillAuthoringDiagnosticsSnapshot>,
) -> SkillAuthoringCounts {
    let Some(diagnostics) = diagnostics else {
        return SkillAuthoringCounts::default();
    };
    SkillAuthoringCounts {
        issue_count: diagnostics.issue_count,
        error_count: diagnostics
            .issues
            .iter()
            .filter(|issue| issue.severity == SkillAuthoringDiagnosticSeverity::Error.as_str())
            .count(),
        warning_count: diagnostics
            .issues
            .iter()
            .filter(|issue| issue.severity == SkillAuthoringDiagnosticSeverity::Warning.as_str())
            .count(),
    }
}

pub(crate) fn build_skill_package_readiness_snapshot(
    packages: Vec<SkillPackageDescriptor>,
    states: BTreeMap<String, SkillPackageStateRecord>,
    env: &SkillRuntimeEnvironment,
) -> SkillPackageReadinessSnapshot {
    let mut snapshot = SkillPackageReadinessSnapshot {
        total_count: packages.len() as u32,
        ..SkillPackageReadinessSnapshot::default()
    };
    let mut reason_codes = BTreeSet::new();
    let mut package_rows = Vec::new();

    for package in packages {
        match package.source.kind {
            SkillPackageSourceKind::Workspace => snapshot.workspace_source_count += 1,
            SkillPackageSourceKind::Profile => snapshot.profile_source_count += 1,
            SkillPackageSourceKind::Static => snapshot.static_source_count += 1,
        }
        match package.format {
            SkillPackageFormat::DirectorySkillPackage => snapshot.directory_format_count += 1,
            SkillPackageFormat::LegacyJsonDescriptor => snapshot.legacy_format_count += 1,
            SkillPackageFormat::StaticCompatibility => snapshot.static_format_count += 1,
        }
        match package.scan.verdict {
            SkillPackageScanVerdict::Allow => snapshot.allow_scan_count += 1,
            SkillPackageScanVerdict::Warn => snapshot.warn_scan_count += 1,
            SkillPackageScanVerdict::Block => snapshot.block_scan_count += 1,
        }

        let state = build_skill_package_state_snapshot(
            states.get(&package.metadata.name).cloned(),
            package.metadata.name.clone(),
        );
        match state.runtime_state.as_str() {
            "disabled" => snapshot.disabled_count += 1,
            _ => snapshot.enabled_count += 1,
        }

        let linked_file_counts = linked_file_readiness_counts(&package);
        let unsafe_linked_file_count = linked_file_counts.unsafe_linked_file_count;
        let script_warning_count = linked_file_counts.script_warning_count;
        let oversized_linked_file_count = linked_file_counts.oversized_linked_file_count;
        snapshot.unsafe_linked_file_count += unsafe_linked_file_count;
        snapshot.script_warning_count += script_warning_count;
        snapshot.oversized_linked_file_count += oversized_linked_file_count;

        let readiness_state = readiness_state(&package);
        if readiness_state == "setup_needed" {
            snapshot.setup_needed_count += 1;
        }

        let policy = SkillAttachmentPolicy {
            disabled_skill_names: if state.runtime_state == "disabled" {
                vec![package.metadata.name.clone()]
            } else {
                vec![]
            },
        };
        let (attach_decision, attachment_reason_code, attachment_reason) =
            match evaluate_skill_package_attachment(package.clone(), env, &policy) {
                SkillAttachmentDecision::Attach(_) => (
                    "attachable".to_owned(),
                    SkillPackageReadinessReasonCode::Ready.as_str().to_owned(),
                    "skill package is attachable as prompt context".to_owned(),
                ),
                SkillAttachmentDecision::Skip(skipped) => {
                    ("skipped".to_owned(), skipped.reason_code, skipped.reason)
                }
            };
        if attach_decision == "attachable" {
            snapshot.attachable_count += 1;
        }

        let reason_code = classify_package_reason_code(
            &package,
            &state,
            &readiness_state,
            &attachment_reason_code,
            unsafe_linked_file_count,
            script_warning_count,
            oversized_linked_file_count,
        );
        if matches!(
            reason_code.as_str(),
            "skill.package.blocked_scan"
                | "skill.package.not_attachable"
                | "skill.package.unsafe_linked_file"
                | "skill.package.oversized_linked_file"
        ) {
            snapshot.blocked_count += 1;
        }
        reason_codes.insert(reason_code.clone());
        if script_warning_count > 0 {
            reason_codes.insert(
                SkillPackageReadinessReasonCode::ScriptWarning
                    .as_str()
                    .to_owned(),
            );
        }
        if attach_decision == "attachable" {
            reason_codes.insert(
                SkillPackageReadinessReasonCode::PromptContextSourceOnly
                    .as_str()
                    .to_owned(),
            );
        }

        let next_action = package_next_action(&reason_code);
        package_rows.push(SkillPackageReadinessPackageSnapshot {
            name: package.metadata.name,
            version: package.metadata.version,
            category: package.metadata.category,
            source: format!("{:?}", package.source.kind),
            format: format!("{:?}", package.format),
            runtime_state: state.runtime_state,
            scan_verdict: format!("{:?}", package.scan.verdict),
            readiness_state,
            attach_decision,
            reason_code,
            reason: attachment_reason,
            next_action,
            linked_file_count: package.linked_files.len() as u32,
            unsafe_linked_file_count,
            script_warning_count,
            oversized_linked_file_count,
            required_environment_variables: package.readiness.required_environment_variables,
            required_config_keys: package.readiness.required_config_keys,
            may_be_runtime_owner: package.may_be_runtime_owner,
            redaction_marker: "names_only".to_owned(),
        });
    }

    snapshot.reason_codes = reason_codes.into_iter().collect();
    snapshot.packages = package_rows;
    snapshot.evidence_json = serde_json::json!({
        "package_count": snapshot.total_count,
        "source_counts": {
            "workspace": snapshot.workspace_source_count,
            "profile": snapshot.profile_source_count,
            "static": snapshot.static_source_count,
        },
        "format_counts": {
            "directory": snapshot.directory_format_count,
            "legacy": snapshot.legacy_format_count,
            "static": snapshot.static_format_count,
        },
        "scan_counts": {
            "allow": snapshot.allow_scan_count,
            "warn": snapshot.warn_scan_count,
            "block": snapshot.block_scan_count,
        },
        "enabled_count": snapshot.enabled_count,
        "disabled_count": snapshot.disabled_count,
        "setup_needed_count": snapshot.setup_needed_count,
        "attachable_count": snapshot.attachable_count,
        "blocked_count": snapshot.blocked_count,
        "unsafe_linked_file_count": snapshot.unsafe_linked_file_count,
        "script_warning_count": snapshot.script_warning_count,
        "oversized_linked_file_count": snapshot.oversized_linked_file_count,
        "reason_codes": snapshot.reason_codes,
        "packages": snapshot.packages.iter().map(|package| serde_json::json!({
            "name": package.name,
            "reason_code": package.reason_code,
            "runtime_state": package.runtime_state,
            "scan_verdict": package.scan_verdict,
            "readiness_state": package.readiness_state,
            "attach_decision": package.attach_decision,
            "required_environment_variables": package.required_environment_variables,
            "required_config_keys": package.required_config_keys,
            "redaction_marker": package.redaction_marker,
        })).collect::<Vec<_>>(),
        "side_effects": "none",
    })
    .to_string();
    snapshot
}

pub(crate) fn runtime_state_from_snapshot(
    state: &SkillPackageStateSnapshot,
) -> SkillPackageRuntimeState {
    match state.runtime_state.as_str() {
        "disabled" => SkillPackageRuntimeState::Disabled,
        _ => SkillPackageRuntimeState::Enabled,
    }
}

pub(crate) fn overlay_skill_package_state_on_executable_sources(
    mut sources: Vec<LocalExecutableSourceSnapshot>,
    states: &BTreeMap<String, SkillPackageStateRecord>,
) -> Vec<LocalExecutableSourceSnapshot> {
    for source in &mut sources {
        if source.source_kind != ExecutableSourceKind::SkillPackageLocal {
            continue;
        }
        let explicit_state = states.get(&source.source_id);
        if explicit_state
            .map(|state| state.runtime_state == SkillPackageRuntimeState::Enabled)
            .unwrap_or(false)
        {
            continue;
        }

        source.enabled = false;
        source.state = ExecutableSourceState::Disabled;
        source.reason_code = ExecutableSourceReasonCode::ConfigDisabled;
        source.next_action = Some(
            explicit_state
                .and_then(|state| state.disabled_reason.clone())
                .unwrap_or_else(|| {
                    "Skill executable source must be explicitly enabled before tools are available."
                        .to_owned()
                }),
        );
        for tool in &mut source.tools {
            tool.state = ExecutableSourceState::Disabled;
            tool.reason_code = ExecutableSourceReasonCode::ConfigDisabled;
        }
    }
    sources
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

#[derive(Debug, Clone, Copy, Default)]
struct LinkedFileReadinessCounts {
    unsafe_linked_file_count: u32,
    script_warning_count: u32,
    oversized_linked_file_count: u32,
}

fn linked_file_readiness_counts(package: &SkillPackageDescriptor) -> LinkedFileReadinessCounts {
    LinkedFileReadinessCounts {
        unsafe_linked_file_count: package
            .linked_files
            .iter()
            .filter(|file| file.scan_state == SkillLinkedFileScanState::Block)
            .count() as u32,
        script_warning_count: package
            .linked_files
            .iter()
            .filter(|file| {
                file.kind == SkillLinkedFileKind::Script
                    || file.reasons.iter().any(|reason| reason.contains("script"))
            })
            .count() as u32,
        oversized_linked_file_count: package
            .linked_files
            .iter()
            .filter(|file| {
                file.reasons
                    .iter()
                    .any(|reason| reason.contains("oversized"))
            })
            .count() as u32,
    }
}

fn summary_reason_code(
    package: &SkillPackageDescriptor,
    state: &SkillPackageStateSnapshot,
    readiness_state: &str,
    linked_file_counts: LinkedFileReadinessCounts,
) -> String {
    classify_package_reason_code(
        package,
        state,
        readiness_state,
        "",
        linked_file_counts.unsafe_linked_file_count,
        linked_file_counts.script_warning_count,
        linked_file_counts.oversized_linked_file_count,
    )
}

fn classify_package_reason_code(
    package: &SkillPackageDescriptor,
    state: &SkillPackageStateSnapshot,
    readiness_state: &str,
    attachment_reason_code: &str,
    unsafe_linked_file_count: u32,
    script_warning_count: u32,
    oversized_linked_file_count: u32,
) -> String {
    if state.runtime_state == "disabled" {
        return SkillPackageReadinessReasonCode::Disabled
            .as_str()
            .to_owned();
    }
    if package.scan.verdict == SkillPackageScanVerdict::Block {
        return SkillPackageReadinessReasonCode::BlockedScan
            .as_str()
            .to_owned();
    }
    if !package.is_attachable {
        return SkillPackageReadinessReasonCode::NotAttachable
            .as_str()
            .to_owned();
    }
    if readiness_state == "setup_needed" || attachment_reason_code == "setup_needed" {
        return SkillPackageReadinessReasonCode::SetupNeeded
            .as_str()
            .to_owned();
    }
    if attachment_reason_code == "missing_required_tool" {
        return SkillPackageReadinessReasonCode::MissingRequiredTool
            .as_str()
            .to_owned();
    }
    if attachment_reason_code == "missing_required_toolset" {
        return SkillPackageReadinessReasonCode::MissingRequiredToolset
            .as_str()
            .to_owned();
    }
    if attachment_reason_code == "platform_mismatch" {
        return SkillPackageReadinessReasonCode::PlatformMismatch
            .as_str()
            .to_owned();
    }
    if oversized_linked_file_count > 0 {
        return SkillPackageReadinessReasonCode::OversizedLinkedFile
            .as_str()
            .to_owned();
    }
    if unsafe_linked_file_count > 0 {
        return SkillPackageReadinessReasonCode::UnsafeLinkedFile
            .as_str()
            .to_owned();
    }
    if script_warning_count > 0 || package.scan.verdict == SkillPackageScanVerdict::Warn {
        return SkillPackageReadinessReasonCode::ScriptWarning
            .as_str()
            .to_owned();
    }
    SkillPackageReadinessReasonCode::Ready.as_str().to_owned()
}

fn package_next_action(reason_code: &str) -> Option<String> {
    match reason_code {
        "skill.package.disabled" => {
            Some("Enable the skill package if it should attach.".to_owned())
        }
        "skill.package.setup_needed" => {
            Some("Configure the required environment variables or config keys by name.".to_owned())
        }
        "skill.package.blocked_scan" | "skill.package.not_attachable" => Some(
            "Inspect the package scan report and fix blocked linked files or metadata.".to_owned(),
        ),
        "skill.package.script_warning" => {
            Some("Review script files; scripts are not executed by v0.6.5 readiness.".to_owned())
        }
        _ => None,
    }
}
