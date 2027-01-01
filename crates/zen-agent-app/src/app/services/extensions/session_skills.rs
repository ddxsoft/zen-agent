use super::*;

impl ExtensionService {
    pub(crate) async fn resolve_effective_turn_skill_attachments(
        &self,
        session: &SessionRecord,
        legacy_skill_names: &[String],
    ) -> Result<SkillAttachmentResolution> {
        let mut requests = BTreeMap::<String, EffectiveSkillRequest>::new();
        let mut active_stage = None;
        if self.deps.session_skill_prompt_inheritance_enabled {
            let state = self
                .deps
                .session_skill_state
                .get_state(&session.session_id, OffsetDateTime::now_utc())
                .await
                .map_err(anyhow::Error::new)?;
            active_stage = state.active_stage.clone();
            for attachment in state.active_attachments {
                requests.insert(
                    attachment
                        .skill_identity
                        .stable_skill_name
                        .as_str()
                        .to_owned(),
                    EffectiveSkillRequest::Confirmed(attachment.skill_identity),
                );
            }
        }
        for raw_name in legacy_skill_names {
            match zen_agent_domain::SessionSkillName::new(raw_name.clone()) {
                Ok(name) => {
                    requests
                        .entry(name.as_str().to_owned())
                        .or_insert(EffectiveSkillRequest::Legacy);
                }
                Err(_) => {
                    // Request bounds are validated at ingress; preserve a generic bounded skip.
                }
            }
        }

        let mut resolution = SkillAttachmentResolution::default();
        let mut seen = BTreeSet::new();
        let evaluation = if requests.is_empty() {
            None
        } else {
            Some(
                self.load_skill_evaluation_snapshot(session)
                    .await
                    .map_err(anyhow::Error::new)?,
            )
        };
        for (skill_name, effective) in requests {
            let source = match &effective {
                EffectiveSkillRequest::Confirmed(_) => "session_confirmed",
                EffectiveSkillRequest::Legacy => "legacy_explicit",
            };
            let is_confirmed = matches!(&effective, EffectiveSkillRequest::Confirmed(_));
            let Ok(validated) = (PreviewSkillForSessionRequest {
                session_id: session.session_id.0.to_string(),
                skill_name: skill_name.clone(),
                intent_summary: None,
            })
            .validate() else {
                resolution.skipped.push(
                    crate::session::workflow::skill_attachment::SkippedSkillAttachment {
                        skill_name: skill_name.clone(),
                        skill_version_id: None,
                        source: source.to_owned(),
                        reason_code: SessionSkillReasonCode::SessionAttachmentStale.as_str().to_owned(),
                        reason: "stored skill name needs repair; detach and preview the repaired package"
                            .to_owned(),
                    },
                );
                seen.insert(skill_name);
                continue;
            };
            let identity_version = match &effective {
                EffectiveSkillRequest::Confirmed(identity) => identity.identity_version,
                EffectiveSkillRequest::Legacy => 2,
            };
            let current = match self
                .evaluate_skill_in_snapshot(
                    &validated,
                    identity_version,
                    session,
                    evaluation
                        .as_ref()
                        .expect("nonempty requests loaded snapshot"),
                    false,
                )
                .await
            {
                Ok(current) => current,
                Err(error) if error.kind() == SkillPreviewServiceErrorKind::NotFound => {
                    resolution.skipped.push(
                        crate::session::workflow::skill_attachment::SkippedSkillAttachment {
                            skill_name: skill_name.clone(),
                            skill_version_id: None,
                            source: source.to_owned(),
                            reason_code: "missing".to_owned(),
                            reason: "skill package is no longer available".to_owned(),
                        },
                    );
                    seen.insert(skill_name);
                    continue;
                }
                Err(error) => return Err(anyhow!(error.reason_code())),
            };
            if current.session.session_id != session.session_id {
                return Err(anyhow!("skill.preview.scope_mismatch"));
            }
            if let EffectiveSkillRequest::Confirmed(pinned) = effective {
                let current_identity = current
                    .snapshot
                    .content_identity()
                    .proposal_identity()
                    .map_err(|_| anyhow!("skill.session.identity_unavailable"))?;
                if !current_identity.same_binding(&pinned) {
                    resolution.skipped.push(
                        crate::session::workflow::skill_attachment::SkippedSkillAttachment {
                            skill_name: skill_name.clone(),
                            skill_version_id: None,
                            source: source.to_owned(),
                            reason_code:
                                zen_agent_domain::SessionSkillReasonCode::SessionAttachmentStale
                                    .as_str()
                                    .to_owned(),
                            reason: "confirmed skill content changed; preview and confirm again"
                                .to_owned(),
                        },
                    );
                    seen.insert(skill_name);
                    continue;
                }
            }
            if is_confirmed
                && !crate::session::workflow::skill_context::skill_stage_is_active(
                    active_stage.as_deref(),
                    &current.package.conditions.stages,
                )
            {
                resolution.skipped.push(
                    crate::session::workflow::skill_context::stage_inactive_skipped(
                        &skill_name,
                        source,
                    ),
                );
                seen.insert(skill_name);
                continue;
            }
            if matches!(
                current.snapshot.posture(),
                SkillPreviewPosture::Ready | SkillPreviewPosture::Warn
            ) {
                let has_read_ref = evaluation.as_ref().is_some_and(|snapshot| {
                    snapshot.tools.iter().any(|tool| {
                        tool.name == crate::SKILL_READ_REFERENCE_TOOL_NAME
                            && tool.availability == zen_agent_domain::ToolAvailability::Available
                    })
                });
                let blocks =
                    crate::extensions::skill_prompt_renderer::skill_context_blocks_for_tools(
                        &current.package,
                        has_read_ref,
                    );
                resolution.attached.push(
                    crate::session::workflow::skill_attachment::ResolvedSkillAttachment {
                        skill_name: skill_name.clone(),
                        blocks,
                        skill_version_id: None,
                        source: source.to_owned(),
                        version: Some(current.package.metadata.version),
                        provenance: None,
                        package_source_kind: Some(current.package.source.kind),
                        manifest_sha256: current.package.source.manifest_sha256.clone(),
                    },
                );
            } else {
                let (reason_code, reason) = if current.disabled {
                    ("disabled", "skill package is disabled")
                } else if current.snapshot.posture() == &SkillPreviewPosture::SetupRequired {
                    ("setup_needed", "skill package setup is incomplete")
                } else if current.snapshot.posture() == &SkillPreviewPosture::BudgetBlocked {
                    (
                        "budget_blocked",
                        "skill package exceeds its package context budget",
                    )
                } else {
                    (
                        "blocked_current_truth",
                        "skill package is not currently attachable",
                    )
                };
                resolution.skipped.push(
                    crate::session::workflow::skill_attachment::SkippedSkillAttachment {
                        skill_name: skill_name.clone(),
                        skill_version_id: None,
                        source: source.to_owned(),
                        reason_code: reason_code.to_owned(),
                        reason: reason.to_owned(),
                    },
                );
            }
            seen.insert(skill_name);
        }

        for version in self
            .deps
            .skill_registry
            .list_active_skill_versions()
            .await?
        {
            let Some(entry) = self
                .deps
                .skill_registry
                .get_skill_registry_entry(&version.skill_registry_entry_id)
                .await?
            else {
                continue;
            };
            if !seen.insert(entry.stable_name.clone()) {
                continue;
            }
            match crate::extensions::skill_attachment_evaluator::evaluate_lifecycle_skill_attachment(
                entry, version,
            ) {
                SkillAttachmentDecision::Attach(attachment) => resolution.attached.push(attachment),
                SkillAttachmentDecision::Skip(skipped) => resolution.skipped.push(skipped),
            }
        }
        resolution
            .attached
            .sort_by(|left, right| left.skill_name.cmp(&right.skill_name));
        resolution
            .skipped
            .sort_by(|left, right| left.skill_name.cmp(&right.skill_name));

        Ok(resolution)
    }

