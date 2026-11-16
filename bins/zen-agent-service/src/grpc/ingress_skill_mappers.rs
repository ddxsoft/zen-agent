#[allow(unused_imports)]
use super::*;

pub(super) fn map_gateway_submit_reply(
    result: zen_agent_app::GatewaySubmitPromptResult,
) -> SubmitGatewayPromptReply {
    SubmitGatewayPromptReply {
        session_id: result.session_id,
        task_id: result.task_id,
        task_lifecycle_state: result.task_lifecycle_state,
        created_session: result.created_session,
        applied_skills: result.applied_skills,
    }
}

pub(super) fn map_channel_ingress_reply(
    result: zen_agent_app::ChannelIngressResult,
) -> SubmitChannelIngressReply {
    SubmitChannelIngressReply {
        session_id: result.session_id,
        task_id: result.task_id,
        task_lifecycle_state: result.task_lifecycle_state,
        created_session: result.created_session,
        duplicate_ingress: result.duplicate_ingress,
        binding_state: result.binding_state,
        binding_decision_id: result.binding_decision_id.unwrap_or_default(),
        ingress_diagnostic_id: result.ingress_diagnostic_id.unwrap_or_default(),
        duplicate_reason: result.duplicate_reason.unwrap_or_default(),
    }
}

pub(super) fn map_submit_ingress_error(error: zen_agent_app::SubmitIngressError) -> tonic::Status {
    match error {
        zen_agent_app::SubmitIngressError::Validation(error) => {
            tonic::Status::invalid_argument(error.to_string())
        }
        zen_agent_app::SubmitIngressError::Delegated(error) => {
            let message = error.to_string();
            if message == "gateway not found" || message.starts_with("channel not found:") {
                tonic::Status::not_found(message)
            } else if message == "session interrupted" || message.starts_with("channel disabled:") {
                tonic::Status::failed_precondition(message)
            } else {
                internal_error(error)
            }
        }
    }
}

#[cfg(test)]
mod unified_ingress_status_tests {
    use super::*;

    #[test]
    fn unified_ingress_error_mapping_preserves_status_classes() {
        let validation = map_submit_ingress_error(zen_agent_app::SubmitIngressError::Validation(
            zen_agent_app::SubmitIngressValidationError::UnsupportedIngressKind,
        ));
        assert_eq!(validation.code(), tonic::Code::InvalidArgument);

        let not_found = map_submit_ingress_error(zen_agent_app::SubmitIngressError::Delegated(
            anyhow::anyhow!("channel not found: missing.default"),
        ));
        assert_eq!(not_found.code(), tonic::Code::NotFound);

        let precondition = map_submit_ingress_error(zen_agent_app::SubmitIngressError::Delegated(
            anyhow::anyhow!("session interrupted"),
        ));
        assert_eq!(precondition.code(), tonic::Code::FailedPrecondition);

        let internal = map_submit_ingress_error(zen_agent_app::SubmitIngressError::Delegated(
            anyhow::anyhow!("store unavailable"),
        ));
        assert_eq!(internal.code(), tonic::Code::Internal);
    }
}
pub(super) fn map_submit_prompt_error(error: anyhow::Error) -> tonic::Status {
    if let Some(normalized) = error.downcast_ref::<zen_agent_domain::NormalizedProviderError>() {
        return map_normalized_provider_status(normalized);
    }

    match error.to_string().as_str() {
        "session not found" => tonic::Status::not_found("session not found"),
        "session interrupted" => tonic::Status::failed_precondition("session interrupted"),
        "prompt.turn_id.invalid" => tonic::Status::invalid_argument("prompt.turn_id.invalid"),
        "prompt.turn_id.conflict" => tonic::Status::already_exists("prompt.turn_id.conflict"),
        _ => internal_error(error),
    }
}

pub(super) async fn submit_prompt_with_ingress(
    service: &ControlPlaneGrpc,
    request: SubmitPromptRequest,
    ingress: zen_agent_app::TrustedIngressContext,
) -> Result<tonic::Response<SubmitPromptReply>, tonic::Status> {
    let turn_id = (!request.turn_id.is_empty()).then_some(request.turn_id);
    let applied_skills = request.skill_names.clone();
    let app = service.app.clone();
    // Initial execution has the same lifetime requirement as an approved
    // continuation: accepting a prompt must not bind its task to an RPC waiter.
    let reply = tokio::spawn(async move {
        let session_id = request.session_id;
        let result = app
            .session()
            .submit_prompt_from_ingress(
                zen_agent_app::SubmitPromptInput {
                    session_id: session_id.clone(),
                    turn_id,
                    prompt_text: request.prompt_text,
                    skill_names: request.skill_names,
                },
                ingress,
            )
            .await;
        if result.is_err() {
            tracing::warn!(
                %session_id,
                reason_code = "prompt.execution_failed",
                "prompt operation ended with an error"
            );
        }
        result
    })
    .await
    .map_err(|_| tonic::Status::internal("prompt.execution_worker_failed"))?
    .map_err(map_submit_prompt_error)?;

    Ok(tonic::Response::new(SubmitPromptReply {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        assistant_text: reply.assistant_text,
        runtime_event_count: reply.runtime_event_count as u64,
        last_event_type: reply.last_event_type.unwrap_or_default(),
        task_id: reply.task_id,
        task_lifecycle_state: reply.task_lifecycle_state,
        approval_request_id: reply.approval_request_id.unwrap_or_default(),
        approval_request_state: reply.approval_request_state.unwrap_or_default(),
        background_job_id: reply.background_job_id.unwrap_or_default(),
        background_job_state: reply.background_job_state.unwrap_or_default(),
        applied_skills,
        turn_id: reply.turn_id,
    }))
}

