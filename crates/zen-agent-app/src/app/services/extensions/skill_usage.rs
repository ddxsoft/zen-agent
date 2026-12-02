use super::*;

#[cfg(test)]
mod workspace_tests {
    use super::*;
    use zen_agent_domain::SkillPackageStateRecord;

    #[derive(Debug)]
    struct DisabledPackageState;

    #[async_trait::async_trait]
    impl SkillPackageStateStorePort for DisabledPackageState {
        async fn get_skill_package_state(
            &self,
            _: &WorkspaceId,
            _: &str,
        ) -> Result<Option<SkillPackageStateRecord>> {
            anyhow::bail!("unexpected individual state lookup")
        }

        async fn upsert_skill_package_state(&self, _: SkillPackageStateRecord) -> Result<()> {
            anyhow::bail!("unexpected state write")
        }

        async fn list_skill_package_states(
            &self,
            workspace_id: &WorkspaceId,
        ) -> Result<Vec<SkillPackageStateRecord>> {
            Ok(vec![SkillPackageStateRecord {
                workspace_id: workspace_id.clone(),
                skill_name: "skill.safe-execution".into(),
                runtime_state: SkillPackageRuntimeState::Disabled,
                disabled_reason: None,
                updated_at: OffsetDateTime::UNIX_EPOCH,
            }])
        }

        async fn list_disabled_skill_names(&self, _: &WorkspaceId) -> Result<Vec<String>> {
            anyhow::bail!("separate disabled-name query failed")
        }
    }

    #[tokio::test]
    async fn workspace_usage_uses_the_disabled_state_in_its_catalog_snapshot() -> Result<()> {
        let app = crate::RuntimeBuilder::sqlite_defaults().build().await?;
        let mut service = app.architecture().extensions_service().clone();
        service.deps.package_state = Arc::new(DisabledPackageState);
        let usage = service
            .get_workspace_skill_usage(GetWorkspaceSkillUsageRequest {
                workspace_id: None,
                page_size: 100,
                page_token: None,
                refresh: true,
            })
            .await?;
        assert!(usage.catalog_available);
        let item = usage
            .items
            .iter()
            .find(|item| item.skill_name == "skill.safe-execution")
            .expect("catalog skill in usage");
        assert_eq!(item.admission, SkillUsageAdmission::Disabled);
        Ok(())
    }
}
use crate::extensions::skill_usage::*;
use crate::extensions::skill_usage_projection::*;