    /// Record only the decision already persisted for this turn. Resolution
    /// is also used by previews and approval reconstruction.
    pub(crate) async fn record_turn_skill_feedback(
        &self,
        session: &SessionRecord,
        task_id: &zen_agent_domain::TaskId,
        name: &str,
        version: Option<&str>,
        skipped_reason: Option<&str>,
    ) {
        // The feedback store appends the stable skill name to this key.
        let decision_id =
            uuid::Uuid::new_v5(&task_id.0, version.unwrap_or_default().as_bytes()).to_string();
        let occurred_at = OffsetDateTime::now_utc();
        let fact = if let Some(reason) = skipped_reason {
            let reason_code = match reason {
                "disabled" => zen_agent_domain::SkillReasonCode::PackageDisabled,
                "blocked_scan" => zen_agent_domain::SkillReasonCode::ScanBlocked,
                "context_budget" | "budget_blocked" => {
                    zen_agent_domain::SkillReasonCode::BudgetBlocked
                }
                "setup_needed" => zen_agent_domain::SkillReasonCode::SetupRequired,
                "missing_required_tool" | "missing_required_toolset" => {
                    zen_agent_domain::SkillReasonCode::RequiredToolMissing
                }
                _ => zen_agent_domain::SkillReasonCode::RequiredRuntimeMissing,
            };
            crate::AttachmentDecisionFact::Skipped {
                workspace_id: session.workspace_id.clone(),
                decision_id,
                stable_skill_name: name.to_owned(),
                lifecycle_version_id: version.map(str::to_owned),
                session_id: session.session_id.0.to_string(),
                task_id: Some(task_id.0.to_string()),
                occurred_at,
                reason_code,
            }
        } else {
            crate::AttachmentDecisionFact::Attached {
                workspace_id: session.workspace_id.clone(),
                decision_id,
                stable_skill_name: name.to_owned(),
                lifecycle_version_id: version.map(str::to_owned),
                session_id: session.session_id.0.to_string(),
                task_id: Some(task_id.0.to_string()),
                occurred_at,
            }
        };
        let _ = self
            .deps
            .skill_effectiveness
            .record_attachment_decision(fact)
            .await;
    }

