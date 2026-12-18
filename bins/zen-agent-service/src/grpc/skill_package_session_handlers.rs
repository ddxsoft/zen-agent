use super::*;
use zen_agent_proto::control::{
    SkillFeedbackPolarityKind, SkillRuntimeStateKind, SkillScanVerdictKind,
};

impl ControlPlaneGrpc {
    pub(super) async fn handle_prepare_skill_use(
        &self,
        request: tonic::Request<zen_agent_proto::control::PrepareSkillUseRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::PrepareSkillUseReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .prepare_skill_use(zen_agent_app::PrepareSkillUseRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                operator_source: parse_session_skill_operator_source(&request.operator_source)?,
            })
            .await
            .map_err(skill_usage::map_usage_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::PrepareSkillUseReply {
                snapshot: Some(skill_usage::map_skill_use_review_snapshot(&snapshot)),
            },
        ))
    }

    pub(super) async fn handle_confirm_skill_use(
        &self,
        request: tonic::Request<zen_agent_proto::control::ConfirmSkillUseRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ConfirmSkillUseReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .confirm_skill_use(zen_agent_app::ConfirmSkillUseRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                proposal_id: request.proposal_id,
                expected_revision: request.expected_revision,
                operator_source: parse_session_skill_operator_source(&request.operator_source)?,
            })
            .await
            .map_err(skill_usage::map_usage_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::ConfirmSkillUseReply {
                snapshot: Some(skill_usage::map_skill_use_mutation_snapshot(&snapshot)),
            },
        ))
    }

    pub(super) async fn handle_list_skill_packages(
        &self,
        _request: tonic::Request<ListSkillPackagesRequest>,
    ) -> Result<tonic::Response<ListSkillPackagesReply>, tonic::Status> {
        let packages = self
            .app
            .extensions()
            .list_skill_packages()
            .await
            .map_err(map_skill_package_error)?;
        Ok(tonic::Response::new(ListSkillPackagesReply {
            packages: packages
                .into_iter()
                .map(|package| SkillPackageSummary {
                    manifest_sha256: package.manifest_sha256,
                    name: package.name,
                    description: package.description,
                    version: package.version,
                    category: package.category,
                    tags: package.tags,
                    source: package.source,
                    format: package.format,
                    runtime_state: SkillRuntimeStateKind::from_code(&package.runtime_state)
                        .unwrap_or_default() as i32,
                    disabled_reason: package.disabled_reason.unwrap_or_default(),
                    scan_verdict: SkillScanVerdictKind::from_code(
                        &package.scan_verdict.to_ascii_lowercase(),
                    )
                    .unwrap_or_default() as i32,
                    is_attachable: package.is_attachable,
                    readiness_state: package.readiness_state,
                    linked_file_count: package.linked_file_count,
                    latest_evidence_kind: package.latest_evidence_kind.unwrap_or_default(),
                    latest_evidence_reason_code: package
                        .latest_evidence_reason_code
                        .unwrap_or_default(),
                    latest_evidence_reason: package.latest_evidence_reason.unwrap_or_default(),
                    reason_code: package.reason_code,
                    attach_decision: package.attach_decision,
                    script_warning_count: package.script_warning_count,
                    unsafe_linked_file_count: package.unsafe_linked_file_count,
                    oversized_linked_file_count: package.oversized_linked_file_count,
                    redaction_marker: package.redaction_marker,
                    authoring_status: package.authoring_status,
                    authoring_issue_count: package.authoring_issue_count as u32,
                    authoring_error_count: package.authoring_error_count as u32,
                    authoring_warning_count: package.authoring_warning_count as u32,
                })
                .collect(),
        }))
    }

    pub(super) async fn handle_inspect_skill_package(
        &self,
        request: tonic::Request<InspectSkillPackageRequest>,
    ) -> Result<tonic::Response<InspectSkillPackageReply>, tonic::Status> {
        let package = self
            .app
            .extensions()
            .inspect_skill_package(request.into_inner().skill_name)
            .await
            .map_err(map_skill_package_error)?;
        Ok(tonic::Response::new(InspectSkillPackageReply {
            package: Some(SkillPackageInspectSnapshot {
                name: package.name,
                description: package.description,
                version: package.version,
                category: package.category,
                tags: package.tags,
                source: package.source,
                format: package.format,
                runtime_state: SkillRuntimeStateKind::from_code(&package.runtime_state)
                    .unwrap_or_default() as i32,
                disabled_reason: package.disabled_reason.unwrap_or_default(),
                platforms: package.platforms,
                requires_toolsets: package.requires_toolsets,
                fallback_for_toolsets: package.fallback_for_toolsets,
                requires_tools: package.requires_tools,
                fallback_for_tools: package.fallback_for_tools,
                required_environment_variables: package.required_environment_variables,
                required_config_keys: package.required_config_keys,
                scan_verdict: SkillScanVerdictKind::from_code(
                    &package.scan_verdict.to_ascii_lowercase(),
                )
                .unwrap_or_default() as i32,
                scan_reasons: package.scan_reasons,
                is_attachable: package.is_attachable,
                linked_files: package
                    .linked_files
                    .into_iter()
                    .map(|file| SkillPackageLinkedFile {
                        relative_path: file.relative_path,
                        kind: file.kind,
                        size_bytes: file.size_bytes,
                        scan_state: file.scan_state,
                        reasons: file.reasons,
                    })
                    .collect(),
                latest_evidence_kind: package.latest_evidence_kind.unwrap_or_default(),
                latest_evidence_reason_code: package
                    .latest_evidence_reason_code
                    .unwrap_or_default(),
                latest_evidence_reason: package.latest_evidence_reason.unwrap_or_default(),
                reason_code: package.reason_code,
                attach_decision: package.attach_decision,
                script_warning_count: package.script_warning_count,
                unsafe_linked_file_count: package.unsafe_linked_file_count,
                oversized_linked_file_count: package.oversized_linked_file_count,
                redaction_marker: package.redaction_marker,
                authoring_diagnostics: package.authoring_diagnostics.map(|diagnostics| {
                    SkillAuthoringDiagnostics {
                        skill_name: diagnostics.skill_name,
                        package_path: diagnostics.package_path,
                        status: diagnostics.status,
                        issue_count: diagnostics.issue_count as u32,
                        issues: diagnostics
                            .issues
                            .into_iter()
                            .map(|issue| SkillAuthoringDiagnosticIssue {
                                severity: issue.severity,
                                reason_code: issue.reason_code,
                                source: issue.source.unwrap_or_default(),
                                message: issue.message,
                                next_action: issue.next_action,
                            })
                            .collect(),
                    }
                }),
            }),
        }))
    }

    pub(super) async fn handle_view_skill_package_file(
        &self,
        request: tonic::Request<ViewSkillPackageFileRequest>,
    ) -> Result<tonic::Response<ViewSkillPackageFileReply>, tonic::Status> {
        let request = request.into_inner();
        let view = self
            .app
            .extensions()
            .view_skill_package_file(request.skill_name, request.relative_path)
            .await
            .map_err(map_skill_package_error)?;
        Ok(tonic::Response::new(ViewSkillPackageFileReply {
            skill_name: view.skill_name,
            relative_path: view.relative_path,
            content: view.content,
            size_bytes: view.size_bytes,
            truncated: view.truncated,
        }))
    }

    pub(super) async fn handle_set_skill_package_state(
        &self,
        request: tonic::Request<SetSkillPackageStateRequest>,
    ) -> Result<tonic::Response<SetSkillPackageStateReply>, tonic::Status> {
        let request = request.into_inner();
        let state = match request.runtime_state() {
            SkillRuntimeStateKind::Enabled => {
                self.app
                    .extensions()
                    .enable_skill_package(request.skill_name)
                    .await
            }
            SkillRuntimeStateKind::Disabled => {
                self.app
                    .extensions()
                    .disable_skill_package(
                        request.skill_name,
                        (!request.disabled_reason.is_empty()).then_some(request.disabled_reason),
                    )
                    .await
            }
            _ => {
                return Err(tonic::Status::invalid_argument(
                    "unknown skill package state",
                ));
            }
        }
        .map_err(map_skill_package_error)?;

        Ok(tonic::Response::new(SetSkillPackageStateReply {
            skill_name: state.skill_name,
            runtime_state: SkillRuntimeStateKind::from_code(&state.runtime_state)
                .unwrap_or_default() as i32,
            disabled_reason: state.disabled_reason.unwrap_or_default(),
            updated_at: state.updated_at.unwrap_or_default(),
        }))
    }

    pub(super) async fn handle_explain_skill_package(
        &self,
        request: tonic::Request<ExplainSkillPackageRequest>,
    ) -> Result<tonic::Response<ExplainSkillPackageReply>, tonic::Status> {
        let explanation = self
            .app
            .extensions()
            .explain_skill_package(request.into_inner().skill_name)
            .await
            .map_err(map_skill_package_error)?;
        Ok(tonic::Response::new(ExplainSkillPackageReply {
            skill_name: explanation.skill_name,
            runtime_state: SkillRuntimeStateKind::from_code(&explanation.runtime_state)
                .unwrap_or_default() as i32,
            attach_decision: explanation.attach_decision,
            reason_code: explanation.reason_code,
            reason: explanation.reason,
            scan_verdict: SkillScanVerdictKind::from_code(
                &explanation.scan_verdict.to_ascii_lowercase(),
            )
            .unwrap_or_default() as i32,
            disabled_reason: explanation.disabled_reason.unwrap_or_default(),
            latest_evidence_kind: explanation.latest_evidence_kind.unwrap_or_default(),
            latest_evidence_reason_code: explanation
                .latest_evidence_reason_code
                .unwrap_or_default(),
            latest_evidence_reason: explanation.latest_evidence_reason.unwrap_or_default(),
        }))
    }

    pub(super) async fn handle_explain_skill_catalog(
        &self,
        request: tonic::Request<zen_agent_proto::control::ExplainSkillCatalogRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ExplainSkillCatalogReply>, tonic::Status>
    {
        let request = request.into_inner();
        let explained = self
            .app
            .extensions()
            .explain_skill_catalog(zen_agent_app::ExplainSkillCatalogRequest {
                skill_name: request.skill_name,
                refresh: request.refresh,
            })
            .await
            .map_err(map_skill_catalog_error)?;
        let generated_at = explained
            .generated_at()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| {
                tonic::Status::internal(format!("skill catalog timestamp format failed: {error}"))
            })?;
        let scope = explained.scope().to_metadata();
        Ok(tonic::Response::new(
            zen_agent_proto::control::ExplainSkillCatalogReply {
                entry: Some(map_skill_catalog_entry(explained.entry())),
                scope: Some(map_skill_catalog_scope_metadata(&scope)),
                generated_at,
            },
        ))
    }

    pub(super) async fn handle_preview_skill_for_session(
        &self,
        request: tonic::Request<zen_agent_proto::control::PreviewSkillForSessionRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::PreviewSkillForSessionReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .preview_skill_for_session(zen_agent_app::PreviewSkillForSessionRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                intent_summary: request.intent_summary,
            })
            .await
            .map_err(map_skill_preview_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::PreviewSkillForSessionReply {
                snapshot: Some(map_skill_preview_snapshot(&snapshot)?),
            },
        ))
    }

    pub(super) async fn handle_resolve_skill_attachment_proposal(
        &self,
        request: tonic::Request<zen_agent_proto::control::ResolveSkillAttachmentProposalRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::ResolveSkillAttachmentProposalReply>,
        tonic::Status,
    > {
        let request = request.into_inner();
        let decision = request.decision();
        let snapshot = self
            .app
            .extensions()
            .resolve_skill_attachment_proposal(
                zen_agent_app::ResolveSkillAttachmentProposalRequest {
                    session_id: request.session_id,
                    proposal_id: request.proposal_id,
                    decision: parse_session_skill_decision(decision)?,
                    expected_revision: request.expected_revision,
                    operator_source: parse_session_skill_operator_source(&request.operator_source)?,
                },
            )
            .await
            .map_err(map_session_skill_attachment_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::ResolveSkillAttachmentProposalReply {
                snapshot: Some(map_session_skill_mutation_snapshot(&snapshot)),
            },
        ))
    }

    pub(super) async fn handle_detach_session_skill(
        &self,
        request: tonic::Request<zen_agent_proto::control::DetachSessionSkillRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::DetachSessionSkillReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .detach_session_skill(zen_agent_app::DetachSessionSkillRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                expected_revision: request.expected_revision,
                operator_source: parse_session_skill_operator_source(&request.operator_source)?,
            })
            .await
            .map_err(map_session_skill_attachment_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::DetachSessionSkillReply {
                snapshot: Some(map_session_skill_mutation_snapshot(&snapshot)),
            },
        ))
    }

    pub(super) async fn handle_get_session_skill_state(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetSessionSkillStateRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetSessionSkillStateReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .get_session_skill_state(zen_agent_app::GetSessionSkillStateRequest {
                session_id: request.session_id,
            })
            .await
            .map_err(map_session_skill_attachment_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::GetSessionSkillStateReply {
                snapshot: Some(map_session_skill_state_snapshot(&snapshot)),
            },
        ))
    }

    pub(super) async fn handle_set_session_skill_stage(
        &self,
        request: tonic::Request<zen_agent_proto::control::SetSessionSkillStageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::SetSessionSkillStageReply>, tonic::Status>
    {
        let request = request.into_inner();
        let _operator_source = parse_session_skill_operator_source(&request.operator_source)?;
        let stage = parse_stage_update(request.stage)?;
        let snapshot = self
            .app
            .extensions()
            .set_session_skill_stage(request.session_id, stage, request.expected_revision)
            .await
            .map_err(map_session_skill_attachment_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::SetSessionSkillStageReply {
                snapshot: Some(map_session_skill_mutation_snapshot(&snapshot)),
            },
        ))
    }

    pub(super) async fn handle_record_explicit_skill_feedback(
        &self,
        request: tonic::Request<zen_agent_proto::control::RecordExplicitSkillFeedbackRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::RecordExplicitSkillFeedbackReply>,
        tonic::Status,
    > {
        let request = request.into_inner();
        let choice = match request.choice() {
            SkillFeedbackPolarityKind::Helpful => {
                zen_agent_app::ExplicitSkillFeedbackChoice::Helpful
            }
            SkillFeedbackPolarityKind::Unhelpful => {
                zen_agent_app::ExplicitSkillFeedbackChoice::Unhelpful
            }
            SkillFeedbackPolarityKind::NeedsReview => {
                zen_agent_app::ExplicitSkillFeedbackChoice::NeedsReview
            }
            _ => {
                return Err(tonic::Status::invalid_argument(
                    "unknown explicit feedback choice",
                ))
            }
        };
        let occurred_at = OffsetDateTime::parse(
            &request.occurred_at,
            &time::format_description::well_known::Rfc3339,
        )
        .map_err(|_| tonic::Status::invalid_argument("invalid explicit feedback occurred_at"))?;
        let result = self
            .app
            .learning()
            .record_explicit_skill_feedback(zen_agent_app::ExplicitSkillFeedbackRequest {
                workspace_id: request.workspace_id,
                request_id: request.request_id,
                stable_skill_name: request.stable_skill_name,
                lifecycle_version_id: request.lifecycle_version_id,
                session_id: request.session_id,
                task_id: request.task_id,
                choice,
                occurred_at,
            })
            .await
            .map_err(map_explicit_skill_feedback_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::RecordExplicitSkillFeedbackReply {
                status: match result.status {
                    zen_agent_ports::SkillFeedbackApplyStatus::Applied => {
                        "skill.feedback.applied".to_owned()
                    }
                    zen_agent_ports::SkillFeedbackApplyStatus::Duplicate => {
                        "skill.feedback.duplicate".to_owned()
                    }
                },
                stable_snapshot: Some(map_skill_effectiveness_feedback_snapshot(
                    &result.stable_snapshot,
                )),
                version_snapshot: result
                    .version_snapshot
                    .as_ref()
                    .map(map_skill_effectiveness_feedback_snapshot),
            },
        ))
    }

    pub(super) async fn handle_get_skill_effectiveness_feedback(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetSkillEffectivenessFeedbackRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::GetSkillEffectivenessFeedbackReply>,
        tonic::Status,
    > {
        let request = request.into_inner();
        let snapshot = self
            .app
            .learning()
            .get_skill_effectiveness_feedback(zen_agent_app::GetSkillEffectivenessFeedbackRequest {
                workspace_id: request.workspace_id,
                stable_skill_name: request.stable_skill_name,
                lifecycle_version_id: request.lifecycle_version_id,
                generated_at: OffsetDateTime::now_utc(),
            })
            .await
            .map_err(map_skill_effectiveness_read_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::GetSkillEffectivenessFeedbackReply {
                snapshot: Some(map_skill_effectiveness_feedback_snapshot(&snapshot)),
            },
        ))
    }

    pub(super) async fn handle_create_skill_package(
        &self,
        request: tonic::Request<zen_agent_proto::control::CreateSkillPackageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::CreateSkillPackageReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .create_skill_package(zen_agent_app::CreateSkillPackageRequest {
                workspace_id: request.workspace_id,
                name: request.name,
                description: request.description,
                category: request.category,
                tags: request.tags,
            })
            .await
            .map_err(map_skill_authoring_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::CreateSkillPackageReply {
                snapshot: Some(map_skill_authoring_create_snapshot(&snapshot)),
            },
        ))
    }

    pub(super) async fn handle_check_skill_package(
        &self,
        request: tonic::Request<zen_agent_proto::control::CheckSkillPackageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::CheckSkillPackageReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .check_skill_package(zen_agent_app::CheckSkillPackageRequest {
                workspace_id: request.workspace_id,
                name: request.name,
            })
            .await
            .map_err(map_skill_authoring_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::CheckSkillPackageReply {
                snapshot: Some(map_skill_authoring_check_snapshot(&snapshot)),
            },
        ))
    }

    pub(super) async fn handle_dry_run_skill_package(
        &self,
        request: tonic::Request<zen_agent_proto::control::DryRunSkillPackageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::DryRunSkillPackageReply>, tonic::Status>
    {
        let request = request.into_inner();
        let snapshot = self
            .app
            .extensions()
            .dry_run_skill_package(zen_agent_app::DryRunSkillPackageRequest {
                workspace_id: request.workspace_id,
                name: request.name,
                fixture_prompt: request.fixture_prompt,
            })
            .await
            .map_err(map_skill_authoring_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::DryRunSkillPackageReply {
                snapshot: Some(map_skill_authoring_dry_run_snapshot(&snapshot)),
            },
        ))
    }
}

fn parse_stage_update(stage: Option<String>) -> Result<Option<String>, tonic::Status> {
    match stage {
        Some(value) if value.trim().is_empty() => {
            Err(tonic::Status::invalid_argument("skill.session.invalid_stage"))
        }
        Some(value) => Ok(Some(value.trim().to_owned())),
        None => Ok(None),
    }
}

#[test]
fn stage_regression_blank_stage_cannot_clear() {
    assert_eq!(parse_stage_update(None).unwrap(), None);
    assert_eq!(
        parse_stage_update(Some(" review ".into())).unwrap().as_deref(),
        Some("review")
    );
    for blank in ["", "   "] {
        assert_eq!(
            parse_stage_update(Some(blank.into())).unwrap_err().code(),
            tonic::Code::InvalidArgument
        );
    }
}
