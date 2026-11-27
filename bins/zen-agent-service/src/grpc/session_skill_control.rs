#[allow(unused_imports)]
use super::*;

#[tonic::async_trait]
impl ProviderControl for ControlPlaneGrpc {
    async fn get_provider_status(
        &self,
        _request: tonic::Request<GetProviderStatusRequest>,
    ) -> Result<tonic::Response<GetProviderStatusReply>, tonic::Status> {
        Ok(tonic::Response::new(GetProviderStatusReply {
            status: Some(self.provider_status_snapshot().await?),
        }))
    }

    async fn list_models(
        &self,
        _request: tonic::Request<ListModelsRequest>,
    ) -> Result<tonic::Response<ListModelsReply>, tonic::Status> {
        let status = self.active_provider_status().await?;
        Ok(tonic::Response::new(ListModelsReply {
            active_model: status.active_model,
            models: status
                .models
                .into_iter()
                .map(map_model_descriptor)
                .collect(),
        }))
    }

    async fn switch_model(
        &self,
        request: tonic::Request<SwitchModelRequest>,
    ) -> Result<tonic::Response<SwitchModelReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            self.team_resources()
                .require_admin(&actor)
                .await
                .map_err(team_resource_error)?;
        }
        let requested_model = request.into_inner().model;
        let current_profile = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(internal_error)?;
        let current_status = current_profile
            .as_ref()
            .map(resolved_status_from_provider_profile)
            .unwrap_or(self.provider_status()?);
        let selected = current_status
            .models
            .iter()
            .find(|entry| entry.model == requested_model)
            .cloned()
            .ok_or_else(|| tonic::Status::invalid_argument("requested model is not configured"))?;
        let mut next_status = if let Some(profile) = current_profile {
            self.provider_profiles
                .switch_active_model(SwitchActiveModelRequest {
                    profile_name: profile.profile_name,
                    model: requested_model,
                })
                .await
                .map_err(|error| {
                    tonic::Status::invalid_argument(format!(
                        "requested model is not configured: {error}"
                    ))
                })?
                .map(|profile| resolved_status_from_provider_profile(&profile))
                .ok_or_else(|| tonic::Status::not_found("active provider profile not found"))?
        } else {
            resolve_switched_provider_status(&current_status, &selected)
        };
        apply_service_reliability_timeouts(&mut next_status, &self.provider_state.reliability);
        let next_model =
            build_chat_model_from_provider_status(&next_status).map_err(internal_error)?;
        {
            let mut model = self
                .provider_state
                .inner
                .write()
                .map_err(|_| tonic::Status::internal("chat model lock poisoned"))?;
            *model = next_model;
        }
        {
            let mut status = self
                .provider_state
                .status
                .write()
                .map_err(|_| tonic::Status::internal("provider status lock poisoned"))?;
            *status = next_status.clone();
        }

        Ok(tonic::Response::new(SwitchModelReply {
            status: Some(map_provider_status_snapshot(
                next_status,
                self.active_runtime_implementation()?,
                None,
            )),
            previous_model: current_status.active_model,
        }))
    }

    async fn list_provider_profiles(
        &self,
        _request: tonic::Request<ListProviderProfilesRequest>,
    ) -> Result<tonic::Response<ListProviderProfilesReply>, tonic::Status> {
        let profiles = self
            .provider_profiles
            .list_provider_profiles()
            .await
            .map_err(internal_error)?;
        let active_profile_name = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(internal_error)?
            .map(|profile| profile.profile_name.as_str().to_owned())
            .unwrap_or_default();
        Ok(tonic::Response::new(ListProviderProfilesReply {
            active_profile_name,
            profiles: map_provider_profile_snapshots_with_latest(
                &self.provider_profiles,
                &profiles,
            )
            .await
            .map_err(internal_error)?,
        }))
    }

    async fn create_provider_profile(
        &self,
        request: tonic::Request<CreateProviderProfileRequest>,
    ) -> Result<tonic::Response<CreateProviderProfileReply>, tonic::Status> {
        let profile = provider_profile_from_json(&request.into_inner().profile_json)
            .map_err(|error| tonic::Status::invalid_argument(error.to_string()))?;
        let profile = self
            .provider_profiles
            .upsert_provider_profile(profile)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(CreateProviderProfileReply {
            profile: Some(
                map_provider_profile_snapshot_with_latest(&self.provider_profiles, &profile)
                    .await
                    .map_err(internal_error)?,
            ),
        }))
    }

    async fn switch_provider_profile(
        &self,
        request: tonic::Request<SwitchProviderProfileRequest>,
    ) -> Result<tonic::Response<SwitchProviderProfileReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            self.team_resources()
                .require_admin(&actor)
                .await
                .map_err(team_resource_error)?;
        }
        let previous_profile_name = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(internal_error)?
            .map(|profile| profile.profile_name.as_str().to_owned())
            .unwrap_or_default();
        let profile_name = ProviderProfileName::new(request.into_inner().profile_name)
            .map_err(|error| tonic::Status::invalid_argument(error.to_string()))?;
        let profile = self
            .provider_profiles
            .switch_active_provider_profile(SwitchActiveProfileRequest { profile_name })
            .await
            .map_err(internal_error)?
            .ok_or_else(|| tonic::Status::not_found("provider profile not found"))?;
        let mut next_status = resolved_status_from_provider_profile(&profile);
        apply_service_reliability_timeouts(&mut next_status, &self.provider_state.reliability);
        let next_model =
            build_chat_model_from_provider_status(&next_status).map_err(internal_error)?;
        {
            let mut model = self
                .provider_state
                .inner
                .write()
                .map_err(|_| tonic::Status::internal("chat model lock poisoned"))?;
            *model = next_model;
        }
        {
            let mut status = self
                .provider_state
                .status
                .write()
                .map_err(|_| tonic::Status::internal("provider status lock poisoned"))?;
            *status = next_status;
        }

        Ok(tonic::Response::new(SwitchProviderProfileReply {
            profile: Some(
                map_provider_profile_snapshot_with_latest(&self.provider_profiles, &profile)
                    .await
                    .map_err(internal_error)?,
            ),
            previous_profile_name,
        }))
    }

    async fn check_provider_profile(
        &self,
        request: tonic::Request<CheckProviderProfileRequest>,
    ) -> Result<tonic::Response<CheckProviderProfileReply>, tonic::Status> {
        let request = request.into_inner();
        let evidence = zen_agent_app::run_provider_check(
            Arc::new(self.provider_profiles.clone()),
            Arc::new(self.provider_profiles.clone()),
            Arc::new(ProviderCheckRunnerImpl::new(
                (*self.provider_credential_env_keys).clone(),
            )),
            AppProviderCheckRequest {
                profile_name: request.profile_name,
            },
        )
        .await
        .map_err(internal_error)?;

        Ok(tonic::Response::new(CheckProviderProfileReply {
            evidence: Some(map_provider_check_evidence_snapshot(evidence)),
        }))
    }
}