    pub(crate) async fn resolve_skill_attachment_proposal(
        &self,
        request: ResolveSkillAttachmentProposalRequest,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        let request = request.validate()?;
        self.ensure_session_exists(&request.session_id).await?;
        let now = OffsetDateTime::now_utc();
        let proposal = self
            .deps
            .session_skill_state
            .get_proposal(&request.session_id, &request.proposal_id)
            .await
            .map_err(map_session_skill_state_error)?
            .ok_or_else(session_skill_not_found)?;

        if proposal.is_expired_at(now) {
            let expired = self
                .deps
                .session_skill_state
                .resolve_proposal_for_m1(ResolveProposalForM1Input {
                    session_id: request.session_id.clone(),
                    proposal_id: request.proposal_id,
                    decision: ResolveProposalForM1Decision::Expired,
                    source: zen_agent_domain::SkillAttachmentResolutionSource::ServiceExpiry,
                    now,
                })
                .await
                .map_err(map_session_skill_state_error)?;
            return self
                .proposal_only_mutation(
                    request.session_id,
                    expired,
                    "expired",
                    "skill.proposal.expired",
                    "preview",
                    RuntimeEventKind::SkillAttachmentProposalExpired,
                    now,
                )
                .await;
        }

        match request.decision {
            ResolveSkillAttachmentProposalDecision::Reject => {
                let rejected = self
                    .deps
                    .session_skill_state
                    .resolve_proposal_for_m1(ResolveProposalForM1Input {
                        session_id: request.session_id.clone(),
                        proposal_id: request.proposal_id,
                        decision: ResolveProposalForM1Decision::Rejected,
                        source: resolution_source(request.operator_source),
                        now,
                    })
                    .await
                    .map_err(map_session_skill_state_error)?;
                self.proposal_only_mutation(
                    request.session_id,
                    rejected,
                    "rejected",
                    "skill.proposal.rejected",
                    "none",
                    RuntimeEventKind::SkillAttachmentRejected,
                    now,
                )
                .await
            }
            ResolveSkillAttachmentProposalDecision::Accept => {
                self.accept_skill_attachment_proposal(request, proposal, now)
                    .await
            }
        }
    }

