#[allow(unused_imports)]
use super::super::*;

pub(crate) fn map_skill_catalog_projection(
    projection: zen_agent_app::SkillCatalogProjection,
) -> Result<zen_agent_proto::control::SkillCatalogProjectionSnapshot, tonic::Status> {
    let scope = projection.scope().to_metadata();
    Ok(zen_agent_proto::control::SkillCatalogProjectionSnapshot {
        scope: Some(map_skill_catalog_scope_metadata(&scope)),
        generated_at: projection
            .generated_at()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| {
                tonic::Status::internal(format!("skill catalog timestamp format failed: {error}"))
            })?,
        entries: projection
            .entries()
            .iter()
            .map(map_skill_catalog_entry)
            .collect(),
    })
}

pub(crate) fn map_skill_catalog_scope_metadata(
    scope: &zen_agent_app::SkillCatalogScopeMetadata,
) -> zen_agent_proto::control::SkillCatalogScopeMetadata {
    zen_agent_proto::control::SkillCatalogScopeMetadata {
        workspace_id: scope.workspace_id().to_owned(),
        source_roots: scope
            .source_roots()
            .iter()
            .map(
                |root| zen_agent_proto::control::SkillCatalogSourceRootMetadata {
                    source_kind: skill_source_kind_wire(root.source_kind()),
                    root_label: root.root_label().to_owned(),
                },
            )
            .collect(),
        readiness_revision: scope.readiness_revision().to_owned(),
    }
}

pub(crate) fn map_skill_recommendation_entry(
    entry: &zen_agent_app::SkillRecommendationEntrySnapshot,
) -> zen_agent_proto::control::SkillRecommendationEntry {
    zen_agent_proto::control::SkillRecommendationEntry {
        identity: Some(map_skill_catalog_entry_identity(entry.identity())),
        display_name: entry.display_name().to_owned(),
        description: entry.description().to_owned(),
        category: entry.category().to_owned(),
        tags: entry.tags().to_vec(),
        relevance_score: entry.relevance_score(),
        effectiveness_adjustment: entry.effectiveness_adjustment(),
        final_score: entry.final_score(),
        posture: entry.posture().as_str().to_owned(),
        reason_codes: entry
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        human_summary: entry.human_summary().to_owned(),
        availability: entry.availability().as_str().to_owned(),
        next_action: entry.next_action().as_str().to_owned(),
        effectiveness: entry
            .effectiveness()
            .map(map_skill_effectiveness_feedback_snapshot),
    }
}
pub(crate) fn map_skill_catalog_entry(
    entry: &zen_agent_app::SkillCatalogEntrySnapshot,
) -> zen_agent_proto::control::SkillCatalogEntry {
    zen_agent_proto::control::SkillCatalogEntry {
        identity: Some(map_skill_catalog_entry_identity(entry.identity())),
        display_name: entry.display_name().to_owned(),
        description: entry.description().to_owned(),
        category: entry.category().to_owned(),
        tags: entry.tags().to_vec(),
        format: skill_format_wire(entry.format()).to_owned(),
        runtime_state: zen_agent_proto::control::SkillRuntimeStateKind::from_code(
            entry.runtime_state(),
        )
        .unwrap_or_default() as i32,
        scan_verdict: zen_agent_proto::control::SkillScanVerdictKind::from_code(
            skill_scan_verdict_wire(entry.scan_verdict()),
        )
        .unwrap_or_default() as i32,
        is_attachable: entry.is_attachable(),
        diagnostics: Some(map_skill_catalog_diagnostics(entry.diagnostics())),
        readiness: Some(map_skill_catalog_readiness(entry.readiness())),
        effectiveness: Some(map_skill_catalog_effectiveness(entry.effectiveness())),
        lifecycle: Some(map_skill_catalog_lifecycle(entry.lifecycle())),
        availability: entry.availability().as_str().to_owned(),
        reason_codes: entry
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        next_action: entry.next_action().as_str().to_owned(),
        shadowed_sources: entry
            .shadowed_sources()
            .iter()
            .map(map_skill_catalog_source_identity)
            .collect(),
        human_summary: entry.human_summary().to_owned(),
        package_version: entry.package_version().map(str::to_owned),
        manifest_sha256: entry.manifest_sha256().map(str::to_owned),
        stages: entry.stages().to_vec(),
        exclusive_group: entry.exclusive_group().map(str::to_owned),
    }
}