#[tonic::async_trait]
impl ApprovalControl for ControlPlaneGrpc {
    async fn get_approval_decision_summary(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetApprovalDecisionSummaryRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::GetApprovalDecisionSummaryReply>,
        tonic::Status,
    > {
        let actor = self
            .resource_actor(&request)?
            .ok_or_else(|| tonic::Status::unauthenticated("team actor required"))?;
        let summary = self
            .app
            .task()
            .get_approval_decision_summary(request.into_inner().approval_request_id, actor)
            .await
            .map_err(map_approval_error)?;
        Ok(tonic::Response::new(
            zen_agent_proto::control::GetApprovalDecisionSummaryReply {
                approval_request_id: summary.approval_request_id,
                approval_state: summary.approval_state,
                approver_route: summary.approver_route,
                target_project_id: summary.target_project_id,
                safe_action: summary.safe_action,
                argument_shape_json: summary.argument_shape_json,
                expires_at: summary.expires_at,
                updated_at: summary.updated_at,
            },
        ))
    }

    async fn respond_approval(
        &self,
        request: tonic::Request<RespondApprovalRequest>,
    ) -> Result<tonic::Response<RespondApprovalReply>, tonic::Status> {
        let observed_peer = request
            .extensions()
            .get::<tonic::transport::server::TcpConnectInfo>()
            .and_then(|info| info.remote_addr);
        let ingress = if let Some(actor) = self.resource_actor(&request)? {
            // The approval application authorizes this single decision route.
            // A project reviewer never needs access to the owner's private Task.
            zen_agent_app::TrustedIngressContext::remote_http()
                .with_actor(actor)
                .map_err(internal_error)?
        } else {
            zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
                self.control_plane_listener,
                observed_peer,
            )
            .unwrap_or_else(|_| zen_agent_app::TrustedIngressContext::unclassified_control_plane())
        };
        let request = request.into_inner();
        let requested_scope = parse_requested_approval_scope(request.approval_scope)?;
        let app = self.app.clone();
        // Approval resolution also runs the accepted tool/model continuation.
        // Own it independently of this RPC: a client deadline or disconnect must
        // not drop execution after the decision has already been persisted.
        // Awaiting the handle preserves terminal replies for connected callers;
        // dropping the handle leaves the server-owned operation running.
        let reply = tokio::spawn(async move {
            let approval_request_id = request.approval_request_id;
            let result = app
                .task()
                .respond_approval_from_ingress(
                    approval_request_id.clone(),
                    request.decision,
                    request.note,
                    zen_agent_app::RespondApprovalOptions {
                        expected_updated_at: None,
                        remember_for_profile: request.remember_for_profile,
                        requested_scope,
                        session_id: optional_non_blank(request.session_id),
                        turn_id: optional_non_blank(request.turn_id),
                        tool_call_id: optional_non_blank(request.tool_call_id),
                        request_id: optional_non_blank(request.request_id),
                    },
                    ingress,
                )
                .await;
            if result.is_err() {
                tracing::warn!(
                    %approval_request_id,
                    reason_code = "approval.continuation_failed",
                    "approval operation ended with an error"
                );
            }
            result
        })
        .await
        .map_err(|_| tonic::Status::internal("approval.continuation_worker_failed"))?
        .map_err(map_approval_error)?;

        Ok(tonic::Response::new(RespondApprovalReply {
            approval_request_id: reply.approval_request_id,
            approval_state: reply.approval_state,
            task_id: reply.task_id,
            task_lifecycle_state: reply.task_lifecycle_state,
            session_id: reply.session_id,
            turn_id: reply.turn_id,
            tool_call_id: reply.tool_call_id,
            request_id: reply.request_id,
            effective_scope: approval_scope_to_proto(reply.effective_scope),
        }))
    }

    async fn list_remembered_approvals(
        &self,
        _request: tonic::Request<ListRememberedApprovalsRequest>,
    ) -> Result<tonic::Response<ListRememberedApprovalsReply>, tonic::Status> {
        let decisions = self
            .app
            .task()
            .list_remembered_approvals()
            .await
            .map_err(map_approval_error)?;
        Ok(tonic::Response::new(ListRememberedApprovalsReply {
            decisions: decisions
                .into_iter()
                .map(|decision| RememberedApprovalDecisionSnapshot {
                    remembered_approval_id: decision.remembered_approval_id,
                    profile_id: decision.profile_id,
                    pattern_key: decision.pattern_key,
                    decision: decision.decision,
                    note: decision.note,
                    created_at: decision.created_at,
                })
                .collect(),
        }))
    }

    async fn revoke_remembered_approval(
        &self,
        request: tonic::Request<RevokeRememberedApprovalRequest>,
    ) -> Result<tonic::Response<RevokeRememberedApprovalReply>, tonic::Status> {
        let revoked = self
            .app
            .task()
            .revoke_remembered_approval(request.into_inner().remembered_approval_id)
            .await
            .map_err(map_approval_error)?;
        Ok(tonic::Response::new(RevokeRememberedApprovalReply {
            revoked,
        }))
    }
}