    async fn accept_skill_attachment_proposal(
        &self,
        request: ValidatedResolveSkillAttachmentProposalRequest,
        proposal: zen_agent_domain::SkillAttachmentProposal,
        now: OffsetDateTime,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        if proposal.status == zen_agent_domain::SkillAttachmentProposalStatus::Accepted {
            let state = self.state_snapshot(&request.session_id, now).await?;
            return Ok(SessionSkillMutationExecution {
                session_id: request.session_id,
                snapshot: SessionSkillMutationSnapshot::new(
                    "accepted",
                    "skill.proposal.accepted",
                    "none",
                    "proposal was already accepted",
                    state,
                    Some(SessionSkillPendingProposalSnapshot::from(&proposal)),
                )?,
                evidence: Vec::new(),
            });
        }
        if proposal.status != zen_agent_domain::SkillAttachmentProposalStatus::Pending {
            return Err(SessionSkillAttachmentServiceError::new(
                SessionSkillAttachmentServiceErrorKind::Conflict,
                "skill.proposal.terminal_conflict",
            ));
        }
        let Ok(validation_request) = (PreviewSkillForSessionRequest {
            session_id: request.session_id.0.to_string(),
            skill_name: proposal
                .skill_identity
                .stable_skill_name
                .as_str()
                .to_owned(),
            intent_summary: None,
        })
        .validate() else {
            return self
                .mark_skill_attachment_proposal_stale(request, now)
                .await;
        };
        let current = self
            .evaluate_current_skill_for_session_version(
                &validation_request,
                proposal.skill_identity.identity_version,
            )
            .await
            .map_err(map_preview_mutation_error)?;
        let current_identity = current
            .snapshot
            .content_identity()
            .proposal_identity()
            .map_err(|_| session_skill_internal())?;
        let digest_matches = current
            .snapshot
            .content_identity()
            .attachment_decision_digest()
            == proposal.attachment_decision_digest.as_str();
        let attachable = matches!(
            current.snapshot.posture(),
            SkillPreviewPosture::Ready | SkillPreviewPosture::Warn
        );
        if !current_identity.same_binding(&proposal.skill_identity)
            || !digest_matches
            || !attachable
        {
            return self
                .mark_skill_attachment_proposal_stale(request, now)
                .await;
        }

        let attachment = SessionSkillAttachment {
            skill_identity: current_identity,
            proposal_id: Some(proposal.proposal_id.clone()),
            attached_by: request.operator_source.attached_by(),
            attached_at: now,
        };
        let exclusive_group = current.package.conditions.exclusive_group.clone();
        let existing_exclusive_groups = self
            .exclusive_group_map_for_session(&current.session)
            .await
            .map_err(map_preview_mutation_error)?;
        let outcome = self
            .deps
            .session_skill_state
            .confirm_validated_proposal(ConfirmValidatedProposalInput {
                proposal,
                attachment: attachment.clone(),
                expected_revision: request.expected_revision,
                now,
                exclusive_group,
                existing_exclusive_groups,
            })
            .await
            .map_err(map_session_skill_state_error)?;
        let ConfirmValidatedProposalResult {
            outcome,
            replaced_skills,
        } = outcome;
        let (posture, reason, next_action, proposal, state, emit) = match outcome {
            ConfirmValidatedProposalOutcome::Accepted { proposal, state } => (
                "accepted",
                "skill.proposal.accepted",
                "none",
                proposal,
                state,
                true,
            ),
            ConfirmValidatedProposalOutcome::AlreadyAccepted { proposal, state } => (
                "accepted",
                "skill.proposal.accepted",
                "none",
                proposal,
                state,
                false,
            ),
            ConfirmValidatedProposalOutcome::ProposalConflict { .. } => {
                return Err(SessionSkillAttachmentServiceError::new(
                    SessionSkillAttachmentServiceErrorKind::Conflict,
                    "skill.proposal.conflict",
                ));
            }
            ConfirmValidatedProposalOutcome::RevisionConflict { state } => {
                return self
                    .conflict_execution(request.session_id, state, now)
                    .await;
            }
            ConfirmValidatedProposalOutcome::ActiveLimitReached { state } => {
                let snapshot = self.state_snapshot_from(state).await?;
                return Ok(SessionSkillMutationExecution {
                    session_id: request.session_id,
                    snapshot: SessionSkillMutationSnapshot::new(
                        "active_limit_reached",
                        "skill.session.active_limit_reached",
                        "detach_then_retry",
                        "session skill attachment limit reached",
                        snapshot,
                        None,
                    )?,
                    evidence: Vec::new(),
                });
            }
        };
        let state_snapshot = self.state_snapshot_from(state.clone()).await?;
        let mut evidence = Vec::new();
        if emit {
            let _ = self
                .deps
                .skill_effectiveness
                .record_selection(crate::SelectionSucceededFact {
                    workspace_id: current.session.workspace_id.clone(),
                    mutation_id: format!("session-proposal-accept:{}", proposal.proposal_id.0),
                    stable_skill_name: attachment
                        .skill_identity
                        .stable_skill_name
                        .as_str()
                        .to_owned(),
                    lifecycle_version_id: attachment
                        .skill_identity
                        .lifecycle_version_id
                        .as_ref()
                        .map(|id| id.as_str().to_owned()),
                    occurred_at: now,
                })
                .await;
            evidence.push(skill_evidence(
                RuntimeEventKind::SkillAttachmentConfirmed,
                &SkillProposalEventPayload::from_proposal(&proposal),
            )?);
            evidence.push(skill_evidence(
                RuntimeEventKind::SessionSkillAttached,
                &SessionSkillMutationEventPayload::from_state(
                    &state,
                    &attachment,
                    SessionSkillReasonCode::SessionAttached,
                    now,
                )
                .with_replaced_skills(replaced_skills.clone()),
            )?);
        }
        Ok(SessionSkillMutationExecution {
            session_id: request.session_id,
            snapshot: SessionSkillMutationSnapshot::new(
                posture,
                reason,
                next_action,
                "skill attachment proposal accepted",
                state_snapshot,
                Some(SessionSkillPendingProposalSnapshot::from(&proposal)),
            )?,
            evidence,
        })
    }