impl ExtensionService {
    pub(crate) async fn get_session_skill_usage(
        &self,
        request: GetSessionSkillUsageRequest,
    ) -> Result<SessionSkillUsageSnapshot, SkillUsageError> {
        if !(1..=100).contains(&request.page_size)
            || request
                .page_token
                .as_ref()
                .is_some_and(|token| token.len() > 1024)
        {
            return Err(SkillUsageError::new(
                SkillUsageErrorKind::InvalidArgument,
                "skill.usage.invalid_page",
            ));
        }
        let session_id = GetSessionSkillStateRequest {
            session_id: request.session_id,
        }
        .validate()
        .map_err(usage_mutation_error)?;
        let session = self
            .deps
            .sessions
            .get_session(&session_id)
            .await
            .map_err(|_| usage_unavailable())?
            .ok_or_else(usage_not_found)?;
        let now = OffsetDateTime::now_utc();
        let state = self
            .deps
            .session_skill_state
            .get_state(&session_id, now)
            .await
            .ok()
            .filter(|state| state.session_id == session_id);
        let evaluation = self
            .load_skill_evaluation_snapshot_with_refresh(&session, request.refresh)
            .await
            .ok();
        let catalog_scope = evaluation
            .as_ref()
            .map(|evaluation| evaluation.catalog.scope().opaque_fingerprint())
            .unwrap_or_else(|| "unavailable".into());
        let turn = self.usage_turn_evidence(&session).await;
        let mut items = BTreeMap::<String, SkillUsageItemSnapshot>::new();
        let mut selected = BTreeMap::new();
        if let Some(state) = &state {
            for attachment in &state.active_attachments {
                let name = attachment
                    .skill_identity
                    .stable_skill_name
                    .as_str()
                    .to_owned();
                let selection = match &evaluation {
                    None => SkillUsageSelection::Unavailable,
                    Some(evaluation) => {
                        let preview = PreviewSkillForSessionRequest {
                            session_id: session_id.0.to_string(),
                            skill_name: name.clone(),
                            intent_summary: None,
                        }
                        .validate();
                        match preview {
                            Ok(preview) => match self
                                .evaluate_skill_in_snapshot(
                                    &preview,
                                    attachment.skill_identity.identity_version,
                                    &session,
                                    evaluation,
                                    false,
                                )
                                .await
                            {
                                Ok(current) => {
                                    match current.snapshot.content_identity().proposal_identity() {
                                        Ok(identity)
                                            if identity
                                                .same_binding(&attachment.skill_identity) =>
                                        {
                                            SkillUsageSelection::Current
                                        }
                                        Ok(_) => SkillUsageSelection::Stale,
                                        Err(_) => SkillUsageSelection::Unavailable,
                                    }
                                }
                                Err(error)
                                    if error.kind() == SkillPreviewServiceErrorKind::NotFound =>
                                {
                                    SkillUsageSelection::Stale
                                }
                                Err(_) => SkillUsageSelection::Unavailable,
                            },
                            Err(_) => SkillUsageSelection::Stale,
                        }
                    }
                };
                selected.insert(name, selection);
            }
        }
        if let Some(evaluation) = &evaluation {
            let environment =
                crate::extensions::skill_admission::current_skill_environment(&evaluation.tools);
            let policy = SkillAttachmentPolicy {
                disabled_skill_names: evaluation.disabled_names.clone(),
            };
            for entry in evaluation.catalog.entries() {
                let name = entry.identity().stable_name();
                let Some(package) = evaluation
                    .packages
                    .packages
                    .iter()
                    .find(|package| package.metadata.name == name)
                else {
                    continue;
                };
                let admission = crate::extensions::skill_admission::evaluate_skill_admission(
                    package,
                    &environment,
                    &policy,
                );
                let mut item = empty_usage_item(name, state.is_some(), turn.default_state);
                item.display_name = entry.display_name().into();
                item.purpose = entry.description().into();
                item.admission = admission.posture.into();
                item.reason_codes = admission.reason_codes;
                item.missing_requirement_names = admission.missing_names;
                item.omitted_count = admission.omitted_missing_names as u32;
                items.insert(name.to_owned(), item);
            }
        }
        for (name, selection) in &selected {
            let item = items
                .entry(name.clone())
                .or_insert_with(|| empty_usage_item(name, state.is_some(), turn.default_state));
            item.selection = *selection;
            item.sources.push(SkillUsageSourceSnapshot {
                kind: SkillUsageSourceKind::Session,
                scope: SkillUsageSourceScope::Session,
                stable_name: name.clone(),
                version_id: None,
                effective: self.deps.session_skill_prompt_inheritance_enabled
                    && *selection == SkillUsageSelection::Current
                    && matches!(
                        item.admission,
                        SkillUsageAdmission::Ready | SkillUsageAdmission::Warn
                    ),
            });
            if *selection == SkillUsageSelection::Stale {
                item.reason_codes
                    .push("skill.session.attachment_stale".into());
            }
        }
        let mut sources_available = true;
        match self.deps.skill_registry.list_active_skill_versions().await {
            Err(_) => sources_available = false,
            Ok(versions) => {
                for version in versions {
                    let entry = match self
                        .deps
                        .skill_registry
                        .get_skill_registry_entry(&version.skill_registry_entry_id)
                        .await
                    {
                        Ok(Some(entry)) => entry,
                        _ => {
                            sources_available = false;
                            continue;
                        }
                    };
                    if zen_agent_domain::SessionSkillName::new(entry.stable_name.clone()).is_err() {
                        sources_available = false;
                        continue;
                    }
                    let decision = crate::extensions::skill_attachment_evaluator::evaluate_lifecycle_skill_attachment(entry.clone(), version.clone());
                    let effective = matches!(decision, SkillAttachmentDecision::Attach(_));
                    let global = SkillUsageSourceSnapshot {
                        kind: SkillUsageSourceKind::Lifecycle,
                        scope: SkillUsageSourceScope::Global,
                        stable_name: entry.stable_name.clone(),
                        version_id: Some(version.skill_version_id.0.to_string()),
                        effective,
                    };
                    let item = items.entry(entry.stable_name.clone()).or_insert_with(|| {
                        empty_usage_item(&entry.stable_name, state.is_some(), turn.default_state)
                    });
                    item.sources.push(global.clone());
                    if !evaluation.as_ref().is_some_and(|evaluation| {
                        evaluation
                            .packages
                            .packages
                            .iter()
                            .any(|package| package.metadata.name == entry.stable_name)
                    }) {
                        item.display_name = entry.display_name;
                        item.purpose = entry.description;
                        item.admission = if effective {
                            SkillUsageAdmission::Ready
                        } else {
                            SkillUsageAdmission::Blocked
                        };
                    }
                    if let Some(provenance) = &version.filesystem_provenance {
                        if let Some(item) = items.get_mut(&provenance.package_name) {
                            item.sources.push(global);
                        }
                    }
                }
            }
        }
        for (name, observed) in &turn.items {
            let item = items
                .entry(name.clone())
                .or_insert_with(|| empty_usage_item(name, state.is_some(), turn.default_state));
            item.last_turn = observed.state;
            item.last_turn_reason_codes = observed.reason_codes.clone();
            if let Some(kind) = observed.source {
                item.sources.push(SkillUsageSourceSnapshot {
                    kind,
                    scope: SkillUsageSourceScope::LastTurn,
                    stable_name: name.clone(),
                    version_id: observed.version_id.clone(),
                    effective: observed.state == SkillUsageLastTurn::Used,
                });
            }
        }
        let facts_available = evaluation.is_some() && state.is_some() && sources_available;
        let daily_use_capable = self.deps.skill_daily_use_ui_enabled
            && self.deps.skill_proposal_creation_enabled
            && self.deps.session_skill_prompt_inheritance_enabled;
        for item in items.values_mut() {
            if state.is_none() {
                item.selection = SkillUsageSelection::Unavailable;
                item.reason_codes
                    .push("skill.usage.selection_unavailable".into());
            }
            if evaluation.is_none() {
                item.reason_codes
                    .push("skill.usage.catalog_unavailable".into());
            }
            if !sources_available {
                item.reason_codes
                    .push("skill.usage.sources_unavailable".into());
            }
            if turn.default_state == SkillUsageLastTurn::Unavailable {
                item.reason_codes
                    .push("skill.usage.evidence_unavailable".into());
            }
            let has_package = evaluation.as_ref().is_some_and(|evaluation| {
                evaluation
                    .packages
                    .packages
                    .iter()
                    .any(|package| package.metadata.name == item.skill_name)
            });
            item.primary_action =
                usage_primary_action(item, facts_available, daily_use_capable, has_package);
            item.removal_available = facts_available
                && matches!(
                    item.selection,
                    SkillUsageSelection::Current | SkillUsageSelection::Stale
                );
            if zen_agent_domain::SessionSkillName::new(item.skill_name.clone()).is_err() {
                item.primary_action = if item.removal_available {
                    SkillUsageAction::Remove
                } else {
                    SkillUsageAction::Inspect
                };
            }
            bound_usage_item(item);
        }
        paginate_usage(
            SessionSkillUsageSnapshot {
                session_id: session_id.0.to_string(),
                revision: state.as_ref().map(|state| state.revision),
                daily_use_ui_enabled: self.deps.skill_daily_use_ui_enabled,
                catalog_available: evaluation.is_some(),
                selection_available: state.is_some(),
                sources_available,
                evidence_available: turn.default_state != SkillUsageLastTurn::Unavailable,
                last_turn_id: turn.turn_id.clone(),
                items: items.into_values().collect(),
                next_page_token: None,
                generated_at_unix_secs: now.unix_timestamp(),
                truncated: false,
                omitted_count: 0,
            },
            request.page_size,
            request.page_token.as_deref(),
            &catalog_scope,
            turn.through_sequence_no,
        )
    }