#[tonic::async_trait]
impl ProfileControl for ControlPlaneGrpc {
    async fn list_profile_facts(
        &self,
        request: tonic::Request<ListProfileFactsRequest>,
    ) -> Result<tonic::Response<ListProfileFactsReply>, tonic::Status> {
        let owner_id = self
            .resource_actor(&request)?
            .map(|actor| actor.user_id())
            .unwrap_or_else(zen_agent_domain::UserId::local_single_user);
        let request = request.into_inner();
        let state = if request.state.is_empty() {
            None
        } else {
            Some(request.state)
        };
        let facts = self
            .app
            .learning()
            .list_profile_facts_for_owner(&owner_id, state, request.limit as usize)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ListProfileFactsReply {
            facts: facts.into_iter().map(map_profile_fact_snapshot).collect(),
        }))
    }

    async fn get_profile_fact(
        &self,
        request: tonic::Request<GetProfileFactRequest>,
    ) -> Result<tonic::Response<GetProfileFactReply>, tonic::Status> {
        let owner_id = self
            .resource_actor(&request)?
            .map(|actor| actor.user_id())
            .unwrap_or_else(zen_agent_domain::UserId::local_single_user);
        let fact = self
            .app
            .learning()
            .get_profile_fact_for_owner(&owner_id, request.into_inner().profile_fact_id)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(GetProfileFactReply {
            fact: fact.map(map_profile_fact_snapshot),
        }))
    }

    async fn explain_profile_fact(
        &self,
        request: tonic::Request<ExplainProfileFactRequest>,
    ) -> Result<tonic::Response<ExplainProfileFactReply>, tonic::Status> {
        let owner_id = self
            .resource_actor(&request)?
            .map(|actor| actor.user_id())
            .unwrap_or_else(zen_agent_domain::UserId::local_single_user);
        let profile_fact_id = request.into_inner().profile_fact_id;
        let fact = self
            .app
            .learning()
            .get_profile_fact_for_owner(&owner_id, profile_fact_id.clone())
            .await
            .map_err(internal_error)?;
        let Some(fact) = fact else {
            return Err(tonic::Status::not_found("profile fact not found"));
        };
        Ok(tonic::Response::new(ExplainProfileFactReply {
            profile_fact_id,
            explanation: fact.explanation,
            source_experience_ids: fact.source_experience_ids,
        }))
    }

    async fn disable_profile_fact(
        &self,
        request: tonic::Request<DisableProfileFactRequest>,
    ) -> Result<tonic::Response<DisableProfileFactReply>, tonic::Status> {
        let owner_id = self
            .resource_actor(&request)?
            .map(|actor| actor.user_id())
            .unwrap_or_else(zen_agent_domain::UserId::local_single_user);
        let request = request.into_inner();
        let fact = self
            .app
            .learning()
            .disable_profile_fact_for_owner(&owner_id, request.profile_fact_id, request.reason)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(DisableProfileFactReply {
            fact: fact.map(map_profile_fact_snapshot),
        }))
    }

    async fn reset_profile_facts(
        &self,
        request: tonic::Request<ResetProfileFactsRequest>,
    ) -> Result<tonic::Response<ResetProfileFactsReply>, tonic::Status> {
        let owner_id = self
            .resource_actor(&request)?
            .map(|actor| actor.user_id())
            .unwrap_or_else(zen_agent_domain::UserId::local_single_user);
        let reset_count = self
            .app
            .learning()
            .reset_profile_facts_for_owner(&owner_id)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ResetProfileFactsReply { reset_count }))
    }
}

#[tonic::async_trait]
impl SkillLifecycleControl for ControlPlaneGrpc {
    async fn import_skill_candidate(
        &self,
        request: tonic::Request<ImportSkillCandidateRequest>,
    ) -> Result<tonic::Response<ImportSkillCandidateReply>, tonic::Status> {
        let request = request.into_inner();
        let entry = self
            .app
            .learning()
            .import_skill_candidate(request.skill_candidate_id, request.operator_note)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ImportSkillCandidateReply {
            entry: entry.map(map_skill_registry_entry_snapshot),
        }))
    }

    async fn import_skill_package(
        &self,
        request: tonic::Request<ImportSkillPackageRequest>,
    ) -> Result<tonic::Response<ImportSkillPackageReply>, tonic::Status> {
        let request = request.into_inner();
        let entry = self
            .app
            .learning()
            .import_filesystem_skill_package(request.skill_name, request.operator_note)
            .await
            .map_err(map_skill_lifecycle_error)?;
        Ok(tonic::Response::new(ImportSkillPackageReply {
            entry: entry.map(map_skill_registry_entry_snapshot),
        }))
    }

    async fn export_skill_package(
        &self,
        request: tonic::Request<ExportSkillPackageRequest>,
    ) -> Result<tonic::Response<ExportSkillPackageReply>, tonic::Status> {
        let request = request.into_inner();
        let target_package_dir = if request.target_package_dir.is_empty() {
            None
        } else {
            Some(request.target_package_dir)
        };
        let export = self
            .app
            .learning()
            .export_active_skill_version(
                request.skill_registry_entry_id,
                target_package_dir,
                request.overwrite,
                request.operator_note,
            )
            .await
            .map_err(map_skill_lifecycle_error)?;
        Ok(tonic::Response::new(ExportSkillPackageReply {
            export: export.map(map_skill_package_export_snapshot),
        }))
    }

    async fn list_skill_registry_entries(
        &self,
        request: tonic::Request<ListSkillRegistryEntriesRequest>,
    ) -> Result<tonic::Response<ListSkillRegistryEntriesReply>, tonic::Status> {
        let request = request.into_inner();
        let state = if request.state.is_empty() {
            None
        } else {
            Some(request.state)
        };
        let entries = self
            .app
            .learning()
            .list_skill_registry_entries(state, request.limit as usize)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ListSkillRegistryEntriesReply {
            entries: entries
                .into_iter()
                .map(map_skill_registry_entry_snapshot)
                .collect(),
        }))
    }

    async fn activate_skill_version(
        &self,
        request: tonic::Request<ActivateSkillVersionRequest>,
    ) -> Result<tonic::Response<SkillRegistryEntryReply>, tonic::Status> {
        let request = request.into_inner();
        let entry = self
            .app
            .learning()
            .activate_skill_version(request.skill_registry_entry_id, request.skill_version_id)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(SkillRegistryEntryReply {
            entry: entry.map(map_skill_registry_entry_snapshot),
        }))
    }

    async fn disable_skill_registry_entry(
        &self,
        request: tonic::Request<DisableSkillRegistryEntryRequest>,
    ) -> Result<tonic::Response<SkillRegistryEntryReply>, tonic::Status> {
        let entry = self
            .app
            .learning()
            .disable_skill_registry_entry(request.into_inner().skill_registry_entry_id)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(SkillRegistryEntryReply {
            entry: entry.map(map_skill_registry_entry_snapshot),
        }))
    }

    async fn retire_skill_registry_entry(
        &self,
        request: tonic::Request<RetireSkillRegistryEntryRequest>,
    ) -> Result<tonic::Response<SkillRegistryEntryReply>, tonic::Status> {
        let entry = self
            .app
            .learning()
            .retire_skill_registry_entry(request.into_inner().skill_registry_entry_id)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(SkillRegistryEntryReply {
            entry: entry.map(map_skill_registry_entry_snapshot),
        }))
    }

    async fn rollback_skill_registry_entry(
        &self,
        request: tonic::Request<RollbackSkillRegistryEntryRequest>,
    ) -> Result<tonic::Response<SkillRegistryEntryReply>, tonic::Status> {
        let request = request.into_inner();
        let entry = self
            .app
            .learning()
            .rollback_skill_registry_entry(
                request.skill_registry_entry_id,
                request.target_skill_version_id,
            )
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(SkillRegistryEntryReply {
            entry: entry.map(map_skill_registry_entry_snapshot),
        }))
    }
}

