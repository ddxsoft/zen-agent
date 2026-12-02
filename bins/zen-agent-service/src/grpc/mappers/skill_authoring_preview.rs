#[allow(unused_imports)]
use super::super::*;

pub(crate) fn map_skill_authoring_issue(
    issue: &zen_agent_app::SkillAuthoringIssueSnapshot,
) -> zen_agent_proto::control::SkillAuthoringIssueSnapshot {
    zen_agent_proto::control::SkillAuthoringIssueSnapshot {
        severity: issue.severity().as_str().to_owned(),
        code: issue.code().as_str().to_owned(),
        source_kind: issue.source_kind().as_str().to_owned(),
        relative_source_path: issue.relative_source_path().map(str::to_owned),
        line: issue.line(),
        column: issue.column(),
        message: issue.message().to_owned(),
        next_action: issue.next_action().as_str().to_owned(),
    }
}
pub(crate) fn map_skill_authoring_check_snapshot(
    snapshot: &zen_agent_app::SkillAuthoringCheckSnapshot,
) -> zen_agent_proto::control::SkillAuthoringCheckSnapshot {
    zen_agent_proto::control::SkillAuthoringCheckSnapshot {
        workspace_id: snapshot.workspace_id().to_owned(),
        stable_name: snapshot.stable_name().to_owned(),
        catalog_fingerprint: snapshot.catalog_fingerprint().to_owned(),
        posture: snapshot.posture().as_str().to_owned(),
        issues: snapshot
            .issues()
            .iter()
            .map(map_skill_authoring_issue)
            .collect(),
        counts: Some(zen_agent_proto::control::SkillAuthoringIssueCounts {
            errors: snapshot.counts().errors(),
            warnings: snapshot.counts().warnings(),
            infos: snapshot.counts().infos(),
        }),
        next_action: snapshot.next_action().as_str().to_owned(),
    }
}
pub(crate) fn map_skill_authoring_create_snapshot(
    snapshot: &zen_agent_app::SkillAuthoringCreateSnapshot,
) -> zen_agent_proto::control::SkillAuthoringCreateSnapshot {
    zen_agent_proto::control::SkillAuthoringCreateSnapshot {
        workspace_id: snapshot.workspace_id().to_owned(),
        stable_name: snapshot.stable_name().to_owned(),
        relative_package_path: snapshot.relative_package_path().to_owned(),
        posture: snapshot.posture().as_str().to_owned(),
        check: snapshot.check().map(map_skill_authoring_check_snapshot),
        failure_reason: snapshot
            .failure_reason()
            .map(|reason| reason.as_str().to_owned()),
        next_action: snapshot.next_action().as_str().to_owned(),
    }
}
pub(crate) fn map_skill_authoring_dry_run_snapshot(
    snapshot: &zen_agent_app::SkillAuthoringDryRunSnapshot,
) -> zen_agent_proto::control::SkillAuthoringDryRunSnapshot {
    zen_agent_proto::control::SkillAuthoringDryRunSnapshot {
        check: Some(map_skill_authoring_check_snapshot(snapshot.check())),
        simulation_posture: snapshot.simulation_posture().as_str().to_owned(),
        attachment_reasons: snapshot
            .attachment_reasons()
            .iter()
            .map(|x| x.as_str().to_owned())
            .collect(),
        blocks: snapshot
            .blocks()
            .iter()
            .map(
                |x| zen_agent_proto::control::SkillAuthoringBlockSummarySnapshot {
                    title: x.title().to_owned(),
                    estimated_bytes: x.estimated_bytes(),
                    included: x.included(),
                    reason: x.reason().map(|reason| reason.as_str().to_owned()),
                },
            )
            .collect(),
        rendered_preview: snapshot.rendered_preview().to_owned(),
        rendered_digest: snapshot.rendered_digest().to_owned(),
        estimated_bytes: snapshot.estimated_bytes(),
        estimated_tokens: snapshot.estimated_tokens(),
        limit_bytes: snapshot.limit_bytes(),
        budget_posture: snapshot.budget_posture().as_str().to_owned(),
        requirements: snapshot
            .requirements()
            .iter()
            .map(
                |x| zen_agent_proto::control::SkillAuthoringRequirementSnapshot {
                    kind: x.kind().as_str().to_owned(),
                    name: x.name().to_owned(),
                    available: x.available(),
                },
            )
            .collect(),
        would_require: snapshot
            .would_require()
            .iter()
            .map(
                |x| zen_agent_proto::control::SkillAuthoringWouldRequireSnapshot {
                    kind: x.kind().as_str().to_owned(),
                    reason: x.reason().as_str().to_owned(),
                },
            )
            .collect(),
        side_effects: snapshot.side_effects().as_str().to_owned(),
    }
}
pub(crate) fn map_skill_daily_plan_snapshot(
    snapshot: &zen_agent_app::SkillDailyPlanSnapshot,
) -> Result<zen_agent_proto::control::SkillDailyPlanSnapshot, tonic::Status> {
    Ok(zen_agent_proto::control::SkillDailyPlanSnapshot {
        mode: snapshot.mode().as_str().to_owned(),
        catalog_generated_at: snapshot
            .catalog_generated_at()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| {
                tonic::Status::internal(format!(
                    "skill daily plan timestamp format failed: {error}"
                ))
            })?,
        generated_at: snapshot
            .generated_at()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| {
                tonic::Status::internal(format!(
                    "skill daily plan timestamp format failed: {error}"
                ))
            })?,
        active_skill_names: snapshot.active_skill_names().to_vec(),
        items: snapshot
            .items()
            .iter()
            .map(map_skill_daily_action_item)
            .collect(),
        unknown_active_skill_names: snapshot.unknown_active_skill_names().to_vec(),
        next_action: snapshot
            .next_action()
            .map(|action| action.as_str().to_owned()),
        human_summary: snapshot.human_summary().to_owned(),
    })
}

