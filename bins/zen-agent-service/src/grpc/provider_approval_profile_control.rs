#[allow(unused_imports)]
use super::*;

#[tonic::async_trait]
impl ProviderControl for ControlPlaneGrpc {
    async fn get_provider_status(
        &self,
        _request: tonic::Request<GetProviderStatusRequest>,
    ) -> Result<tonic::Response<GetProviderStatusReply>, tonic::Status> {
        let status = self
            .shared_provider_control()
            .status_snapshot()
            .await
            .map_err(ProviderControlError::into_tonic_status)?;
        Ok(tonic::Response::new(GetProviderStatusReply {
            status: Some(status),
        }))
    }

    async fn list_models(
        &self,
        _request: tonic::Request<ListModelsRequest>,
    ) -> Result<tonic::Response<ListModelsReply>, tonic::Status> {
        let list = self
            .shared_provider_control()
            .list_models()
            .await
            .map_err(ProviderControlError::into_tonic_status)?;
        Ok(tonic::Response::new(ListModelsReply {
            active_model: list.active_model,
            models: list.models.into_iter().map(map_model_descriptor).collect(),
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
        let outcome = self
            .shared_provider_control()
            .switch_model(&requested_model)
            .await
            .map_err(ProviderControlError::into_tonic_status)?;
        Ok(tonic::Response::new(SwitchModelReply {
            status: Some(outcome.status_snapshot),
            previous_model: outcome.previous_model,
        }))
    }

    async fn list_provider_profiles(
        &self,
        _request: tonic::Request<ListProviderProfilesRequest>,
    ) -> Result<tonic::Response<ListProviderProfilesReply>, tonic::Status> {
        let view = self
            .shared_provider_control()
            .list_provider_profiles()
            .await
            .map_err(ProviderControlError::into_tonic_status)?;
        Ok(tonic::Response::new(ListProviderProfilesReply {
            active_profile_name: view.active_profile_name.unwrap_or_default(),
            profiles: view.snapshots,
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
        let profile_name = request.into_inner().profile_name;
        let outcome = self
            .shared_provider_control()
            .switch_provider_profile(&profile_name)
            .await
            .map_err(ProviderControlError::into_tonic_status)?;
        Ok(tonic::Response::new(SwitchProviderProfileReply {
            profile: Some(outcome.profile_snapshot),
            previous_profile_name: outcome.previous_profile_name.unwrap_or_default(),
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