#[tonic::async_trait]
impl SkillCandidateControl for ControlPlaneGrpc {
    async fn list_skill_candidates(
        &self,
        request: tonic::Request<ListSkillCandidatesRequest>,
    ) -> Result<tonic::Response<ListSkillCandidatesReply>, tonic::Status> {
        let request = request.into_inner();
        let state = if request.state.is_empty() {
            None
        } else {
            Some(request.state)
        };
        let candidates = self
            .app
            .learning()
            .list_skill_candidates(state, request.limit as usize)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ListSkillCandidatesReply {
            candidates: candidates
                .into_iter()
                .map(map_skill_candidate_snapshot)
                .collect(),
        }))
    }

    async fn get_skill_candidate(
        &self,
        request: tonic::Request<GetSkillCandidateRequest>,
    ) -> Result<tonic::Response<GetSkillCandidateReply>, tonic::Status> {
        let candidate = self
            .app
            .learning()
            .get_skill_candidate(request.into_inner().skill_candidate_id)
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(GetSkillCandidateReply {
            candidate: candidate.map(map_skill_candidate_snapshot),
        }))
    }

    async fn review_skill_candidate(
        &self,
        request: tonic::Request<ReviewSkillCandidateRequest>,
    ) -> Result<tonic::Response<ReviewSkillCandidateReply>, tonic::Status> {
        let request = request.into_inner();
        let candidate = match request.decision.as_str() {
            "ACCEPTED" => {
                self.app
                    .learning()
                    .accept_skill_candidate(request.skill_candidate_id, request.operator_note)
                    .await
            }
            "REJECTED" => {
                self.app
                    .learning()
                    .reject_skill_candidate(request.skill_candidate_id, request.operator_note)
                    .await
            }
            "ARCHIVED" => {
                self.app
                    .learning()
                    .archive_skill_candidate(request.skill_candidate_id, request.operator_note)
                    .await
            }
            other => {
                return Err(tonic::Status::invalid_argument(format!(
                    "unsupported skill candidate review decision: {other}"
                )));
            }
        }
        .map_err(internal_error)?;
        Ok(tonic::Response::new(ReviewSkillCandidateReply {
            candidate: candidate.map(map_skill_candidate_snapshot),
        }))
    }
}

#[tonic::async_trait]
impl LearningIntentControl for ControlPlaneGrpc {
    async fn list_learning_intents(
        &self,
        request: tonic::Request<ListLearningIntentsRequest>,
    ) -> Result<tonic::Response<ListLearningIntentsReply>, tonic::Status> {
        let request = request.into_inner();
        let state = if request.state_filter.is_empty() {
            None
        } else {
            Some(request.state_filter)
        };
        let workspace_id = if request.workspace_id.is_empty() {
            "default".to_owned()
        } else {
            request.workspace_id
        };
        let intents = self
            .app
            .learning()
            .list_learning_intents(workspace_id, state, limit_or_default(request.limit, 20))
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ListLearningIntentsReply {
            intents: intents
                .into_iter()
                .map(map_learning_intent_snapshot)
                .collect(),
        }))
    }

    async fn review_learning_intent(
        &self,
        request: tonic::Request<ReviewLearningIntentRequest>,
    ) -> Result<tonic::Response<ReviewLearningIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let intent = self
            .app
            .learning()
            .review_learning_intent(
                request.learning_intent_id,
                request.decision,
                request.reviewed_by,
                request.review_note,
            )
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(ReviewLearningIntentReply {
            intent: intent.map(map_learning_intent_snapshot),
        }))
    }

    async fn route_learning_intent(
        &self,
        request: tonic::Request<RouteLearningIntentRequest>,
    ) -> Result<tonic::Response<RouteLearningIntentReply>, tonic::Status> {
        let request = request.into_inner();
        let intent = self
            .app
            .learning()
            .route_learning_intent(
                request.learning_intent_id,
                request.operator_id,
                request.route_note,
            )
            .await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(RouteLearningIntentReply {
            intent: intent.map(map_learning_intent_snapshot),
        }))
    }
}

#[tonic::async_trait]
impl SessionControl for ControlPlaneGrpc {
    type WatchSessionEventsStream =
        Pin<Box<dyn Stream<Item = Result<WatchSessionEventsReply, tonic::Status>> + Send>>;

    async fn get_session_shell(
        &self,
        _request: tonic::Request<GetSessionShellRequest>,
    ) -> Result<tonic::Response<GetSessionShellReply>, tonic::Status> {
        let shell = self.shell.session_shell();
        Ok(tonic::Response::new(GetSessionShellReply {
            service_name: shell.service_name,
            phase: shell.phase,
            session_store_ready: shell.session_store_ready,
            supported_rpcs: shell.supported_rpcs,
        }))
    }