    async fn mark_skill_attachment_proposal_stale(
        &self,
        request: ValidatedResolveSkillAttachmentProposalRequest,
        now: OffsetDateTime,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        let stale = self
            .deps
            .session_skill_state
            .resolve_proposal_for_m1(ResolveProposalForM1Input {
                session_id: request.session_id.clone(),
                proposal_id: request.proposal_id,
                decision: ResolveProposalForM1Decision::Stale,
                source: zen_agent_domain::SkillAttachmentResolutionSource::ServiceRevalidation,
                now,
            })
            .await
            .map_err(map_session_skill_state_error)?;
        self.proposal_only_mutation(
            request.session_id,
            stale,
            "stale",
            "skill.proposal.stale",
            "preview",
            RuntimeEventKind::SkillAttachmentProposalStale,
            now,
        )
        .await
    }

    pub(crate) async fn attach_session_skill_direct(
        &self,
        request: AttachSessionSkillDirectRequest,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        let request = request.validate()?;
        let validation_request = PreviewSkillForSessionRequest {
            session_id: request.session_id.0.to_string(),
            skill_name: request.skill_name.as_str().to_owned(),
            intent_summary: None,
        }
        .validate()
        .map_err(|_| session_skill_internal())?;
        let now = OffsetDateTime::now_utc();
        let current = self
            .evaluate_current_skill_for_session(&validation_request)
            .await
            .map_err(map_preview_mutation_error)?;
        if !matches!(
            current.snapshot.posture(),
            SkillPreviewPosture::Ready | SkillPreviewPosture::Warn
        ) {
            let (posture, reason, next_action) =
                if current.snapshot.posture() == &SkillPreviewPosture::SetupRequired {
                    (
                        "setup_required",
                        "skill.preview.setup_required",
                        "complete_setup",
                    )
                } else {
                    ("blocked", "skill.preview.blocked", "preview")
                };
            let state = self.state_snapshot(&request.session_id, now).await?;
            return Ok(SessionSkillMutationExecution {
                session_id: request.session_id,
                snapshot: SessionSkillMutationSnapshot::new(
                    posture,
                    reason,
                    next_action,
                    "skill is not currently attachable",
                    state,
                    None,
                )?,
                evidence: Vec::new(),
            });
        }
        let attachment = SessionSkillAttachment {
            skill_identity: current
                .snapshot
                .content_identity()
                .proposal_identity()
                .map_err(|_| session_skill_internal())?,
            proposal_id: None,
            attached_by: request.operator_source.attached_by(),
            attached_at: now,
        };
        let exclusive_group = current.package.conditions.exclusive_group.clone();
        let existing_exclusive_groups = self
            .exclusive_group_map_for_session(&current.session)
            .await
            .map_err(map_preview_mutation_error)?;
        let outcome = self
            .deps
            .session_skill_state
            .upsert_validated_attachment(
                ValidatedSessionSkillAttachment {
                    session_id: request.session_id.clone(),
                    attachment: attachment.clone(),
                    exclusive_group,
                    existing_exclusive_groups,
                },
                request.expected_revision,
            )
            .await
            .map_err(map_session_skill_state_error)?;
        let UpsertSessionSkillResult {
            outcome,
            replaced_skills,
        } = outcome;
        let (posture, reason, state, emit) = match outcome {
            UpsertSessionSkillOutcome::Attached(state) => {
                ("attached", "skill.session.attached", state, true)
            }
            UpsertSessionSkillOutcome::Reattached(state) => {
                ("reattached", "skill.session.attached", state, true)
            }
            UpsertSessionSkillOutcome::AlreadyAttached(state) => (
                "already_attached",
                "skill.session.already_attached",
                state,
                false,
            ),
            UpsertSessionSkillOutcome::ActiveLimitReached(state) => {
                let snapshot = self.state_snapshot_from(state).await?;
                return Ok(SessionSkillMutationExecution {
                    session_id: request.session_id,
                    snapshot: SessionSkillMutationSnapshot::new(
                        "active_limit_reached",
                        "skill.session.active_limit_reached",
                        "detach_then_retry",
                        "session skill attachment limit reached",
                        snapshot,
                        None,
                    )?,
                    evidence: Vec::new(),
                });
            }
            UpsertSessionSkillOutcome::RevisionConflict(state) => {
                return self
                    .conflict_execution(request.session_id, state, now)
                    .await;
            }
        };
        let evidence = if emit {
            let _ = self
                .deps
                .skill_effectiveness
                .record_selection(crate::SelectionSucceededFact {
                    workspace_id: current.session.workspace_id.clone(),
                    mutation_id: format!(
                        "session-direct-attach:{}:{}",
                        state.session_id.0, state.revision
                    ),
                    stable_skill_name: attachment
                        .skill_identity
                        .stable_skill_name
                        .as_str()
                        .to_owned(),
                    lifecycle_version_id: attachment
                        .skill_identity
                        .lifecycle_version_id
                        .as_ref()
                        .map(|id| id.as_str().to_owned()),
                    occurred_at: now,
                })
                .await;
            vec![skill_evidence(
                RuntimeEventKind::SessionSkillAttached,
                &SessionSkillMutationEventPayload::from_state(
                    &state,
                    &attachment,
                    SessionSkillReasonCode::SessionAttached,
                    now,
                )
                .with_replaced_skills(replaced_skills.clone()),
            )?]
        } else {
            Vec::new()
        };
        Ok(SessionSkillMutationExecution {
            session_id: request.session_id,
            snapshot: SessionSkillMutationSnapshot::new(
                posture,
                reason,
                "none",
                "session skill attachment updated",
                self.state_snapshot_from(state).await?,
                None,
            )?,
            evidence,
        })
    }

