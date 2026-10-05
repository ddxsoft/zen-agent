use super::*;
use crate::extensions::skill_usage::*;

impl ExtensionService {
    pub(crate) async fn prepare_skill_use(
        &self,
        request: PrepareSkillUseRequest,
    ) -> Result<SkillUseReviewExecution, SkillUsageError> {
        let validated = PreviewSkillForSessionRequest {
            session_id: request.session_id,
            skill_name: request.skill_name,
            intent_summary: None,
        }
        .validate()
        .map_err(|_| {
            SkillUsageError::new(
                SkillUsageErrorKind::InvalidArgument,
                "skill.usage.invalid_request",
            )
        })?;
        self.ensure_session_exists(validated.session_id())
            .await
            .map_err(usage_mutation_error)?;
        let now = OffsetDateTime::now_utc();
        let state = self
            .deps
            .session_skill_state
            .get_state(validated.session_id(), now)
            .await
            .map_err(|_| usage_unavailable())?;
        let mut review = SkillUseReviewSnapshot {
            session_id: validated.session_id().0.to_string(),
            skill_name: validated.skill_name().as_str().to_owned(),
            expected_revision: state.revision,
            outcome: SkillUseOutcome::FeatureDisabled,
            proposal_id: None,
            expires_at_unix_secs: None,
            purpose: String::new(),
            source: String::new(),
            version: None,
            content_identity_digest: None,
            warnings: vec![],
            missing_requirement_names: vec![],
            reason_codes: vec![],
            primary_action: SkillUsageAction::None,
            truncated: false,
            omitted_count: 0,
        };
        let mut evidence = Vec::new();
        if !self.deps.skill_daily_use_ui_enabled {
            review
                .reason_codes
                .push("skill.usage.feature_disabled".into());
        } else if !self.deps.skill_proposal_creation_enabled
            || !self.deps.session_skill_prompt_inheritance_enabled
        {
            review.outcome = SkillUseOutcome::SetupRequired;
            review
                .reason_codes
                .push("skill.usage.required_capability_disabled".into());
            review.primary_action = SkillUsageAction::Setup;
        } else {
            let session = self
                .deps
                .sessions
                .get_session(validated.session_id())
                .await
                .map_err(|_| usage_unavailable())?
                .ok_or_else(usage_not_found)?;
            let evaluation = self
                .load_skill_evaluation_snapshot(&session)
                .await
                .map_err(usage_preview_error)?;
            // Ordinary daily use never resolves an executable backend.
            let current = self
                .evaluate_skill_in_snapshot(&validated, 2, &session, &evaluation, false)
                .await
                .map_err(usage_preview_error)?;
            let snapshot = current.snapshot;
            let identity = snapshot
                .content_identity()
                .proposal_identity()
                .map_err(|_| usage_unavailable())?;
            review.purpose = snapshot.metadata().description().to_owned();
            review.source = snapshot.content_identity().source_kind().to_owned();
            review.version = snapshot
                .content_identity()
                .package_version()
                .map(str::to_owned);
            review.content_identity_digest = Some(identity.binding_digest());
            review.reason_codes = snapshot
                .reason_codes()
                .iter()
                .map(|code| code.as_str().to_owned())
                .collect();
            review.warnings = snapshot.diagnostics().reason_codes().to_vec();
            review.missing_requirement_names =
                snapshot.diagnostics().missing_requirement_names().to_vec();
            if matches!(snapshot.posture(), SkillPreviewPosture::Warn) && review.warnings.is_empty()
            {
                review.warnings.push("skill.catalog.scan_warning".into());
            }
            let mut preview_reasons = snapshot
                .reason_codes()
                .iter()
                .take(16)
                .cloned()
                .collect::<Vec<_>>();
            if preview_reasons.is_empty() {
                preview_reasons.push(SessionSkillReasonCode::PreviewContentWithheld);
            }
            let payload = SkillDiscoveryEventPayload::new(
                session.session_id.clone(),
                Some(validated.skill_name().clone()),
                preview_reasons,
                1,
                1,
                0,
                now,
            )
            .map_err(|_| usage_unavailable())?;
            let mut payload = serde_json::to_value(payload).map_err(|_| usage_unavailable())?;
            payload["operator_source"] =
                serde_json::Value::String(request.operator_source.as_str().to_owned());
            evidence.push(SkillDiscoveryEvidenceRecord {
                event_kind: RuntimeEventKind::SkillPreviewed,
                payload_json: serde_json::to_string(&payload).map_err(|_| usage_unavailable())?,
            });
            review.omitted_count =
                snapshot.omitted_counts().diagnostics() + snapshot.omitted_counts().requirements();
            review.truncated = review.omitted_count > 0;
            match snapshot.posture() {
                SkillPreviewPosture::Ready | SkillPreviewPosture::Warn => {
                    if state
                        .active_attachments
                        .iter()
                        .any(|attachment| attachment.skill_identity.same_binding(&identity))
                    {
                        review.outcome = SkillUseOutcome::AlreadyAttached;
                        review.primary_action = SkillUsageAction::Remove;
                    } else {
                        let result = self
                            .deps
                            .session_skill_state
                            .create_or_reuse_proposal(CreateSkillAttachmentProposalInput {
                                session_id: session.session_id.clone(),
                                skill_identity: identity,
                                attachment_decision_digest: SessionSkillIdentityValue::new(
                                    snapshot
                                        .content_identity()
                                        .attachment_decision_digest()
                                        .to_owned(),
                                )
                                .map_err(|_| usage_unavailable())?,
                                budget_projection: snapshot.budget().clone(),
                                reason_codes: vec![
                                    SessionSkillReasonCode::PreviewReady,
                                    SessionSkillReasonCode::ProposalPending,
                                ],
                                now,
                            })
                            .await
                            .map_err(|_| usage_unavailable())?;
                        match result {
                            CreateSkillAttachmentProposalOutcome::Created(proposal)
                            | CreateSkillAttachmentProposalOutcome::Reused(proposal) => {
                                review.outcome = SkillUseOutcome::ConfirmationRequired;
                                review.primary_action = SkillUsageAction::Confirm;
                                review.proposal_id = Some(proposal.proposal_id.0.to_string());
                                review.expires_at_unix_secs =
                                    Some(proposal.expires_at.unix_timestamp());
                                evidence.push(SkillDiscoveryEvidenceRecord {
                                    event_kind: RuntimeEventKind::SkillAttachmentProposed,
                                    payload_json: serde_json::to_string(
                                        &SkillProposalEventPayload::from_proposal(&proposal),
                                    )
                                    .map_err(|_| usage_unavailable())?,
                                });
                            }
                            CreateSkillAttachmentProposalOutcome::PendingLimitReached {
                                ..
                            } => {
                                review.outcome = SkillUseOutcome::Blocked;
                                review.primary_action = SkillUsageAction::Inspect;
                                review
                                    .reason_codes
                                    .push("skill.proposal.pending_limit_reached".into());
                            }
                        }
                    }
                }
                SkillPreviewPosture::SetupRequired => {
                    review.outcome = SkillUseOutcome::SetupRequired;
                    review.primary_action = SkillUsageAction::Setup;
                }
                SkillPreviewPosture::Blocked | SkillPreviewPosture::BudgetBlocked => {
                    review.outcome = SkillUseOutcome::Blocked;
                    review.primary_action = SkillUsageAction::Inspect;
                }
                _ => {
                    review.outcome = SkillUseOutcome::Unavailable;
                    review.primary_action = SkillUsageAction::Refresh;
                }
            }
        }
        bound_review(&mut review);
        let output_bytes = serde_json::to_vec(&review)
            .map_err(|_| usage_unavailable())?
            .len();
        for record in &mut evidence {
            if record.event_kind == RuntimeEventKind::SkillPreviewed {
                let mut payload: serde_json::Value =
                    serde_json::from_str(&record.payload_json).map_err(|_| usage_unavailable())?;
                payload["preview_output_bytes"] = serde_json::json!(output_bytes);
                record.payload_json =
                    serde_json::to_string(&payload).map_err(|_| usage_unavailable())?;
            }
        }
        Ok(SkillUseReviewExecution {
            session_id: validated.session_id().clone(),
            snapshot: review,
            evidence,
        })
    }