    async fn start_session(
        &self,
        request: tonic::Request<StartSessionRequest>,
    ) -> Result<tonic::Response<StartSessionReply>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        let working_directory = request.into_inner().working_directory;
        if let Some(actor) = actor {
            let workspace = self
                .team_ingress
                .workspace_files
                .as_ref()
                .ok_or_else(|| tonic::Status::unavailable("workspace unavailable"))?;
            let record = workspace
                .create_session(
                    &actor,
                    None,
                    (!working_directory.is_empty())
                        .then(|| PathBuf::from(working_directory))
                        .as_deref(),
                )
                .await
                .map_err(team_resource_error)?;
            if workspace.session_containers_enabled() {
                workspace
                    .prepare_session(&actor, &record.session_id, &[])
                    .await
                    .map_err(team_resource_error)?;
            }
            return Ok(tonic::Response::new(StartSessionReply {
                session_id: record.session_id.0.to_string(),
                lifecycle_state: record.lifecycle_state.as_str().into(),
                workspace_id: record.workspace_id,
                runtime_event_count: 1,
                last_event_type: "SessionStarted".into(),
                authorization_root: record.authorization_root.to_string_lossy().into_owned(),
                working_directory: record.working_directory.to_string_lossy().into_owned(),
            }));
        }
        let snapshot = self
            .app
            .session()
            .start_session_with_input(zen_agent_app::StartSessionInput {
                requested_working_directory: if working_directory.is_empty() {
                    None
                } else {
                    Some(std::path::PathBuf::from(working_directory))
                },
            })
            .await
            .map_err(map_start_session_error)?;
        Ok(tonic::Response::new(StartSessionReply {
            session_id: snapshot.session_id,
            lifecycle_state: snapshot.lifecycle_state,
            workspace_id: snapshot.workspace_id,
            runtime_event_count: snapshot.runtime_event_count as u64,
            last_event_type: snapshot.last_event_type.unwrap_or_default(),
            authorization_root: snapshot.authorization_root.to_string_lossy().to_string(),
            working_directory: snapshot.working_directory.to_string_lossy().to_string(),
        }))
    }

    async fn validate_session_resource_path(
        &self,
        request: tonic::Request<ValidateSessionResourcePathRequest>,
    ) -> Result<tonic::Response<ValidateSessionResourcePathReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            self.require_resource_session(&actor, &request.get_ref().session_id)
                .await?;
        }
        let request = request.into_inner();
        let session = self
            .app
            .session()
            .get_session(request.session_id)
            .await
            .map_err(|_| tonic::Status::not_found("session not found"))?
            .ok_or_else(|| tonic::Status::not_found("session not found"))?;
        let candidate = PathBuf::from(request.candidate_path);
        if !candidate.is_absolute() {
            return Err(tonic::Status::invalid_argument(
                "session.resource_path.must_be_absolute",
            ));
        }
        let authorization_root = std::fs::canonicalize(&session.authorization_root)
            .map_err(|_| tonic::Status::internal("session authorization root unavailable"))?;
        let canonical_path = std::fs::canonicalize(candidate).map_err(|_| {
            tonic::Status::invalid_argument("session.resource_path.canonicalization_failed")
        })?;
        if !canonical_path.starts_with(&authorization_root) {
            return Err(tonic::Status::invalid_argument(
                "session.resource_path.outside_authorization_root",
            ));
        }

        Ok(tonic::Response::new(ValidateSessionResourcePathReply {
            canonical_path: canonical_path.to_string_lossy().to_string(),
        }))
    }

    async fn get_session(
        &self,
        request: tonic::Request<GetSessionRequest>,
    ) -> Result<tonic::Response<GetSessionReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            self.require_resource_session(&actor, &request.get_ref().session_id)
                .await?;
        }
        let snapshot = self
            .app
            .session()
            .get_session(request.into_inner().session_id)
            .await
            .map_err(internal_error)?;
        let Some(snapshot) = snapshot else {
            return Err(tonic::Status::not_found("session not found"));
        };
        Ok(tonic::Response::new(GetSessionReply {
            session_id: snapshot.session_id,
            lifecycle_state: snapshot.lifecycle_state,
            workspace_id: snapshot.workspace_id,
            runtime_event_count: snapshot.runtime_event_count as u64,
            last_event_type: snapshot.last_event_type.unwrap_or_default(),
            latest_task_id: snapshot.latest_task_id.unwrap_or_default(),
            latest_task_lifecycle_state: snapshot.latest_task_lifecycle_state.unwrap_or_default(),
            latest_approval_request_id: snapshot.latest_approval_request_id.unwrap_or_default(),
            latest_approval_request_state: snapshot
                .latest_approval_request_state
                .unwrap_or_default(),
            latest_background_job_id: snapshot.latest_background_job_id.unwrap_or_default(),
            latest_background_job_state: snapshot.latest_background_job_state.unwrap_or_default(),
            authorization_root: snapshot.authorization_root.to_string_lossy().to_string(),
            working_directory: snapshot.working_directory.to_string_lossy().to_string(),
        }))
    }

    async fn list_sessions(
        &self,
        request: tonic::Request<ListSessionsRequest>,
    ) -> Result<tonic::Response<ListSessionsReply>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        let request = request.into_inner();
        let status_filter =
            (!request.status_filter.trim().is_empty()).then_some(request.status_filter);
        let snapshot = if let Some(actor) = actor {
            let query = zen_agent_ports::SessionListQuery {
                limit: request.limit as usize,
                status_filter: status_filter
                    .as_deref()
                    .map(|v| match v.trim().to_ascii_uppercase().as_str() {
                        "IDLE" => Ok(zen_agent_domain::SessionLifecycleState::Idle),
                        "INTERRUPTED" => Ok(zen_agent_domain::SessionLifecycleState::Interrupted),
                        _ => Err(tonic::Status::invalid_argument("invalid status")),
                    })
                    .transpose()?,
            };
            let records = self
                .team_resources()
                .list_sessions(&actor, query, None)
                .await
                .map_err(team_resource_error)?;
            let mut items = Vec::with_capacity(records.len());
            for record in records {
                let snapshot = self
                    .app
                    .session()
                    .get_session(record.session_id.0.to_string())
                    .await
                    .map_err(team_resource_error)?
                    .ok_or_else(|| tonic::Status::not_found("resource not found"))?;
                items.push(zen_agent_app::SessionListItemSnapshot {
                    session_id: snapshot.session_id,
                    lifecycle_state: snapshot.lifecycle_state,
                    workspace_id: snapshot.workspace_id,
                    runtime_event_count: snapshot.runtime_event_count,
                    last_event_type: snapshot.last_event_type,
                    last_activity_at: record
                        .updated_at
                        .format(&time::format_description::well_known::Rfc3339)
                        .map_err(|_| tonic::Status::internal("resource unavailable"))?,
                    title_summary: String::new(),
                    authorization_root: snapshot.authorization_root,
                    working_directory: snapshot.working_directory,
                });
            }
            zen_agent_app::SessionListSnapshot { items }
        } else {
            self.app
                .session()
                .list_sessions(request.limit as usize, status_filter)
                .await
                .map_err(map_app_service_error)?
        };
        Ok(tonic::Response::new(ListSessionsReply {
            items: snapshot
                .items
                .into_iter()
                .map(|item| ListSessionItem {
                    session_id: item.session_id,
                    lifecycle_state: item.lifecycle_state,
                    workspace_id: item.workspace_id,
                    runtime_event_count: item.runtime_event_count as u64,
                    last_event_type: item.last_event_type.unwrap_or_default(),
                    last_activity_at: item.last_activity_at,
                    title_summary: item.title_summary,
                    authorization_root: item.authorization_root.to_string_lossy().to_string(),
                    working_directory: item.working_directory.to_string_lossy().to_string(),
                })
                .collect(),
        }))
    }

    async fn submit_prompt(
        &self,
        request: tonic::Request<SubmitPromptRequest>,
    ) -> Result<tonic::Response<SubmitPromptReply>, tonic::Status> {
        let observed_peer = request
            .extensions()
            .get::<tonic::transport::server::TcpConnectInfo>()
            .and_then(|info| info.remote_addr);
        let ingress = if let Some(actor) = self.resource_actor(&request)? {
            self.require_resource_session(&actor, &request.get_ref().session_id)
                .await?;
            zen_agent_app::TrustedIngressContext::remote_http()
                .with_actor(actor)
                .map_err(internal_error)?
        } else {
            zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
                self.control_plane_listener,
                observed_peer,
            )
            .unwrap_or_else(|_| zen_agent_app::TrustedIngressContext::unclassified_control_plane())
        };
        submit_prompt_with_ingress(self, request.into_inner(), ingress).await
    }

    async fn submit_acp_prompt(
        &self,
        request: tonic::Request<SubmitPromptRequest>,
    ) -> Result<tonic::Response<SubmitPromptReply>, tonic::Status> {
        submit_prompt_with_ingress(
            self,
            request.into_inner(),
            zen_agent_app::TrustedIngressContext::acp_bridge(),
        )
        .await
    }

    async fn interrupt_session(
        &self,
        request: tonic::Request<InterruptSessionRequest>,
    ) -> Result<tonic::Response<InterruptSessionReply>, tonic::Status> {
        let reply = self
            .app
            .session()
            .interrupt_session(request.into_inner().session_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(InterruptSessionReply {
            session_id: reply.session_id,
            lifecycle_state: reply.lifecycle_state,
            workspace_id: reply.workspace_id,
            runtime_event_count: reply.runtime_event_count as u64,
            last_event_type: reply.last_event_type.unwrap_or_default(),
            authorization_root: reply.authorization_root.to_string_lossy().to_string(),
            working_directory: reply.working_directory.to_string_lossy().to_string(),
        }))
    }

    async fn cancel_turn(
        &self,
        request: tonic::Request<CancelTurnRequest>,
    ) -> Result<tonic::Response<CancelTurnReply>, tonic::Status> {
        let request = request.into_inner();
        let reply = self
            .app
            .session()
            .cancel_turn(zen_agent_app::CancelTurnInput {
                session_id: request.session_id,
                turn_id: request.turn_id,
                reason: request.reason,
                request_id: request.request_id,
            })
            .await
            .map_err(map_cancel_turn_error)?;

        Ok(tonic::Response::new(CancelTurnReply {
            session_id: reply.session_id,
            turn_id: reply.turn_id,
            outcome: match reply.outcome {
                zen_agent_app::CancelTurnOutcome::Accepted => {
                    ProtoCancelTurnOutcome::Accepted as i32
                }
                zen_agent_app::CancelTurnOutcome::AlreadyCancelling => {
                    ProtoCancelTurnOutcome::AlreadyCancelling as i32
                }
                zen_agent_app::CancelTurnOutcome::AlreadyTerminal => {
                    ProtoCancelTurnOutcome::AlreadyTerminal as i32
                }
                zen_agent_app::CancelTurnOutcome::NotFound => {
                    ProtoCancelTurnOutcome::NotFound as i32
                }
            },
            terminal_state: reply.terminal_state.unwrap_or_default(),
            last_event_sequence: reply.last_event_sequence,
        }))
    }

    async fn resume_session(
        &self,
        request: tonic::Request<ResumeSessionRequest>,
    ) -> Result<tonic::Response<ResumeSessionReply>, tonic::Status> {
        let reply = self
            .app
            .session()
            .resume_session(request.into_inner().session_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(ResumeSessionReply {
            session_id: reply.session_id,
            lifecycle_state: reply.lifecycle_state,
            workspace_id: reply.workspace_id,
            runtime_event_count: reply.runtime_event_count as u64,
            last_event_type: reply.last_event_type.unwrap_or_default(),
            authorization_root: reply.authorization_root.to_string_lossy().to_string(),
            working_directory: reply.working_directory.to_string_lossy().to_string(),
        }))
    }

    async fn get_session_transcript(
        &self,
        request: tonic::Request<GetSessionTranscriptRequest>,
    ) -> Result<tonic::Response<GetSessionTranscriptReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            self.require_resource_session(&actor, &request.get_ref().session_id)
                .await?;
        }
        let snapshot = self
            .app
            .session()
            .get_session_transcript(request.into_inner().session_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetSessionTranscriptReply {
            session_id: snapshot.session_id,
            items: snapshot
                .items
                .into_iter()
                .map(|item| TranscriptItem {
                    sequence_no: item.sequence_no as u64,
                    role: item.role,
                    text: item.text,
                    source_event_type: item.source_event_type,
                    recorded_at: item.recorded_at,
                })
                .collect(),
            runtime_event_count: snapshot.runtime_event_count as u64,
            last_event_type: snapshot.last_event_type.unwrap_or_default(),
        }))
    }

    async fn watch_session_events(
        &self,
        request: tonic::Request<WatchSessionEventsRequest>,
    ) -> Result<tonic::Response<Self::WatchSessionEventsStream>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        let stream_token = if actor.is_some() {
            let bearer = request
                .metadata()
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .ok_or_else(|| tonic::Status::unauthenticated("invalid_token"))?;
            Some(crate::team_auth::TeamTokenHash(
                zen_agent_app::team_auth::credential_hash(bearer),
            ))
        } else {
            None
        };
        if let Some(actor) = &actor {
            self.require_resource_session(actor, &request.get_ref().session_id)
                .await?;
        }
        let resource_store = self.provider_profiles.clone();
        let request = request.into_inner();
        let session_id = request.session_id;
        let after_sequence_no = request.after_sequence_no as i64;
        let requested_after_sequence_no = request.after_sequence_no;
        let replay_limit = if request.replay_limit == 0 {
            256usize
        } else {
            (request.replay_limit as usize).clamp(1, 512)
        };

        let snapshot = self
            .app
            .session()
            .get_session(session_id.clone())
            .await
            .map_err(map_app_service_error)?
            .ok_or_else(|| tonic::Status::not_found("session not found"))?;

        if requested_after_sequence_no > snapshot.runtime_event_count as u64 {
            let payload_json = format!(
                "{{\"requested_after_sequence_no\":{},\"latest_sequence_no\":{},\"reason\":\"requested cursor is beyond latest session runtime event\"}}",
                requested_after_sequence_no, snapshot.runtime_event_count
            );
            let reply = WatchSessionEventsReply {
                session_id,
                sequence_no: snapshot.runtime_event_count as u64,
                event_type: "WatchCursorOutOfRange".to_owned(),
                payload_json,
                recorded_at: OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc3339)
                    .map_err(|error| internal_error(error.into()))?,
                requested_after_sequence_no,
                latest_sequence_no: snapshot.runtime_event_count as u64,
                replay_kind: "CURSOR_OUT_OF_RANGE".to_owned(),
                stream_terminal: true,
            };
            return Ok(tonic::Response::new(
                Box::pin(tokio_stream::iter(vec![Ok(reply)])) as Self::WatchSessionEventsStream,
            ));
        }

        let runner = self.app.session_event_watch_runner();
        let mut event_rx = self.provider_profiles.subscribe_runtime_events();
        let mut revocation_rx = self.provider_profiles.subscribe_revocations();
        let watched_session_id = uuid::Uuid::parse_str(&session_id)
            .ok()
            .map(zen_agent_domain::SessionId);
        let (tx, rx) = mpsc::channel(16);

        tokio::spawn(async move {
            let mut last_seen = after_sequence_no;
            let mut caught_up_once = false;

            loop {
                if let Some(actor) = &actor {
                    if let Some(token) = &stream_token {
                        if token.require_current(&resource_store, actor).await.is_err() {
                            let _ = tx
                                .send(Err(tonic::Status::unauthenticated("invalid_token")))
                                .await;
                            return;
                        }
                    }
                    let resources = zen_agent_app::team_resources::TeamResourceService::new(
                        Arc::new(resource_store.clone()),
                    );
                    let id =
                        zen_agent_domain::SessionId(match uuid::Uuid::parse_str(&session_id) {
                            Ok(id) => id,
                            Err(_) => return,
                        });
                    if !resources
                        .get_session(actor, &id)
                        .await
                        .is_ok_and(|record| record.is_some())
                    {
                        let _ = tx
                            .send(Err(tonic::Status::permission_denied(
                                "resource not permitted",
                            )))
                            .await;
                        return;
                    }
                }
                let latest_sequence_no = match runner.get_session(session_id.clone()).await {
                    Ok(Some(session)) => session.runtime_event_count as u64,
                    Ok(None) => {
                        let _ = tx
                            .send(Err(tonic::Status::not_found("session not found")))
                            .await;
                        return;
                    }
                    Err(error) => {
                        let _ = tx.send(Err(map_app_service_error(error))).await;
                        return;
                    }
                };
                let events = if let Some(actor) = &actor {
                    let resources = zen_agent_app::team_resources::TeamResourceService::new(
                        Arc::new(resource_store.clone()),
                    );
                    let id = zen_agent_domain::SessionId(
                        uuid::Uuid::parse_str(&session_id).expect("validated session"),
                    );
                    resources
                        .events(actor, &id, last_seen, replay_limit)
                        .await
                        .and_then(|records| {
                            records
                                .into_iter()
                                .map(|record| {
                                    Ok(zen_agent_app::RuntimeEventDeltaSnapshot {
                                        sequence_no: record.sequence_no,
                                        event_kind: record.event_kind.as_str().into(),
                                        payload_json: record.payload_json,
                                        recorded_at: record.recorded_at.format(
                                            &time::format_description::well_known::Rfc3339,
                                        )?,
                                    })
                                })
                                .collect()
                        })
                } else {
                    runner
                        .list_runtime_events_after_bounded(
                            session_id.clone(),
                            last_seen,
                            replay_limit,
                        )
                        .await
                };
                match events {
                    Ok(events) => {
                        let had_events = !events.is_empty();
                        if !had_events {
                            caught_up_once = true;
                        }
                        for event in events {
                            last_seen = event.sequence_no;
                            let replay_kind = if caught_up_once { "LIVE" } else { "REPLAY" };
                            let Ok(permit) = tx.reserve().await else {
                                return;
                            };
                            if let (Some(actor), Some(token)) = (&actor, &stream_token) {
                                let resources =
                                    zen_agent_app::team_resources::TeamResourceService::new(
                                        Arc::new(resource_store.clone()),
                                    );
                                let id = zen_agent_domain::SessionId(
                                    uuid::Uuid::parse_str(&session_id).expect("validated session"),
                                );
                                if token.require_current(&resource_store, actor).await.is_err()
                                    || !resources
                                        .get_session(actor, &id)
                                        .await
                                        .is_ok_and(|s| s.is_some())
                                {
                                    permit.send(Err(tonic::Status::permission_denied(
                                        "resource not permitted",
                                    )));
                                    return;
                                }
                            }
                            permit.send(Ok(WatchSessionEventsReply {
                                session_id: session_id.clone(),
                                sequence_no: event.sequence_no as u64,
                                event_type: event.event_kind,
                                payload_json: event.payload_json,
                                recorded_at: event.recorded_at,
                                requested_after_sequence_no,
                                latest_sequence_no,
                                replay_kind: replay_kind.to_owned(),
                                stream_terminal: false,
                            }));
                        }
                        if had_events && last_seen >= latest_sequence_no as i64 {
                            caught_up_once = true;
                        }
                    }
                    Err(error) => {
                        let _ = tx.send(Err(map_app_service_error(error))).await;
                        return;
                    }
                }

                let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
                loop {
                    tokio::select! {
                        _ = tx.closed() => return,
                        _ = tokio::time::sleep_until(deadline) => break,
                        rev = revocation_rx.recv() => {
                            match rev {
                                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                            }
                        }
                        notice = event_rx.recv() => {
                            match notice {
                                Ok(zen_agent_adapters::RuntimeEventNotice::Session(sid))
                                    if watched_session_id.as_ref() == Some(&sid) => break,
                                Ok(_) => continue,
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                            }
                        }
                    }
                }
            }
        });

        Ok(tonic::Response::new(
            Box::pin(ReceiverStream::new(rx)) as Self::WatchSessionEventsStream
        ))
    }
}