    pub(crate) async fn detach_session_skill(
        &self,
        request: DetachSessionSkillRequest,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        let request = request.validate()?;
        self.ensure_session_exists(&request.session_id).await?;
        let now = OffsetDateTime::now_utc();
        let before = self
            .deps
            .session_skill_state
            .get_state(&request.session_id, now)
            .await
            .map_err(map_session_skill_state_error)?;
        let removed = before
            .attachment(&request.skill_name)
            .cloned()
            .map(|mut attachment| {
                attachment.attached_by = request.operator_source.attached_by();
                attachment
            });
        let outcome = self
            .deps
            .session_skill_state
            .detach(
                request.session_id.clone(),
                request.skill_name,
                request.expected_revision,
                now,
            )
            .await
            .map_err(map_session_skill_state_error)?;
        let (posture, reason, state, emit) = match outcome {
            DetachSessionSkillOutcome::Detached(state) => {
                ("detached", "skill.session.detached", state, true)
            }
            DetachSessionSkillOutcome::NotAttached(state) => {
                ("not_attached", "skill.session.not_attached", state, false)
            }
            DetachSessionSkillOutcome::RevisionConflict(state) => {
                return self
                    .conflict_execution(request.session_id, state, now)
                    .await;
            }
        };
        let evidence = if emit {
            removed
                .as_ref()
                .map(|attachment| {
                    skill_evidence(
                        RuntimeEventKind::SessionSkillDetached,
                        &SessionSkillMutationEventPayload::from_state(
                            &state,
                            attachment,
                            SessionSkillReasonCode::SessionDetached,
                            now,
                        ),
                    )
                })
                .transpose()?
                .into_iter()
                .collect()
        } else {
            Vec::new()
        };
        Ok(SessionSkillMutationExecution {
            session_id: request.session_id,
            snapshot: SessionSkillMutationSnapshot::new(
                posture,
                reason,
                "none",
                "session skill detach completed",
                self.state_snapshot_from(state).await?,
                None,
            )?,
            evidence,
        })
    }