pub(crate) fn map_skill_daily_action_item(
    item: &zen_agent_app::SkillDailyActionItem,
) -> zen_agent_proto::control::SkillDailyActionItem {
    zen_agent_proto::control::SkillDailyActionItem {
        stable_name: item.stable_name().to_owned(),
        display_name: item.display_name().to_owned(),
        availability: item.availability().as_str().to_owned(),
        recommendation_posture: item
            .recommendation_posture()
            .map(|posture| posture.as_str().to_owned()),
        recommendation_score: item.recommendation_score(),
        reason_codes: item
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        next_action: item.next_action().as_str().to_owned(),
        command_hint: item.command_hint().map(str::to_owned),
        requires_confirmation: item.requires_confirmation(),
        is_directly_usable: item.is_directly_usable(),
        human_summary: item.human_summary().to_owned(),
        effectiveness: item
            .effectiveness()
            .map(map_skill_effectiveness_feedback_snapshot),
    }
}
pub(crate) fn map_skill_recommendation_snapshot(
    snapshot: &zen_agent_app::SkillRecommendationSnapshot,
) -> Result<zen_agent_proto::control::SkillRecommendationSnapshot, tonic::Status> {
    Ok(zen_agent_proto::control::SkillRecommendationSnapshot {
        catalog_scope: Some(map_skill_catalog_scope_metadata(snapshot.catalog_scope())),
        catalog_generated_at: snapshot
            .catalog_generated_at()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| {
                tonic::Status::internal(format!(
                    "skill recommendation timestamp format failed: {error}"
                ))
            })?,
        entries: snapshot
            .entries()
            .iter()
            .map(map_skill_recommendation_entry)
            .collect(),
        matched_count: snapshot.matched_count(),
        returned_count: snapshot.returned_count(),
        omitted_counts: Some(zen_agent_proto::control::SkillRecommendationOmittedCounts {
            recommended: snapshot.omitted_counts().recommended(),
            already_active: snapshot.omitted_counts().already_active(),
            setup_needed: snapshot.omitted_counts().setup_needed(),
            blocked: snapshot.omitted_counts().blocked(),
        }),
        reason_codes: snapshot
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        human_summary: snapshot.human_summary().to_owned(),
        next_action: snapshot
            .next_action()
            .map(|action| action.as_str().to_owned()),
        unknown_active_skill_names: snapshot.unknown_active_skill_names().to_vec(),
        omitted_unknown_active_skill_count: snapshot.omitted_unknown_active_skill_count(),
    })
}