#[tonic::async_trait]
impl MemoryEvidenceControl for ControlPlaneGrpc {
    async fn list_memory_evidence(
        &self,
        request: tonic::Request<ListMemoryEvidenceRequest>,
    ) -> Result<tonic::Response<ListMemoryEvidenceReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }

        let limit = limit_or_default(request.limit, 20);
        let chunks = match request.scope.as_str() {
            "GOAL" => {
                if request.goal_id.trim().is_empty() {
                    return Err(tonic::Status::invalid_argument(
                        "goal_id is required for GOAL scope",
                    ));
                }
                let Some(goal) = self
                    .app
                    .stewardship()
                    .get_stewardship_goal(&request.goal_id)
                    .await
                    .map_err(map_stewardship_error)?
                else {
                    return Ok(tonic::Response::new(ListMemoryEvidenceReply {
                        chunks: Vec::new(),
                    }));
                };
                if goal.workspace_id != request.workspace_id {
                    return Err(tonic::Status::invalid_argument(
                        "goal does not belong to workspace_id",
                    ));
                }
                self.app
                    .memory()
                    .list_memory_evidence_for_goal(request.goal_id, limit)
                    .await
                    .map_err(map_app_service_error)?
            }
            "SESSION" => {
                if request.session_id.trim().is_empty() {
                    return Err(tonic::Status::invalid_argument(
                        "session_id is required for SESSION scope",
                    ));
                }
                let Some(session) = self
                    .app
                    .session()
                    .get_session(request.session_id.clone())
                    .await
                    .map_err(map_app_service_error)?
                else {
                    return Ok(tonic::Response::new(ListMemoryEvidenceReply {
                        chunks: Vec::new(),
                    }));
                };
                if session.workspace_id != request.workspace_id {
                    return Err(tonic::Status::invalid_argument(
                        "session does not belong to workspace_id",
                    ));
                }
                self.app
                    .memory()
                    .list_memory_evidence_for_session(request.session_id, limit)
                    .await
                    .map_err(map_app_service_error)?
            }
            "WORKSPACE" => self
                .app
                .memory()
                .list_memory_evidence_for_workspace(request.workspace_id, limit)
                .await
                .map_err(map_app_service_error)?,
            other => {
                return Err(tonic::Status::invalid_argument(format!(
                    "unsupported memory evidence scope: {other}"
                )));
            }
        };

        Ok(tonic::Response::new(ListMemoryEvidenceReply {
            chunks: chunks
                .into_iter()
                .map(map_memory_evidence_snapshot)
                .collect(),
        }))
    }

    async fn recall_memory_on_demand(
        &self,
        request: tonic::Request<RecallMemoryOnDemandRequest>,
    ) -> Result<tonic::Response<RecallMemoryOnDemandReply>, tonic::Status> {
        let request = request.into_inner();
        let projection = self
            .app
            .memory()
            .recall_memory_on_demand(zen_agent_app::MemoryOnDemandRecallInput {
                workspace_id: request.workspace_id,
                session_id: request.session_id,
                query_text: request.query_text,
                scopes: request.scopes,
                limit: request.limit as usize,
                min_score: request.min_score,
                char_budget: request.char_budget.unwrap_or(4096) as usize,
            })
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(RecallMemoryOnDemandReply {
            state: projection.state,
            reason: projection.reason,
            summary: projection.summary,
            citations: projection
                .citations
                .into_iter()
                .map(map_memory_recall_citation_snapshot)
                .collect(),
            rendered_chars: projection.rendered_chars as u64,
            adapter_path: projection.adapter_path,
            candidate_count: projection.candidate_count,
            scored_count: projection.scored_count,
            post_min_score_count: projection.post_min_score_count,
            selected_count: projection.selected_count,
            zero_match_bucket: projection.zero_match_bucket,
            degraded_reason: projection.degraded_reason,
            top_result_breakdown: projection.top_result_breakdown,
        }))
    }

    async fn get_memory_quality(
        &self,
        request: tonic::Request<GetMemoryQualityRequest>,
    ) -> Result<tonic::Response<GetMemoryQualityReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }

        let snapshot = self
            .app
            .memory()
            .inspect_memory_quality(&request.workspace_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetMemoryQualityReply {
            snapshot: Some(map_memory_quality_snapshot(snapshot)),
        }))
    }

    async fn list_memory_importance(
        &self,
        request: tonic::Request<ListMemoryImportanceRequest>,
    ) -> Result<tonic::Response<ListMemoryImportanceReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }

        let review_state = request.review_state.trim().to_ascii_lowercase();
        let limit = if request.limit == 0 {
            20
        } else {
            request.limit
        };
        let records = self
            .app
            .memory()
            .list_latest_memory_importance(&request.workspace_id, limit)
            .await
            .map_err(map_app_service_error)?;
        let records = records
            .into_iter()
            .filter(|record| {
                review_state.is_empty() || record.review_state.as_str() == review_state.as_str()
            })
            .map(map_memory_importance_snapshot)
            .collect();

        Ok(tonic::Response::new(ListMemoryImportanceReply { records }))
    }

    async fn commit_memory_importance(
        &self,
        request: tonic::Request<CommitMemoryImportanceRequest>,
    ) -> Result<tonic::Response<CommitMemoryImportanceReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }
        if request.memory_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("memory_id is required"));
        }

        let record = self
            .app
            .memory()
            .commit_memory_importance(
                request.workspace_id,
                request.memory_id,
                request.operator_note,
            )
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(CommitMemoryImportanceReply {
            record: Some(map_memory_importance_snapshot(record)),
        }))
    }

    async fn override_memory_importance(
        &self,
        request: tonic::Request<OverrideMemoryImportanceRequest>,
    ) -> Result<tonic::Response<OverrideMemoryImportanceReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }
        if request.memory_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("memory_id is required"));
        }
        let tag = parse_memory_importance_tag(&request.tag)?;
        let signal = memory_importance_signal_for_tag(tag);
        let record = self
            .app
            .memory()
            .override_memory_importance(
                request.workspace_id,
                request.memory_id,
                tag,
                signal,
                request.operator_note,
            )
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(OverrideMemoryImportanceReply {
            record: Some(map_memory_importance_snapshot(record)),
        }))
    }
}