pub(super) fn parse_requested_approval_scope(
    value: i32,
) -> Result<Option<zen_agent_domain::ApprovalScope>, tonic::Status> {
    match ApprovalScopeValue::try_from(value) {
        Ok(ApprovalScopeValue::Unspecified) => Ok(None),
        Ok(ApprovalScopeValue::Once) => Ok(Some(zen_agent_domain::ApprovalScope::Once)),
        Ok(ApprovalScopeValue::Session) => Ok(Some(zen_agent_domain::ApprovalScope::Session)),
        Ok(ApprovalScopeValue::ExactRule) => Ok(Some(zen_agent_domain::ApprovalScope::ExactRule)),
        Err(_) => Err(tonic::Status::invalid_argument(
            "unknown approval_scope is not allowed",
        )),
    }
}

pub(super) fn approval_scope_to_proto(scope: zen_agent_domain::ApprovalScope) -> i32 {
    match scope {
        zen_agent_domain::ApprovalScope::Once => ApprovalScopeValue::Once as i32,
        zen_agent_domain::ApprovalScope::Session => ApprovalScopeValue::Session as i32,
        zen_agent_domain::ApprovalScope::ExactRule => ApprovalScopeValue::ExactRule as i32,
    }
}

pub(super) fn map_cancel_turn_error(error: anyhow::Error) -> tonic::Status {
    let reason = error.to_string();
    match reason.as_str() {
        "session.cancel_turn.invalid_session_id"
        | "session.cancel_turn.invalid_turn_id"
        | "session.cancel_turn.request_id_required"
        | "session.cancel_turn.request_id_too_long"
        | "session.cancel_turn.session_turn_mismatch" => tonic::Status::invalid_argument(reason),
        "prompt.session_quarantined" => tonic::Status::failed_precondition(reason),
        "turn.cancellation.quiescence_deadline_exceeded" => {
            tonic::Status::deadline_exceeded(reason)
        }
        _ => tonic::Status::internal("session.cancel_turn.internal"),
    }
}

pub(super) fn map_app_service_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message == "session not found" {
        return tonic::Status::not_found("session not found");
    }
    if message.starts_with("unsupported session status_filter:") {
        return tonic::Status::invalid_argument(message);
    }

    internal_error(error)
}

pub(super) fn map_start_session_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.starts_with("session.working_directory.") {
        tonic::Status::invalid_argument(message)
    } else {
        internal_error(error)
    }
}

pub(super) fn map_mcp_authorization_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.contains("unknown MCP server") {
        return tonic::Status::not_found("mcp.authorization.server_not_found");
    }
    if message.starts_with("mcp.trust.") || message == "mcp.authorization.metadata_invalid" {
        return tonic::Status::invalid_argument(message);
    }
    if message.starts_with("mcp.authorization.")
        || message == "credential.setup_needed"
        || message == "credential.missing"
    {
        return tonic::Status::failed_precondition(message);
    }
    internal_error(anyhow::anyhow!("mcp.authorization.failed"))
}