pub(crate) fn map_skill_catalog_entry_identity(
    identity: &zen_agent_app::SkillCatalogEntryIdentitySnapshot,
) -> zen_agent_proto::control::SkillCatalogEntryIdentity {
    zen_agent_proto::control::SkillCatalogEntryIdentity {
        source_kind: skill_source_kind_wire(identity.source_kind()),
        root_label: identity.root_label().to_owned(),
        relative_package_path: identity
            .relative_package_path()
            .unwrap_or_default()
            .to_owned(),
        stable_name: identity.stable_name().to_owned(),
    }
}

pub(crate) fn map_skill_catalog_source_identity(
    identity: &zen_agent_app::SkillCatalogSourceIdentitySnapshot,
) -> zen_agent_proto::control::SkillCatalogSourceIdentity {
    zen_agent_proto::control::SkillCatalogSourceIdentity {
        source_kind: skill_source_kind_wire(identity.source_kind()),
        root_label: identity.root_label().to_owned(),
        relative_package_path: identity
            .relative_package_path()
            .unwrap_or_default()
            .to_owned(),
    }
}

pub(crate) fn map_skill_catalog_diagnostics(
    diagnostics: &zen_agent_app::SkillCatalogDiagnosticsSummarySnapshot,
) -> zen_agent_proto::control::SkillCatalogDiagnosticsSummary {
    zen_agent_proto::control::SkillCatalogDiagnosticsSummary {
        posture: diagnostics.posture().to_owned(),
        highest_severity: diagnostics
            .highest_severity()
            .unwrap_or_default()
            .to_owned(),
        reason_codes: diagnostics
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        issue_count: diagnostics.issue_count(),
        source_categories: diagnostics.source_categories().to_vec(),
    }
}

pub(crate) fn map_skill_catalog_readiness(
    readiness: &zen_agent_app::SkillCatalogReadinessSummarySnapshot,
) -> zen_agent_proto::control::SkillCatalogReadinessSummary {
    zen_agent_proto::control::SkillCatalogReadinessSummary {
        posture: readiness.posture().to_owned(),
        missing_requirement_kinds: readiness.missing_requirement_kinds().to_vec(),
        missing_requirement_names: readiness.missing_requirement_names().to_vec(),
        reason_codes: readiness
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
    }
}

pub(crate) fn map_skill_catalog_effectiveness(
    effectiveness: &zen_agent_app::SkillCatalogEffectivenessSummarySnapshot,
) -> zen_agent_proto::control::SkillCatalogEffectivenessSummary {
    zen_agent_proto::control::SkillCatalogEffectivenessSummary {
        posture: zen_agent_proto::control::SkillEffectivenessPostureKind::from_code(
            effectiveness
                .posture()
                .trim_start_matches("skill.effectiveness."),
        )
        .unwrap_or_default() as i32,
        usage_count: effectiveness.usage_count(),
        success_count: effectiveness.success_count(),
        failure_count: effectiveness.failure_count(),
        reason_codes: effectiveness
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        feedback: effectiveness
            .feedback()
            .map(map_skill_effectiveness_feedback_snapshot),
    }
}

pub(crate) fn map_skill_effectiveness_feedback_snapshot(
    snapshot: &zen_agent_domain::SkillEffectivenessFeedbackSnapshot,
) -> zen_agent_proto::control::SkillEffectivenessFeedbackSnapshot {
    zen_agent_proto::control::SkillEffectivenessFeedbackSnapshot {
        stable_skill_name: snapshot.stable_skill_name.clone(),
        lifecycle_version_id: snapshot.lifecycle_version_id.clone(),
        generated_at: snapshot
            .generated_at
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
        sample_count: snapshot.sample_count,
        recommended_count: snapshot.recommended_count,
        selected_count: snapshot.selected_count,
        attached_count: snapshot.attached_count,
        skipped_reason_histogram: snapshot
            .skipped_reason_histogram
            .iter()
            .map(|entry| zen_agent_proto::control::SkillFeedbackReasonCount {
                reason_code: entry.reason_code.as_str().to_owned(),
                count: entry.count,
            })
            .collect(),
        succeeded_outcome_count: snapshot.succeeded_outcome_count,
        failed_outcome_count: snapshot.failed_outcome_count,
        helpful_count: snapshot.helpful_count,
        unhelpful_count: snapshot.unhelpful_count,
        needs_review_count: snapshot.needs_review_count,
        posture: zen_agent_proto::control::SkillEffectivenessPostureKind::from_code(
            snapshot
                .posture
                .as_str()
                .trim_start_matches("skill.effectiveness."),
        )
        .unwrap_or_default() as i32,
        reason_codes: snapshot
            .reason_codes
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        next_action: snapshot.next_action.as_str().to_owned(),
        latest_positive_evidence: snapshot
            .latest_positive_evidence
            .iter()
            .map(map_skill_feedback_evidence)
            .collect(),
        latest_negative_evidence: snapshot
            .latest_negative_evidence
            .iter()
            .map(map_skill_feedback_evidence)
            .collect(),
    }
}