    pub(crate) async fn get_workspace_skill_usage(
        &self,
        request: GetWorkspaceSkillUsageRequest,
    ) -> Result<SessionSkillUsageSnapshot, SkillUsageError> {
        let now = OffsetDateTime::now_utc();
        let workspace_id = request
            .workspace_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|id| zen_agent_domain::WorkspaceId(id.to_owned()))
            .unwrap_or_else(super::operator_workspace_id);
        let evaluation = self
            .load_workspace_skill_evaluation(&workspace_id, request.refresh)
            .await
            .ok();
        let mut items = BTreeMap::<String, SkillUsageItemSnapshot>::new();
        let mut catalog_scope = format!("workspace:{}", workspace_id.0);
        if let Some(evaluation) = &evaluation {
            let catalog = &evaluation.catalog;
            let packages = &evaluation.packages;
            catalog_scope = catalog.scope().opaque_fingerprint();
            let env =
                crate::extensions::skill_admission::current_skill_environment(&evaluation.tools);
            let policy = SkillAttachmentPolicy {
                disabled_skill_names: evaluation.disabled_names.clone(),
            };
            for entry in catalog.entries() {
                let name = entry.identity().stable_name().to_owned();
                let item = items
                    .entry(name.clone())
                    .or_insert_with(|| empty_usage_item(&name, false, SkillUsageLastTurn::NoTurn));
                item.display_name = entry.display_name().to_owned();
                item.purpose = entry.description().to_owned();
                item.selection = SkillUsageSelection::None;
                if let Some(package) = packages
                    .packages
                    .iter()
                    .find(|package| package.metadata.name == name)
                {
                    let admission = crate::extensions::skill_admission::evaluate_skill_admission(
                        package, &env, &policy,
                    );
                    item.admission = admission.posture.into();
                    item.reason_codes.extend(admission.reason_codes);
                    item.missing_requirement_names
                        .extend(admission.missing_names);
                } else {
                    item.admission = SkillUsageAdmission::Unavailable;
                    item.reason_codes
                        .push("skill.usage.catalog_unavailable".into());
                }
            }
        }
        let catalog_available = evaluation.is_some();
        for item in items.values_mut() {
            item.primary_action = usage_primary_action(item, catalog_available, false, true);
            item.removal_available = false;
            bound_usage_item(item);
        }
        paginate_usage(
            SessionSkillUsageSnapshot {
                session_id: String::new(),
                revision: None,
                daily_use_ui_enabled: self.deps.skill_daily_use_ui_enabled,
                catalog_available,
                selection_available: false,
                sources_available: catalog_available,
                evidence_available: true,
                last_turn_id: None,
                items: items.into_values().collect(),
                next_page_token: None,
                generated_at_unix_secs: now.unix_timestamp(),
                truncated: false,
                omitted_count: 0,
            },
            request.page_size,
            request.page_token.as_deref(),
            &catalog_scope,
            None,
        )
    }

    async fn usage_turn_evidence(&self, session: &SessionRecord) -> SkillUsageTurnEvidence {
        let latest = match self
            .deps
            .runtime_events
            .get_latest_submitted_skill_turn(&session.session_id)
            .await
        {
            Ok(None) => {
                return SkillUsageTurnEvidence {
                    default_state: SkillUsageLastTurn::NoTurn,
                    turn_id: None,
                    through_sequence_no: None,
                    items: BTreeMap::new(),
                }
            }
            Ok(Some(latest)) => latest,
            Err(_) => return SkillUsageTurnEvidence::unavailable(),
        };
        let root = match self
            .deps
            .tasks
            .get_task_for_turn(&session.session_id, &latest.turn_id)
            .await
        {
            Ok(Some(root))
                if root.session_id == session.session_id
                    && root.turn_id == latest.turn_id
                    && root.workspace_id == session.workspace_id =>
            {
                root
            }
            _ => return SkillUsageTurnEvidence::unavailable(),
        };
        match self
            .deps
            .task_graphs
            .get_task_graph_edge_by_child(&root.task_id)
            .await
        {
            Ok(None) => {}
            _ => return SkillUsageTurnEvidence::unavailable(),
        }
        match self
            .deps
            .runtime_events
            .read_skill_turn_evidence(&zen_agent_ports::SkillTurnEvidenceQuery {
                session_id: session.session_id.clone(),
                after_sequence_no: latest.prompt_sequence_no,
                through_sequence_no: latest.through_sequence_no,
                limit: 4096,
            })
            .await
        {
            Ok(page) => project_usage_turn_evidence(&latest, &root.task_id.0.to_string(), page),
            Err(_) => SkillUsageTurnEvidence::unavailable(),
        }
    }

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
            capabilities: SkillActionCapabilities::default(),
            reasons: vec![],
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
    review.capabilities =
        crate::extensions::skill_usage_projection::derive_review_capabilities(review);
    review.reasons =
        crate::extensions::skill_usage_projection::describe_reason_codes(&review.reason_codes);
    review.truncated |= review.omitted_count > 0;
    while serde_json::to_vec(review).is_ok_and(|bytes| bytes.len() > 16 * 1024) {
        if review.warnings.pop().is_none()
            && review.reason_codes.pop().is_none()
            && review.missing_requirement_names.pop().is_none()
        {
            break;
        }
        review.reasons =
            crate::extensions::skill_usage_projection::describe_reason_codes(&review.reason_codes);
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

fn empty_usage_item(
    name: &str,
    selection_available: bool,
    last_turn: SkillUsageLastTurn,
) -> SkillUsageItemSnapshot {
    SkillUsageItemSnapshot {
        skill_name: name.to_owned(),
        display_name: name.to_owned(),
        purpose: String::new(),
        admission: SkillUsageAdmission::Unavailable,
        selection: if selection_available {
            SkillUsageSelection::None
        } else {
            SkillUsageSelection::Unavailable
        },
        last_turn,
        last_turn_reason_codes: vec![],
        sources: vec![],
        reason_codes: vec![],
        missing_requirement_names: vec![],
        primary_action: SkillUsageAction::None,
        removal_available: false,
        capabilities: SkillActionCapabilities::default(),
        reasons: vec![],
        truncated: false,
        omitted_count: 0,
    }
}