pub(crate) fn map_skill_preview_snapshot(
    snapshot: &zen_agent_app::SkillPreviewSnapshot,
) -> Result<zen_agent_proto::control::SkillPreviewSnapshot, tonic::Status> {
    let identity = snapshot.content_identity();
    let metadata = snapshot.metadata();
    let diagnostics = snapshot.diagnostics();
    let budget = snapshot.budget();
    let executable = snapshot.executable();
    let omitted = snapshot.omitted_counts();
    let format_time = |value: time::OffsetDateTime| {
        value
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|_| tonic::Status::internal("skill preview timestamp format failed"))
    };

    Ok(zen_agent_proto::control::SkillPreviewSnapshot {
        contract_kind: snapshot.contract_kind().to_owned(),
        content_identity: Some(zen_agent_proto::control::SkillPreviewContentIdentity {
            identity_version: identity.identity_version(),
            stable_skill_name: identity.stable_skill_name().to_owned(),
            source_kind: zen_agent_proto::control::SkillSourceKind::from_code(
                identity.source_kind(),
            )
            .unwrap_or_default() as i32,
            source_root_identity: identity.source_root_identity().to_owned(),
            package_version: identity.package_version().map(str::to_owned),
            lifecycle_version_id: identity.lifecycle_version_id().map(str::to_owned),
            content_hash: identity.content_hash().to_owned(),
            catalog_scope_fingerprint: identity.catalog_scope_fingerprint().to_owned(),
            attachment_decision_digest: identity.attachment_decision_digest().to_owned(),
        }),
        metadata: Some(zen_agent_proto::control::SkillPreviewMetadata {
            display_name: metadata.display_name().to_owned(),
            description: metadata.description().to_owned(),
            category: metadata.category().to_owned(),
            tags: metadata.tags().to_vec(),
        }),
        catalog_generated_at: format_time(snapshot.catalog_generated_at())?,
        posture: snapshot.posture().as_str().to_owned(),
        match_reason_codes: snapshot.match_reason_codes().to_vec(),
        diagnostics: Some(zen_agent_proto::control::SkillPreviewDiagnostics {
            scan_verdict: zen_agent_proto::control::SkillScanVerdictKind::from_code(
                &diagnostics.scan_verdict().to_ascii_lowercase(),
            )
            .unwrap_or_default() as i32,
            reason_codes: diagnostics.reason_codes().to_vec(),
            issue_count: diagnostics.issue_count(),
            missing_requirement_names: diagnostics.missing_requirement_names().to_vec(),
            required_tools: diagnostics.required_tools().to_vec(),
            required_toolsets: diagnostics.required_toolsets().to_vec(),
            required_runtimes: diagnostics.required_runtimes().to_vec(),
        }),
        linked_files: snapshot
            .linked_files()
            .iter()
            .map(|file| zen_agent_proto::control::SkillPreviewLinkedFile {
                kind: file.kind().to_owned(),
                relative_path: file.relative_path().to_owned(),
                size_bytes: file.size_bytes(),
                content_digest: file.content_digest().to_owned(),
                scan_state: file.scan_state().to_owned(),
            })
            .collect(),
        budget: Some(zen_agent_proto::control::SkillPreviewBudget {
            estimated_context_bytes: budget.estimated_context_bytes,
            estimated_context_tokens: budget.estimated_context_tokens,
            context_limit_tokens: budget.context_limit_tokens,
            posture: budget.posture.as_str().to_owned(),
        }),
        executable: Some(zen_agent_proto::control::SkillPreviewExecutableSummary {
            declaration_count: executable.declaration_count(),
            state: executable.state().to_owned(),
            enabled: executable.enabled(),
            approval_required_count: executable.approval_required_count(),
            required_sandbox_capabilities: executable.required_sandbox_capabilities().to_vec(),
            reason_codes: executable.reason_codes().to_vec(),
        }),
        proposal: snapshot
            .proposal()
            .map(|proposal| -> Result<_, tonic::Status> {
                Ok(zen_agent_proto::control::SkillPreviewProposalSummary {
                    proposal_id: proposal.proposal_id().0.to_string(),
                    status: proposal.status().as_str().to_owned(),
                    created_at: format_time(proposal.created_at())?,
                    expires_at: format_time(proposal.expires_at())?,
                })
            })
            .transpose()?,
        reason_codes: snapshot
            .reason_codes()
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect(),
        next_action: snapshot.next_action().as_str().to_owned(),
        omitted_counts: Some(zen_agent_proto::control::SkillPreviewOmittedCounts {
            diagnostics: omitted.diagnostics(),
            requirements: omitted.requirements(),
            linked_files: omitted.linked_files(),
        }),
        human_summary: snapshot.human_summary().to_owned(),
    })
}