pub(crate) fn map_skill_feedback_evidence(
    evidence: &zen_agent_domain::SkillFeedbackEvidence,
) -> zen_agent_proto::control::SkillFeedbackEvidence {
    zen_agent_proto::control::SkillFeedbackEvidence {
        occurred_at: evidence
            .occurred_at
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
        signal_kind: evidence.signal_kind.as_str().to_owned(),
        reason_code: evidence
            .reason_code
            .as_ref()
            .map(|reason| reason.as_str().to_owned()),
        session_id: evidence.session_id.clone(),
        task_id: evidence.task_id.clone(),
    }
}

pub(crate) fn map_skill_catalog_lifecycle(
    lifecycle: &zen_agent_app::SkillCatalogLifecycleSummarySnapshot,
) -> zen_agent_proto::control::SkillCatalogLifecycleSummary {
    zen_agent_proto::control::SkillCatalogLifecycleSummary {
        has_registry_entry: lifecycle.has_registry_entry(),
        has_active_version: lifecycle.has_active_version(),
        rollback_available: lifecycle.rollback_available(),
        readiness_posture: lifecycle.readiness_posture().to_owned(),
    }
}

pub(crate) fn skill_source_kind_wire(kind: &zen_agent_domain::SkillPackageSourceKind) -> i32 {
    match kind {
        zen_agent_domain::SkillPackageSourceKind::Workspace => {
            zen_agent_proto::control::SkillSourceKind::Workspace as i32
        }
        zen_agent_domain::SkillPackageSourceKind::Profile => {
            zen_agent_proto::control::SkillSourceKind::Profile as i32
        }
        zen_agent_domain::SkillPackageSourceKind::Static => {
            zen_agent_proto::control::SkillSourceKind::Static as i32
        }
    }
}

pub(crate) fn skill_format_wire(format: &zen_agent_domain::SkillPackageFormat) -> &'static str {
    match format {
        zen_agent_domain::SkillPackageFormat::DirectorySkillPackage => "directory_skill_package",
        zen_agent_domain::SkillPackageFormat::LegacyJsonDescriptor => "legacy_json_descriptor",
        zen_agent_domain::SkillPackageFormat::StaticCompatibility => "static_compatibility",
    }
}

pub(crate) fn skill_scan_verdict_wire(
    verdict: &zen_agent_domain::SkillPackageScanVerdict,
) -> &'static str {
    match verdict {
        zen_agent_domain::SkillPackageScanVerdict::Allow => "allow",
        zen_agent_domain::SkillPackageScanVerdict::Warn => "warn",
        zen_agent_domain::SkillPackageScanVerdict::Block => "block",
    }
}

pub(crate) fn map_explicit_skill_feedback_error(
    error: zen_agent_app::ExplicitSkillFeedbackError,
) -> tonic::Status {
    match error {
        zen_agent_app::ExplicitSkillFeedbackError::Validation(_) => {
            tonic::Status::invalid_argument("invalid explicit skill feedback request")
        }
        zen_agent_app::ExplicitSkillFeedbackError::NotFound { stable_skill_name } => {
            tonic::Status::not_found(format!("skill not found: {stable_skill_name}"))
        }
        zen_agent_app::ExplicitSkillFeedbackError::Storage(_) => {
            tonic::Status::unavailable("skill feedback storage unavailable")
        }
    }
}

pub(crate) fn map_skill_effectiveness_read_error(
    error: zen_agent_app::SkillEffectivenessFeedbackReadError,
) -> tonic::Status {
    match error {
        zen_agent_app::SkillEffectivenessFeedbackReadError::Validation(_) => {
            tonic::Status::invalid_argument("invalid skill effectiveness query")
        }
        zen_agent_app::SkillEffectivenessFeedbackReadError::NotFound { stable_skill_name } => {
            tonic::Status::not_found(format!(
                "skill effectiveness feedback not found: {stable_skill_name}"
            ))
        }
        zen_agent_app::SkillEffectivenessFeedbackReadError::Storage(_) => {
            tonic::Status::unavailable("skill feedback storage unavailable")
        }
    }
}

pub(crate) fn map_skill_catalog_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.starts_with("skill catalog entry not found:") {
        return tonic::Status::not_found(message);
    }
    internal_error(error)
}