    pub(crate) async fn get_session_skill_state(
        &self,
        request: GetSessionSkillStateRequest,
    ) -> Result<SessionSkillStateSnapshot, SessionSkillAttachmentServiceError> {
        let session_id = request.validate()?;
        self.ensure_session_exists(&session_id).await?;
        self.state_snapshot(&session_id, OffsetDateTime::now_utc())
            .await
    }

    pub(crate) async fn set_session_skill_stage(
        &self,
        session_id: zen_agent_domain::SessionId,
        stage: String,
        expected_revision: u64,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        self.mutate_session_skill_stage(session_id, Some(stage), expected_revision)
            .await
    }

    pub(crate) async fn clear_session_skill_stage(
        &self,
        session_id: zen_agent_domain::SessionId,
        expected_revision: u64,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        self.mutate_session_skill_stage(session_id, None, expected_revision)
            .await
    }

    async fn mutate_session_skill_stage(
        &self,
        session_id: zen_agent_domain::SessionId,
        stage: Option<String>,
        expected_revision: u64,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        self.ensure_session_exists(&session_id).await?;
        let now = OffsetDateTime::now_utc();
        let outcome = self
            .deps
            .session_skill_state
            .set_session_skill_stage(session_id.clone(), stage, expected_revision, now)
            .await
            .map_err(map_session_skill_state_error)?;
        match outcome {
            SetSessionSkillStageOutcome::Updated(state) => Ok(SessionSkillMutationExecution {
                session_id,
                snapshot: SessionSkillMutationSnapshot::new(
                    "updated",
                    "skill.session.stage_updated",
                    "none",
                    "session skill stage updated",
                    self.state_snapshot_from(state).await?,
                    None,
                )?,
                evidence: Vec::new(),
            }),
            SetSessionSkillStageOutcome::RevisionConflict(state) => {
                self.conflict_execution(session_id, state, now).await
            }
        }
    }

    pub(super) async fn ensure_session_exists(
        &self,
        session_id: &zen_agent_domain::SessionId,
    ) -> Result<(), SessionSkillAttachmentServiceError> {
        let exists = self
            .deps
            .sessions
            .get_session(session_id)
            .await
            .map_err(|_| session_skill_unavailable())?
            .is_some();
        if !exists {
            return Err(session_skill_not_found());
        }
        Ok(())
    }

    pub(super) async fn state_snapshot(
        &self,
        session_id: &zen_agent_domain::SessionId,
        now: OffsetDateTime,
    ) -> Result<SessionSkillStateSnapshot, SessionSkillAttachmentServiceError> {
        let state = self
            .deps
            .session_skill_state
            .get_state(session_id, now)
            .await
            .map_err(map_session_skill_state_error)?;
        self.state_snapshot_from(state).await
    }

    async fn state_snapshot_from(
        &self,
        state: zen_agent_domain::SessionSkillState,
    ) -> Result<SessionSkillStateSnapshot, SessionSkillAttachmentServiceError> {
        let pending = self
            .deps
            .session_skill_state
            .list_pending(&state.session_id)
            .await
            .map_err(map_session_skill_state_error)?;
        Ok(SessionSkillStateSnapshot::from_state(&state, &pending))
    }