pub(crate) fn map_skill_authoring_error(error: anyhow::Error) -> tonic::Status {
    if let Some(error) = error.downcast_ref::<zen_agent_app::SkillAuthoringCreateError>() {
        return match error {
            zen_agent_app::SkillAuthoringCreateError::Validation(error) => {
                tonic::Status::invalid_argument(error.to_string())
            }
            zen_agent_app::SkillAuthoringCreateError::InvalidTarget { stable_name } => {
                tonic::Status::invalid_argument(format!(
                    "invalid skill package target: {stable_name}"
                ))
            }
            zen_agent_app::SkillAuthoringCreateError::AlreadyExists { stable_name } => {
                tonic::Status::already_exists(format!(
                    "skill package already exists: {stable_name}"
                ))
            }
            _ => tonic::Status::internal("skill authoring operation failed"),
        };
    }
    if let Some(error) = error.downcast_ref::<zen_agent_app::SkillAuthoringCheckError>() {
        return match error {
            zen_agent_app::SkillAuthoringCheckError::Validation(error) => {
                tonic::Status::invalid_argument(error.to_string())
            }
            zen_agent_app::SkillAuthoringCheckError::NotFound { stable_name, .. } => {
                tonic::Status::not_found(format!("skill package not found: {stable_name}"))
            }
            _ => tonic::Status::internal("skill authoring operation failed"),
        };
    }
    if let Some(error) = error.downcast_ref::<zen_agent_app::SkillAuthoringDryRunError>() {
        return match error {
            zen_agent_app::SkillAuthoringDryRunError::Validation(error) => {
                tonic::Status::invalid_argument(error.to_string())
            }
            zen_agent_app::SkillAuthoringDryRunError::NotFound { stable_name } => {
                tonic::Status::not_found(format!("skill package not found: {stable_name}"))
            }
            _ => tonic::Status::internal("skill authoring operation failed"),
        };
    }
    tonic::Status::internal("skill authoring operation failed")
}
pub(crate) fn map_skill_daily_plan_error(error: anyhow::Error) -> tonic::Status {
    if let Some(daily_plan_error) = error.downcast_ref::<zen_agent_app::SkillDailyPlanError>() {
        match daily_plan_error {
            zen_agent_app::SkillDailyPlanError::Validation(validation) => {
                return tonic::Status::invalid_argument(validation.to_string());
            }
            zen_agent_app::SkillDailyPlanError::SkillNotFound { stable_name } => {
                return tonic::Status::not_found(format!(
                    "skill daily plan target not found: {stable_name}"
                ));
            }
            zen_agent_app::SkillDailyPlanError::UnsafeSnapshot { .. } => {}
        }
    }
    internal_error(error)
}
pub(crate) fn map_skill_recommendation_error(error: anyhow::Error) -> tonic::Status {
    if let Some(validation) =
        error.downcast_ref::<zen_agent_app::SkillRecommendationValidationError>()
    {
        return tonic::Status::invalid_argument(validation.to_string());
    }
    internal_error(error)
}
pub(crate) fn map_skill_preview_error(
    error: zen_agent_app::SkillPreviewServiceError,
) -> tonic::Status {
    use zen_agent_app::SkillPreviewServiceErrorKind;

    match error.kind() {
        SkillPreviewServiceErrorKind::InvalidArgument => {
            tonic::Status::invalid_argument("invalid skill preview request")
        }
        SkillPreviewServiceErrorKind::NotFound => tonic::Status::not_found("skill not found"),
        SkillPreviewServiceErrorKind::ScopeMismatch => {
            tonic::Status::permission_denied("skill is outside the session catalog scope")
        }
        SkillPreviewServiceErrorKind::Unavailable => {
            tonic::Status::unavailable("skill preview is unavailable")
        }
        SkillPreviewServiceErrorKind::Internal => {
            tonic::Status::internal("skill preview operation failed")
        }
    }
}