pub(super) fn map_skill_catalog_projection(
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

pub(super) fn map_skill_catalog_scope_metadata(
    scope: &zen_agent_app::SkillCatalogScopeMetadata,
) -> zen_agent_proto::control::SkillCatalogScopeMetadata {
    zen_agent_proto::control::SkillCatalogScopeMetadata {
        workspace_id: scope.workspace_id().to_owned(),
        source_roots: scope
            .source_roots()
            .iter()
            .map(
                |root| zen_agent_proto::control::SkillCatalogSourceRootMetadata {
                    source_kind: skill_source_kind_wire(root.source_kind()).to_owned(),
                    root_label: root.root_label().to_owned(),
                },
            )
            .collect(),
        readiness_revision: scope.readiness_revision().to_owned(),
    }
}

pub(super) fn map_skill_authoring_issue(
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
pub(super) fn map_skill_authoring_check_snapshot(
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
pub(super) fn map_skill_authoring_create_snapshot(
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
pub(super) fn map_skill_authoring_dry_run_snapshot(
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
pub(super) fn map_skill_daily_plan_snapshot(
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

pub(super) fn map_skill_daily_action_item(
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
pub(super) fn map_skill_recommendation_snapshot(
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

pub(super) fn map_skill_preview_snapshot(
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
            source_kind: identity.source_kind().to_owned(),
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
            scan_verdict: diagnostics.scan_verdict().to_owned(),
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

pub(super) fn map_skill_recommendation_entry(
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
pub(super) fn map_skill_catalog_entry(
    entry: &zen_agent_app::SkillCatalogEntrySnapshot,
) -> zen_agent_proto::control::SkillCatalogEntry {
    zen_agent_proto::control::SkillCatalogEntry {
        identity: Some(map_skill_catalog_entry_identity(entry.identity())),
        display_name: entry.display_name().to_owned(),
        description: entry.description().to_owned(),
        category: entry.category().to_owned(),
        tags: entry.tags().to_vec(),
        format: skill_format_wire(entry.format()).to_owned(),
        runtime_state: entry.runtime_state().to_owned(),
        scan_verdict: skill_scan_verdict_wire(entry.scan_verdict()).to_owned(),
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
    }
}

pub(super) fn map_skill_catalog_entry_identity(
    identity: &zen_agent_app::SkillCatalogEntryIdentitySnapshot,
) -> zen_agent_proto::control::SkillCatalogEntryIdentity {
    zen_agent_proto::control::SkillCatalogEntryIdentity {
        source_kind: skill_source_kind_wire(identity.source_kind()).to_owned(),
        root_label: identity.root_label().to_owned(),
        relative_package_path: identity
            .relative_package_path()
            .unwrap_or_default()
            .to_owned(),
        stable_name: identity.stable_name().to_owned(),
    }
}

pub(super) fn map_skill_catalog_source_identity(
    identity: &zen_agent_app::SkillCatalogSourceIdentitySnapshot,
) -> zen_agent_proto::control::SkillCatalogSourceIdentity {
    zen_agent_proto::control::SkillCatalogSourceIdentity {
        source_kind: skill_source_kind_wire(identity.source_kind()).to_owned(),
        root_label: identity.root_label().to_owned(),
        relative_package_path: identity
            .relative_package_path()
            .unwrap_or_default()
            .to_owned(),
    }
}

pub(super) fn map_skill_catalog_diagnostics(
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

pub(super) fn map_skill_catalog_readiness(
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

pub(super) fn map_skill_catalog_effectiveness(
    effectiveness: &zen_agent_app::SkillCatalogEffectivenessSummarySnapshot,
) -> zen_agent_proto::control::SkillCatalogEffectivenessSummary {
    zen_agent_proto::control::SkillCatalogEffectivenessSummary {
        posture: effectiveness.posture().to_owned(),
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

pub(super) fn map_skill_effectiveness_feedback_snapshot(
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
        posture: snapshot.posture.as_str().to_owned(),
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

pub(super) fn map_skill_feedback_evidence(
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

pub(super) fn map_skill_catalog_lifecycle(
    lifecycle: &zen_agent_app::SkillCatalogLifecycleSummarySnapshot,
) -> zen_agent_proto::control::SkillCatalogLifecycleSummary {
    zen_agent_proto::control::SkillCatalogLifecycleSummary {
        has_registry_entry: lifecycle.has_registry_entry(),
        has_active_version: lifecycle.has_active_version(),
        rollback_available: lifecycle.rollback_available(),
        readiness_posture: lifecycle.readiness_posture().to_owned(),
    }
}

pub(super) fn skill_source_kind_wire(kind: &zen_agent_domain::SkillPackageSourceKind) -> &'static str {
    match kind {
        zen_agent_domain::SkillPackageSourceKind::Workspace => "workspace",
        zen_agent_domain::SkillPackageSourceKind::Profile => "profile",
        zen_agent_domain::SkillPackageSourceKind::Static => "static",
    }
}

pub(super) fn skill_format_wire(format: &zen_agent_domain::SkillPackageFormat) -> &'static str {
    match format {
        zen_agent_domain::SkillPackageFormat::DirectorySkillPackage => "directory_skill_package",
        zen_agent_domain::SkillPackageFormat::LegacyJsonDescriptor => "legacy_json_descriptor",
        zen_agent_domain::SkillPackageFormat::StaticCompatibility => "static_compatibility",
    }
}

pub(super) fn skill_scan_verdict_wire(verdict: &zen_agent_domain::SkillPackageScanVerdict) -> &'static str {
    match verdict {
        zen_agent_domain::SkillPackageScanVerdict::Allow => "allow",
        zen_agent_domain::SkillPackageScanVerdict::Warn => "warn",
        zen_agent_domain::SkillPackageScanVerdict::Block => "block",
    }
}

pub(super) fn map_explicit_skill_feedback_error(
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

pub(super) fn map_skill_effectiveness_read_error(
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

pub(super) fn map_skill_catalog_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.starts_with("skill catalog entry not found:") {
        return tonic::Status::not_found(message);
    }
    internal_error(error)
}

pub(super) fn map_skill_authoring_error(error: anyhow::Error) -> tonic::Status {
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
pub(super) fn map_skill_daily_plan_error(error: anyhow::Error) -> tonic::Status {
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
pub(super) fn map_skill_recommendation_error(error: anyhow::Error) -> tonic::Status {
    if let Some(validation) =
        error.downcast_ref::<zen_agent_app::SkillRecommendationValidationError>()
    {
        return tonic::Status::invalid_argument(validation.to_string());
    }
    internal_error(error)
}
pub(super) fn map_skill_preview_error(error: zen_agent_app::SkillPreviewServiceError) -> tonic::Status {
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

pub(super) fn parse_session_skill_decision(
    value: &str,
) -> Result<zen_agent_app::ResolveSkillAttachmentProposalDecision, tonic::Status> {
    match value {
        "accept" => Ok(zen_agent_app::ResolveSkillAttachmentProposalDecision::Accept),
        "reject" => Ok(zen_agent_app::ResolveSkillAttachmentProposalDecision::Reject),
        _ => Err(tonic::Status::invalid_argument(
            "invalid session skill decision",
        )),
    }
}

pub(super) fn parse_session_skill_operator_source(
    value: &str,
) -> Result<zen_agent_app::SessionSkillOperatorSource, tonic::Status> {
    match value {
        "operator_cli" => Ok(zen_agent_app::SessionSkillOperatorSource::Cli),
        "operator_tui" => Ok(zen_agent_app::SessionSkillOperatorSource::Tui),
        "operator_api" => Ok(zen_agent_app::SessionSkillOperatorSource::Api),
        _ => Err(tonic::Status::invalid_argument(
            "invalid session skill operator source",
        )),
    }
}

pub(super) fn map_session_skill_attachment_error(
    error: zen_agent_app::SessionSkillAttachmentServiceError,
) -> tonic::Status {
    use zen_agent_app::SessionSkillAttachmentServiceErrorKind;
    match error.kind() {
        SessionSkillAttachmentServiceErrorKind::InvalidArgument => {
            tonic::Status::invalid_argument("invalid session skill request")
        }
        SessionSkillAttachmentServiceErrorKind::NotFound => {
            tonic::Status::not_found("session skill resource not found")
        }
        SessionSkillAttachmentServiceErrorKind::Conflict => {
            tonic::Status::aborted("session skill state conflict")
        }
        SessionSkillAttachmentServiceErrorKind::Unavailable => {
            tonic::Status::unavailable("session skill state unavailable")
        }
        SessionSkillAttachmentServiceErrorKind::Internal => {
            tonic::Status::internal("session skill operation failed")
        }
    }
}

pub(super) fn map_session_skill_state_snapshot(
    snapshot: &zen_agent_app::SessionSkillStateSnapshot,
) -> zen_agent_proto::control::SessionSkillStateSnapshot {
    zen_agent_proto::control::SessionSkillStateSnapshot {
        session_id: snapshot.session_id().to_owned(),
        revision: snapshot.revision(),
        active: snapshot
            .active()
            .iter()
            .map(
                |attachment| zen_agent_proto::control::SessionSkillAttachmentSnapshot {
                    stable_skill_name: attachment.stable_skill_name().to_owned(),
                    content_identity_digest: attachment.content_identity_digest().to_owned(),
                    proposal_id: attachment.proposal_id().map(str::to_owned),
                    attached_by: attachment.attached_by().to_owned(),
                    attached_at_unix_secs: attachment.attached_at_unix_secs(),
                },
            )
            .collect(),
        pending: snapshot
            .pending()
            .iter()
            .map(map_session_skill_pending_proposal_snapshot)
            .collect(),
        updated_at_unix_secs: snapshot.updated_at_unix_secs(),
    }
}

pub(super) fn map_session_skill_pending_proposal_snapshot(
    proposal: &zen_agent_app::SessionSkillPendingProposalSnapshot,
) -> zen_agent_proto::control::SessionSkillPendingProposalSnapshot {
    zen_agent_proto::control::SessionSkillPendingProposalSnapshot {
        proposal_id: proposal.proposal_id().to_owned(),
        stable_skill_name: proposal.stable_skill_name().to_owned(),
        status: proposal.status().to_owned(),
        content_identity_digest: proposal.content_identity_digest().to_owned(),
        created_at_unix_secs: proposal.created_at_unix_secs(),
        expires_at_unix_secs: proposal.expires_at_unix_secs(),
        reason_codes: proposal.reason_codes().to_vec(),
    }
}

pub(super) fn map_session_skill_mutation_snapshot(
    snapshot: &zen_agent_app::SessionSkillMutationSnapshot,
) -> zen_agent_proto::control::SessionSkillMutationSnapshot {
    zen_agent_proto::control::SessionSkillMutationSnapshot {
        posture: snapshot.posture().to_owned(),
        reason_code: snapshot.reason_code().to_owned(),
        next_action: snapshot.next_action().to_owned(),
        human_summary: snapshot.human_summary().to_owned(),
        state: Some(map_session_skill_state_snapshot(snapshot.state())),
        proposal: snapshot
            .proposal()
            .map(map_session_skill_pending_proposal_snapshot),
    }
}
pub(super) fn map_skill_package_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.starts_with("skill package not found") || message == "skill package file not found" {
        return tonic::Status::not_found(message);
    }
    if message.contains("skill package file path")
        || message.contains("escapes package root")
        || message.contains("not a file")
    {
        return tonic::Status::invalid_argument(message);
    }
    internal_error(error)
}

pub(super) fn map_remote_registry_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.contains("not found") {
        return tonic::Status::invalid_argument(message);
    }
    if message.contains("no cached remote registry refresh evidence")
        || message.contains("adapter not configured")
        || message.contains("store not configured")
        || message.contains("not pending")
        || message.contains("staging is deferred")
    {
        return tonic::Status::failed_precondition(message);
    }
    internal_error(error)
}

pub(super) fn map_skill_lifecycle_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.contains("not found") || message.contains("not viewable") {
        return tonic::Status::not_found("skill lifecycle target not found");
    }
    if message.contains("already exists") {
        return tonic::Status::already_exists("skill package export target already exists");
    }
    if message.contains("no active version")
        || message.contains("is not ACTIVE")
        || message.contains("only ACCEPTED")
    {
        return tonic::Status::failed_precondition(message);
    }
    if message.contains("blocked")
        || message.contains("export directory")
        || message.contains("escapes skills root")
    {
        return tonic::Status::invalid_argument(message);
    }
    internal_error(error)
}

pub(super) fn map_stewardship_error(error: anyhow::Error) -> tonic::Status {
    match error.to_string().as_str() {
        "stewardship goal not found" => tonic::Status::not_found("stewardship goal not found"),
        "follow-up task not found" => tonic::Status::not_found("follow-up task not found"),
        "session not found" => tonic::Status::not_found("session not found"),
        "task not found" => tonic::Status::not_found("task not found"),
        "stewardship goal is not active" => {
            tonic::Status::failed_precondition("stewardship goal is not active")
        }
        "follow-up does not belong to stewardship goal" => {
            tonic::Status::invalid_argument("follow-up does not belong to stewardship goal")
        }
        _ => internal_error(error),
    }
}

pub(super) fn limit_or_default(limit: u32, default: usize) -> usize {
    if limit == 0 {
        default
    } else {
        limit as usize
    }
}

pub(super) fn optional_non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

pub(super) fn optional_non_blank(value: String) -> Option<String> {
    (!value.trim().is_empty()).then_some(value)
}

pub(super) fn parse_managed_runtime_kind(value: &str) -> anyhow::Result<ManagedRuntimeKind> {
    match value {
        "node" => Ok(ManagedRuntimeKind::Node),
        "python" => Ok(ManagedRuntimeKind::Python),
        _ => Err(anyhow::anyhow!(
            "unsupported managed runtime kind `{value}`"
        )),
    }
}

pub(super) fn managed_runtime_bootstrap_evidence_json(
    evidence: &RuntimeBootstrapEvidence,
) -> serde_json::Result<String> {
    serde_json::to_string(&serde_json::json!({
        "runtime_kind": evidence.runtime_kind.as_str(),
        "required_version": evidence.required_version,
        "resolved_version": evidence.resolved_version,
        "state": evidence.state.as_str(),
        "source": evidence.source.as_str(),
        "cache_key": evidence.cache_key,
        "checksum_state": evidence.checksum_state,
        "download_source_label": evidence.download_source_label,
        "path_label": evidence.path_label,
        "reason_code": evidence.reason_code.as_str(),
        "operator_hint": evidence.operator_hint,
        "side_effects": evidence.side_effects.as_str(),
    }))
}

pub(super) fn managed_runtime_resolution_evidence_json(
    evidence: &RuntimeResolutionEvidence,
) -> serde_json::Result<String> {
    serde_json::to_string(&serde_json::json!({
        "runtime_kind": evidence.runtime_kind.as_str(),
        "required_version": evidence.required_version,
        "resolved_version": evidence.resolved_version,
        "state": evidence.state.as_str(),
        "source": evidence.source.as_str(),
        "cache_key": evidence.cache_key,
        "checksum_state": evidence.checksum_state,
        "download_source_label": evidence.download_source_label,
        "path_label": evidence.path_label,
        "reason_code": evidence.reason_code.as_str(),
        "operator_hint": evidence.operator_hint,
        "side_effects": evidence.side_effects.as_str(),
    }))
}

pub(super) fn map_managed_runtime_status_snapshot(
    snapshot: zen_agent_app::ManagedRuntimeStatusSnapshot,
) -> ProtoManagedRuntimeStatusSnapshot {
    let latest = snapshot.latest_bootstrap;
    ProtoManagedRuntimeStatusSnapshot {
        runtime_kind: snapshot.runtime_kind,
        enabled: snapshot.enabled,
        required_version: snapshot.required_version,
        resolution_state: snapshot.resolution_state,
        resolution_source: snapshot.resolution_source,
        reason_code: snapshot.reason_code,
        resolved_version: snapshot.resolved_version,
        path_label: snapshot.path_label,
        cache_key: snapshot.cache_key,
        checksum_state: snapshot.checksum_state,
        download_source_label: snapshot.download_source_label,
        operator_hint: snapshot.operator_hint,
        side_effects: snapshot.side_effects,
        latest_bootstrap_state: latest.as_ref().map(|bootstrap| bootstrap.state.clone()),
        latest_bootstrap_reason_code: latest
            .as_ref()
            .map(|bootstrap| bootstrap.reason_code.clone()),
        latest_bootstrap_source: latest.as_ref().map(|bootstrap| bootstrap.source.clone()),
        latest_bootstrap_cache_key: latest
            .as_ref()
            .and_then(|bootstrap| bootstrap.cache_key.clone()),
        latest_bootstrap_checksum_state: latest
            .as_ref()
            .and_then(|bootstrap| bootstrap.checksum_state.clone()),
        latest_bootstrap_download_source_label: latest
            .as_ref()
            .and_then(|bootstrap| bootstrap.download_source_label.clone()),
        latest_bootstrap_path_label: latest.and_then(|bootstrap| bootstrap.path_label),
    }
}

pub(super) fn map_runtime_source_policy_snapshot(
    policy_id: &str,
    policy: RuntimeSourcePolicy,
) -> RuntimeSourcePolicySnapshot {
    RuntimeSourcePolicySnapshot {
        policy_id: policy_id.to_owned(),
        enabled: policy.enabled,
        offline_mode: policy.offline_mode,
        rules: policy
            .allowlist
            .into_iter()
            .map(|rule| RuntimeSourcePolicyRuleSnapshot {
                source_label: rule.source_label,
                url_prefix: rule.url_prefix,
                required_checksum: rule.required_checksum,
                supported_platforms: rule.supported_platforms,
            })
            .collect(),
    }
}

pub(super) fn map_runtime_cache_entry_snapshot(
    entry: RuntimeCacheEntrySnapshot,
) -> ProtoRuntimeCacheEntrySnapshot {
    ProtoRuntimeCacheEntrySnapshot {
        runtime_kind: entry.runtime_kind.as_str().to_owned(),
        cache_key: entry.cache_key,
        required_version: entry.required_version,
        resolved_version: entry.resolved_version,
        manifest_status: entry.manifest_status.as_str().to_owned(),
        verification_state: entry
            .verification_state
            .map(|state| state.as_str().to_owned()),
        checksum_state: entry.checksum_state,
        source_label: entry.source_label,
        path_label: entry.path_label,
        reason_code: entry.reason_code.as_str().to_owned(),
        operator_hint: entry.operator_hint,
    }
}

pub(super) fn map_runtime_cache_prune_proposal(
    proposal: RuntimeCachePruneProposal,
) -> RuntimeCachePruneProposalSnapshot {
    RuntimeCachePruneProposalSnapshot {
        proposal_id: proposal.proposal_id,
        dry_run: proposal.dry_run,
        entries: proposal
            .entries
            .into_iter()
            .map(map_runtime_cache_entry_snapshot)
            .collect(),
        reason_code: proposal.reason_code.as_str().to_owned(),
        requires_operator_intent: proposal.requires_operator_intent,
    }
}

pub(super) fn map_runtime_cache_cleanup_evidence(
    evidence: RuntimeCacheCleanupEvidence,
) -> RuntimeCacheCleanupEvidenceSnapshot {
    RuntimeCacheCleanupEvidenceSnapshot {
        proposal_id: evidence.proposal_id,
        applied: evidence.applied,
        deleted_cache_keys: evidence.deleted_cache_keys,
        skipped_cache_keys: evidence.skipped_cache_keys,
        reason_code: evidence.reason_code.as_str().to_owned(),
        operator_hint: evidence.operator_hint,
    }
}

pub(super) fn runtime_cache_prune_proposal_from_proto(
    proposal: RuntimeCachePruneProposalSnapshot,
) -> Result<RuntimeCachePruneProposal, tonic::Status> {
    Ok(RuntimeCachePruneProposal {
        proposal_id: proposal.proposal_id,
        dry_run: proposal.dry_run,
        entries: proposal
            .entries
            .into_iter()
            .map(runtime_cache_entry_from_proto)
            .collect::<Result<Vec<_>, _>>()?,
        reason_code: parse_runtime_cache_reason_code(&proposal.reason_code)?,
        requires_operator_intent: proposal.requires_operator_intent,
    })
}

pub(super) fn runtime_cache_entry_from_proto(
    entry: ProtoRuntimeCacheEntrySnapshot,
) -> Result<RuntimeCacheEntrySnapshot, tonic::Status> {
    Ok(RuntimeCacheEntrySnapshot {
        runtime_kind: parse_managed_runtime_kind(&entry.runtime_kind).map_err(internal_error)?,
        cache_key: entry.cache_key,
        required_version: entry.required_version,
        resolved_version: entry.resolved_version,
        manifest_status: parse_runtime_cache_manifest_status(&entry.manifest_status)?,
        verification_state: entry
            .verification_state
            .as_deref()
            .map(parse_runtime_cache_verification_state)
            .transpose()?,
        checksum_state: entry.checksum_state,
        source_label: entry.source_label,
        path_label: entry.path_label,
        reason_code: parse_runtime_cache_reason_code(&entry.reason_code)?,
        operator_hint: entry.operator_hint,
    })
}

pub(super) fn parse_runtime_cache_manifest_status(
    value: &str,
) -> Result<RuntimeCacheManifestStatus, tonic::Status> {
    match value {
        "present" => Ok(RuntimeCacheManifestStatus::Present),
        "missing" => Ok(RuntimeCacheManifestStatus::Missing),
        "corrupt" => Ok(RuntimeCacheManifestStatus::Corrupt),
        "incompatible" => Ok(RuntimeCacheManifestStatus::Incompatible),
        _ => Err(tonic::Status::invalid_argument(
            "unsupported runtime cache manifest status",
        )),
    }
}

pub(super) fn parse_runtime_cache_verification_state(
    value: &str,
) -> Result<RuntimeCacheVerificationState, tonic::Status> {
    match value {
        "verified" => Ok(RuntimeCacheVerificationState::Verified),
        "checksum_missing" => Ok(RuntimeCacheVerificationState::ChecksumMissing),
        "checksum_mismatch" => Ok(RuntimeCacheVerificationState::ChecksumMismatch),
        "version_mismatch" => Ok(RuntimeCacheVerificationState::VersionMismatch),
        "executable_missing" => Ok(RuntimeCacheVerificationState::ExecutableMissing),
        "manifest_corrupt" => Ok(RuntimeCacheVerificationState::ManifestCorrupt),
        _ => Err(tonic::Status::invalid_argument(
            "unsupported runtime cache verification state",
        )),
    }
}

pub(super) fn parse_runtime_cache_reason_code(
    value: &str,
) -> Result<RuntimeCacheLifecycleReasonCode, tonic::Status> {
    match value {
        "runtime.cache.present" => Ok(RuntimeCacheLifecycleReasonCode::Present),
        "runtime.cache.missing" => Ok(RuntimeCacheLifecycleReasonCode::Missing),
        "runtime.cache.corrupt_manifest" => Ok(RuntimeCacheLifecycleReasonCode::CorruptManifest),
        "runtime.cache.orphan" => Ok(RuntimeCacheLifecycleReasonCode::Orphan),
        "runtime.cache.stale" => Ok(RuntimeCacheLifecycleReasonCode::Stale),
        "runtime.cache.checksum_verified" => Ok(RuntimeCacheLifecycleReasonCode::ChecksumVerified),
        "runtime.cache.checksum_mismatch" => Ok(RuntimeCacheLifecycleReasonCode::ChecksumMismatch),
        "runtime.cache.cleanup_proposed" => Ok(RuntimeCacheLifecycleReasonCode::CleanupProposed),
        "runtime.cache.cleanup_applied" => Ok(RuntimeCacheLifecycleReasonCode::CleanupApplied),
        "runtime.cache.cleanup_rejected" => Ok(RuntimeCacheLifecycleReasonCode::CleanupRejected),
        "runtime.cache.cleanup_noop" => Ok(RuntimeCacheLifecycleReasonCode::CleanupNoop),
        _ => Err(tonic::Status::invalid_argument(
            "unsupported runtime cache reason code",
        )),
    }
}

pub(super) fn dependency_declaration_from_request(
    request: InspectDependencyPreparationRequest,
) -> Result<DependencyPreparationDeclaration, tonic::Status> {
    dependency_declaration_from_values(
        &request.manager,
        request.manifest_path_label,
        request.lockfile_path_label,
        request.dependency_root_label,
    )
}

pub(super) fn dependency_declaration_from_values(
    manager: &str,
    manifest_path_label: String,
    lockfile_path_label: Option<String>,
    dependency_root_label: Option<String>,
) -> Result<DependencyPreparationDeclaration, tonic::Status> {
    let manager = match manager.trim().to_ascii_lowercase().as_str() {
        "npm" => DependencyManagerKind::Npm,
        "pip" => DependencyManagerKind::Pip,
        _ => {
            return Err(tonic::Status::invalid_argument(
                "unsupported dependency manager",
            ));
        }
    };
    Ok(DependencyPreparationDeclaration {
        manager,
        manifest_path_label,
        lockfile_path_label,
        dependency_root_label,
    })
}

pub(super) fn parse_dependency_review_decision(
    decision: &str,
) -> Result<DependencyPreparationReviewDecision, tonic::Status> {
    match decision.trim().to_ascii_lowercase().as_str() {
        "approve" | "approved" => Ok(DependencyPreparationReviewDecision::Approved),
        "reject" | "rejected" => Ok(DependencyPreparationReviewDecision::Rejected),
        _ => Err(tonic::Status::invalid_argument(
            "dependency review decision must be approve or reject",
        )),
    }
}

pub(super) fn map_dependency_preparation_snapshot(
    snapshot: zen_agent_domain::DependencyPreparationSnapshot,
) -> ProtoDependencyPreparationSnapshot {
    ProtoDependencyPreparationSnapshot {
        manager: snapshot.manager.as_str().to_owned(),
        state: snapshot.state.as_str().to_owned(),
        reason_code: snapshot.reason_code.as_str().to_owned(),
        manifest_path_label: snapshot.manifest_path_label,
        lockfile_path_label: snapshot.lockfile_path_label,
        dependency_root_label: snapshot.dependency_root_label,
        operator_hint: snapshot.operator_hint,
    }
}

pub(super) fn map_dependency_preparation_proposal(
    proposal: DependencyPreparationProposal,
) -> DependencyPreparationProposalSnapshot {
    DependencyPreparationProposalSnapshot {
        proposal_id: proposal.proposal_id,
        manager: proposal.manager.as_str().to_owned(),
        state: proposal.state.as_str().to_owned(),
        reason_code: proposal.reason_code.as_str().to_owned(),
        command: Some(DependencyPreparationCommandPreviewSnapshot {
            executable: proposal.command_preview.executable,
            args: proposal.command_preview.args,
            working_dir_label: proposal.command_preview.working_dir_label,
        }),
        workspace_impact_summary: proposal.workspace_impact_summary,
        required_sandbox_capabilities: proposal.required_sandbox_capabilities,
        requires_approval: proposal.requires_approval,
        run_policy: proposal.run_policy.as_str().to_owned(),
        review_decision: proposal
            .review_decision
            .map(|decision| decision.as_str().to_owned()),
    }
}

pub(super) fn parse_rfc3339(value: &str) -> anyhow::Result<OffsetDateTime> {
    Ok(OffsetDateTime::parse(
        value,
        &time::format_description::well_known::Rfc3339,
    )?)
}

pub(super) fn map_approval_error(error: anyhow::Error) -> tonic::Status {
    match error.to_string().as_str() {
        "team.approval.denied" | "team.approval.self_forbidden"
        | "team.approval.maintainer_required" | "team.approval.actor_required"
        | "team.execution.denied" => tonic::Status::permission_denied("approval decision denied"),
        "approval request not found" => tonic::Status::not_found("approval request not found"),
        "approval request already resolved" => {
            tonic::Status::failed_precondition("approval request already resolved")
        }
        "approval.request.conflict" => {
            tonic::Status::failed_precondition("approval.request.conflict")
        }
        "approval.correlation.partial" => {
            tonic::Status::invalid_argument("approval.correlation.partial")
        }
        "approval.correlation.mismatch" => {
            tonic::Status::failed_precondition("approval.correlation.mismatch")
        }
        "unsupported approval decision" => {
            tonic::Status::invalid_argument("unsupported approval decision")
        }
        "approval.scope.explicit_with_legacy_remember" | "approval.scope.unavailable" => {
            tonic::Status::invalid_argument(error.to_string())
        }
        _ => internal_error(error),
    }
}