    pub(crate) async fn confirm_skill_use(
        &self,
        request: ConfirmSkillUseRequest,
    ) -> Result<SkillUseMutationExecution, SkillUsageError> {
        let session_id = GetSessionSkillStateRequest {
            session_id: request.session_id.clone(),
        }
        .validate()
        .map_err(usage_mutation_error)?;
        let skill_name = zen_agent_domain::SessionSkillName::new(request.skill_name.clone())
            .map_err(|_| {
                SkillUsageError::new(
                    SkillUsageErrorKind::InvalidArgument,
                    "skill.usage.invalid_name",
                )
            })?;
        let resolve = ResolveSkillAttachmentProposalRequest {
            session_id: request.session_id.clone(),
            proposal_id: request.proposal_id,
            decision: ResolveSkillAttachmentProposalDecision::Accept,
            expected_revision: request.expected_revision,
            operator_source: request.operator_source,
        };
        let validated = resolve.clone().validate().map_err(usage_mutation_error)?;
        self.ensure_session_exists(&session_id)
            .await
            .map_err(usage_mutation_error)?;
        if !self.deps.skill_daily_use_ui_enabled
            || !self.deps.skill_proposal_creation_enabled
            || !self.deps.session_skill_prompt_inheritance_enabled
        {
            let state = self
                .state_snapshot(&session_id, OffsetDateTime::now_utc())
                .await
                .map_err(usage_mutation_error)?;
            return Ok(SkillUseMutationExecution {
                snapshot: SkillUseMutationSnapshot {
                    session_id: session_id.0.to_string(),
                    skill_name: skill_name.as_str().to_owned(),
                    outcome: if self.deps.skill_daily_use_ui_enabled {
                        SkillUseOutcome::SetupRequired
                    } else {
                        SkillUseOutcome::FeatureDisabled
                    },
                    state,
                    reason_codes: vec![if self.deps.skill_daily_use_ui_enabled {
                        "skill.usage.required_capability_disabled"
                    } else {
                        "skill.usage.feature_disabled"
                    }
                    .into()],
                    primary_action: SkillUsageAction::None,
                    human_summary: "Skill use requires the configured daily-use capabilities."
                        .into(),
                },
                evidence: vec![],
            });
        }
        let proposal = self
            .deps
            .session_skill_state
            .get_proposal(&session_id, &validated.proposal_id)
            .await
            .map_err(|_| usage_unavailable())?
            .ok_or_else(usage_not_found)?;
        if proposal.session_id != session_id
            || proposal.skill_identity.stable_skill_name != skill_name
        {
            return Err(usage_not_found());
        }
        let execution = match self.resolve_skill_attachment_proposal(resolve).await {
            Ok(execution) => execution,
            Err(error) if error.kind() == SessionSkillAttachmentServiceErrorKind::Conflict => {
                return Ok(SkillUseMutationExecution {
                    snapshot: SkillUseMutationSnapshot {
                        session_id: session_id.0.to_string(),
                        skill_name: skill_name.as_str().to_owned(),
                        outcome: SkillUseOutcome::Conflict,
                        state: self
                            .state_snapshot(&session_id, OffsetDateTime::now_utc())
                            .await
                            .map_err(usage_mutation_error)?,
                        reason_codes: vec![error.reason_code().into()],
                        primary_action: SkillUsageAction::Refresh,
                        human_summary: "Skill state changed; review the current state.".into(),
                    },
                    evidence: vec![],
                });
            }
            Err(error) => return Err(usage_mutation_error(error)),
        };
        let outcome = match execution.snapshot.posture() {
            "accepted"
                if !execution
                    .snapshot
                    .state()
                    .active()
                    .iter()
                    .any(|attachment| {
                        attachment.content_identity_digest()
                            == proposal.skill_identity.binding_digest()
                    }) =>
            {
                SkillUseOutcome::Conflict
            }
            "accepted" if execution.evidence.is_empty() => SkillUseOutcome::AlreadyAttached,
            "accepted" => SkillUseOutcome::Attached,
            "expired" => SkillUseOutcome::Expired,
            "stale" => SkillUseOutcome::Stale,
            "revision_conflict" => SkillUseOutcome::Conflict,
            "active_limit_reached" => SkillUseOutcome::Blocked,
            _ => SkillUseOutcome::Unavailable,
        };
        Ok(SkillUseMutationExecution {
            snapshot: SkillUseMutationSnapshot {
                session_id: session_id.0.to_string(),
                skill_name: skill_name.as_str().to_owned(),
                outcome,
                state: execution.snapshot.state().clone(),
                reason_codes: vec![if outcome == SkillUseOutcome::Conflict
                    && execution.snapshot.posture() == "accepted"
                {
                    "skill.proposal.terminal_conflict"
                } else {
                    execution.snapshot.reason_code()
                }
                .into()],
                primary_action: if matches!(
                    outcome,
                    SkillUseOutcome::Attached | SkillUseOutcome::AlreadyAttached
                ) {
                    SkillUsageAction::Remove
                } else {
                    SkillUsageAction::Refresh
                },
                human_summary: if outcome == SkillUseOutcome::Conflict
                    && execution.snapshot.posture() == "accepted"
                {
                    "The previously accepted proposal is no longer the current selection.".into()
                } else {
                    execution.snapshot.human_summary().into()
                },
            },
            evidence: execution.evidence,
        })
    }
}