    async fn conflict_execution(
        &self,
        session_id: zen_agent_domain::SessionId,
        state: zen_agent_domain::SessionSkillState,
        _now: OffsetDateTime,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        Ok(SessionSkillMutationExecution {
            session_id,
            snapshot: SessionSkillMutationSnapshot::new(
                "revision_conflict",
                "skill.session.revision_conflict",
                "retry_with_latest_revision",
                "session skill state revision changed",
                self.state_snapshot_from(state).await?,
                None,
            )?,
            evidence: Vec::new(),
        })
    }

    async fn proposal_only_mutation(
        &self,
        session_id: zen_agent_domain::SessionId,
        proposal: zen_agent_domain::SkillAttachmentProposal,
        posture: &str,
        reason: &str,
        next_action: &str,
        event_kind: RuntimeEventKind,
        now: OffsetDateTime,
    ) -> Result<SessionSkillMutationExecution, SessionSkillAttachmentServiceError> {
        let snapshot = self.state_snapshot(&session_id, now).await?;
        Ok(SessionSkillMutationExecution {
            session_id,
            snapshot: SessionSkillMutationSnapshot::new(
                posture,
                reason,
                next_action,
                "skill attachment proposal resolved",
                snapshot,
                Some(SessionSkillPendingProposalSnapshot::from(&proposal)),
            )?,
            evidence: vec![skill_evidence(
                event_kind,
                &SkillProposalEventPayload::from_proposal(&proposal),
            )?],
        })
    }
}

fn session_skill_not_found() -> SessionSkillAttachmentServiceError {
    SessionSkillAttachmentServiceError::new(
        SessionSkillAttachmentServiceErrorKind::NotFound,
        "skill.session.not_found",
    )
}

fn session_skill_unavailable() -> SessionSkillAttachmentServiceError {
    SessionSkillAttachmentServiceError::new(
        SessionSkillAttachmentServiceErrorKind::Unavailable,
        "skill.session.unavailable",
    )
}

fn session_skill_internal() -> SessionSkillAttachmentServiceError {
    SessionSkillAttachmentServiceError::new(
        SessionSkillAttachmentServiceErrorKind::Internal,
        "skill.session.internal",
    )
}

fn map_preview_mutation_error(
    error: SkillPreviewServiceError,
) -> SessionSkillAttachmentServiceError {
    let kind = match error.kind() {
        SkillPreviewServiceErrorKind::InvalidArgument => {
            SessionSkillAttachmentServiceErrorKind::InvalidArgument
        }
        SkillPreviewServiceErrorKind::NotFound => SessionSkillAttachmentServiceErrorKind::NotFound,
        SkillPreviewServiceErrorKind::ScopeMismatch => {
            SessionSkillAttachmentServiceErrorKind::Conflict
        }
        SkillPreviewServiceErrorKind::Unavailable => {
            SessionSkillAttachmentServiceErrorKind::Unavailable
        }
        SkillPreviewServiceErrorKind::Internal => SessionSkillAttachmentServiceErrorKind::Internal,
    };
    SessionSkillAttachmentServiceError::new(kind, error.reason_code())
}

fn map_session_skill_state_error(
    error: crate::session::session_skill_state::SessionSkillStateServiceError,
) -> SessionSkillAttachmentServiceError {
    use crate::session::session_skill_state::SessionSkillStateServiceErrorKind as Kind;
    let kind = match error.kind() {
        Kind::InvalidArgument => SessionSkillAttachmentServiceErrorKind::InvalidArgument,
        Kind::NotFound => SessionSkillAttachmentServiceErrorKind::NotFound,
        Kind::Conflict | Kind::ConfirmationRevalidationRequired => {
            SessionSkillAttachmentServiceErrorKind::Conflict
        }
        Kind::PersistenceUnavailable => SessionSkillAttachmentServiceErrorKind::Unavailable,
    };
    SessionSkillAttachmentServiceError::new(kind, error.reason_code())
}

fn skill_evidence<T: serde::Serialize>(
    event_kind: RuntimeEventKind,
    payload: &T,
) -> Result<SkillDiscoveryEvidenceRecord, SessionSkillAttachmentServiceError> {
    Ok(SkillDiscoveryEvidenceRecord {
        event_kind,
        payload_json: serde_json::to_string(payload).map_err(|_| session_skill_internal())?,
    })
}