fn bound_review(review: &mut SkillUseReviewSnapshot) {
    use crate::extensions::skill_admission::truncate_utf8;
    for value in [&mut review.purpose, &mut review.source]
        .into_iter()
        .chain(review.version.iter_mut())
    {
        if value.len() > 1024 {
            review.truncated = true;
            review.omitted_count += 1;
            truncate_utf8(value, 1024);
        }
    }
    for values in [
        &mut review.warnings,
        &mut review.reason_codes,
        &mut review.missing_requirement_names,
    ] {
        review.omitted_count += values.len().saturating_sub(16) as u32;
        values.truncate(16);
        for value in values {
            if value.len() > 1024 {
                review.omitted_count += 1;
                truncate_utf8(value, 1024);
            }
        }
    }
    review.truncated |= review.omitted_count > 0;
    while serde_json::to_vec(review).is_ok_and(|bytes| bytes.len() > 16 * 1024) {
        if review.warnings.pop().is_none()
            && review.reason_codes.pop().is_none()
            && review.missing_requirement_names.pop().is_none()
        {
            break;
        }
        review.omitted_count += 1;
        review.truncated = true;
    }
}

pub(super) fn usage_preview_error(error: SkillPreviewServiceError) -> SkillUsageError {
    SkillUsageError::new(
        match error.kind() {
            SkillPreviewServiceErrorKind::InvalidArgument => SkillUsageErrorKind::InvalidArgument,
            SkillPreviewServiceErrorKind::NotFound
            | SkillPreviewServiceErrorKind::ScopeMismatch => SkillUsageErrorKind::NotFound,
            _ => SkillUsageErrorKind::Unavailable,
        },
        error.reason_code(),
    )
}
pub(super) fn usage_mutation_error(error: SessionSkillAttachmentServiceError) -> SkillUsageError {
    SkillUsageError::new(
        match error.kind() {
            SessionSkillAttachmentServiceErrorKind::InvalidArgument => {
                SkillUsageErrorKind::InvalidArgument
            }
            SessionSkillAttachmentServiceErrorKind::NotFound => SkillUsageErrorKind::NotFound,
            _ => SkillUsageErrorKind::Unavailable,
        },
        error.reason_code(),
    )
}
pub(super) fn usage_unavailable() -> SkillUsageError {
    SkillUsageError::new(SkillUsageErrorKind::Unavailable, "skill.usage.unavailable")
}
fn usage_not_found() -> SkillUsageError {
    SkillUsageError::new(SkillUsageErrorKind::NotFound, "skill.usage.not_found")
}
