#[allow(unused_imports)]
use super::*;
use zen_agent_proto::control::skill_control_server::SkillControl;
#[allow(unused_imports)]
use zen_agent_proto::control::*;

fn parse_optional_workspace_id(value: Option<String>) -> Option<zen_agent_domain::WorkspaceId> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| zen_agent_domain::WorkspaceId(id.to_owned()))
}

impl ControlPlaneGrpc {
    async fn project_skill_daily_plan(
        &self,
        request: zen_agent_app::PreviewSkillDailyPlanRequest,
    ) -> Result<SkillDailyPlanSnapshot, tonic::Status> {
        let snapshot = self
            .app
            .extensions()
            .preview_skill_daily_plan(request)
            .await
            .map_err(mappers::map_skill_daily_plan_error)?;
        mappers::map_skill_daily_plan_snapshot(&snapshot)
    }

    async fn record_team_skill_audit(
        &self,
        actor: &zen_agent_domain::ActorContext,
        action: &str,
        resource_id: Option<&str>,
    ) {
        #[cfg(feature = "edition-team")]
        if let Some(store) = &self.team_ingress.team_audit {
            if let Ok(mut event) = zen_agent_domain::TeamAuditEvent::new(Some(actor), action) {
                event.execution_status = Some("completed".to_owned());
                event.dedup_key =
                    resource_id.map(|id| format!("skill:{action}:{id}:{}", event.event_id));
                let _ =
                    zen_agent_ports::TeamAuditPort::append_detached(store.as_ref(), &event).await;
            }
        }
        #[cfg(not(feature = "edition-team"))]
        {
            let _ = (actor, action, resource_id);
        }
    }

    fn require_skill_admin<T>(
        &self,
        request: &tonic::Request<T>,
    ) -> Result<Option<zen_agent_domain::ActorContext>, tonic::Status> {
        let actor = self.resource_actor(request)?;
        if let Some(actor) = &actor {
            if !actor.is_admin() {
                return Err(tonic::Status::permission_denied("team.admin_required"));
            }
        }
        Ok(actor)
    }

    async fn require_skill_session_owner<T>(
        &self,
        request: &tonic::Request<T>,
        session_id: &str,
    ) -> Result<Option<zen_agent_domain::ActorContext>, tonic::Status> {
        let actor = self.resource_actor(request)?;
        if let Some(actor) = &actor {
            self.require_resource_session(actor, session_id).await?;
        }
        Ok(actor)
    }

    async fn require_skill_feedback_resources(
        &self,
        actor: &zen_agent_domain::ActorContext,
        request: &RecordExplicitSkillFeedbackRequest,
    ) -> Result<(), tonic::Status> {
        let not_found = || tonic::Status::not_found("resource not found");
        let parse_id = |value: &str| uuid::Uuid::parse_str(value.trim()).map_err(|_| not_found());
        let resources = self.team_resources();
        let workspace = request.workspace_id.trim().to_ascii_lowercase();
        let session_id = request
            .session_id
            .as_deref()
            .map(parse_id)
            .transpose()?
            .map(zen_agent_domain::SessionId);
        if let Some(id) = &session_id {
            resources
                .get_session(actor, id)
                .await
                .map_err(team_resource_error)?
                .filter(|session| session.workspace_id == workspace)
                .ok_or_else(not_found)?;
        }
        if let Some(id) = request.task_id.as_deref() {
            resources
                .get_task(actor, &zen_agent_domain::TaskId(parse_id(id)?))
                .await
                .map_err(team_resource_error)?
                .filter(|task| {
                    task.workspace_id == workspace
                        && session_id.as_ref().is_none_or(|id| id == &task.session_id)
                })
                .ok_or_else(not_found)?;
        }
        Ok(())
    }
}

#[tonic::async_trait]
impl SkillControl for ControlPlaneGrpc {
    async fn list_skill_catalog(
        &self,
        request: tonic::Request<ListSkillCatalogRequest>,
    ) -> Result<tonic::Response<ListSkillCatalogReply>, tonic::Status> {
        let _actor = self.resource_actor(&request)?;
        let req = request.into_inner();
        let app_req = zen_agent_app::ListSkillCatalogRequest {
            refresh: req.refresh,
        };
        let projection = match parse_optional_workspace_id(req.workspace_id) {
            Some(workspace_id) => self
                .app
                .extensions()
                .list_skill_catalog_for_workspace(&workspace_id, app_req)
                .await
                .map_err(map_skill_catalog_error)?,
            None => self
                .app
                .extensions()
                .list_skill_catalog(app_req)
                .await
                .map_err(map_skill_catalog_error)?,
        };
        Ok(tonic::Response::new(ListSkillCatalogReply {
            projection: Some(map_skill_catalog_projection(projection)?),
        }))
    }

    async fn explain_skill_catalog(
        &self,
        request: tonic::Request<ExplainSkillCatalogRequest>,
    ) -> Result<tonic::Response<ExplainSkillCatalogReply>, tonic::Status> {
        let _actor = self.resource_actor(&request)?;
        self.handle_explain_skill_catalog(request).await
    }

    async fn recommend_skills(
        &self,
        request: tonic::Request<RecommendSkillsRequest>,
    ) -> Result<tonic::Response<RecommendSkillsReply>, tonic::Status> {
        if let Some(session_id) = request
            .get_ref()
            .session_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
        {
            self.require_skill_session_owner(&request, session_id)
                .await?;
        } else {
            let _actor = self.resource_actor(&request)?;
        }
        let req = request.into_inner();
        let workspace_id = parse_optional_workspace_id(req.workspace_id);
        let app_req = zen_agent_app::RecommendSkillsRequest {
            prompt_preview: req.prompt_preview,
            session_id: req.session_id,
            active_skill_names: req.active_skill_names,
            limit: req.limit,
        };
        let snapshot = match workspace_id {
            Some(workspace_id) => self
                .app
                .extensions()
                .recommend_skills_for_workspace(&workspace_id, app_req)
                .await
                .map_err(map_skill_recommendation_error)?,
            None => self
                .app
                .extensions()
                .recommend_skills(app_req)
                .await
                .map_err(map_skill_recommendation_error)?,
        };
        Ok(tonic::Response::new(RecommendSkillsReply {
            snapshot: Some(map_skill_recommendation_snapshot(&snapshot)?),
        }))
    }

    async fn list_skill_packages(
        &self,
        request: tonic::Request<ListSkillPackagesRequest>,
    ) -> Result<tonic::Response<ListSkillPackagesReply>, tonic::Status> {
        let _actor = self.resource_actor(&request)?;
        self.handle_list_skill_packages(request).await
    }

    async fn inspect_skill_package(
        &self,
        request: tonic::Request<InspectSkillPackageRequest>,
    ) -> Result<tonic::Response<InspectSkillPackageReply>, tonic::Status> {
        let _actor = self.resource_actor(&request)?;
        self.handle_inspect_skill_package(request).await
    }

    async fn view_skill_package_file(
        &self,
        request: tonic::Request<ViewSkillPackageFileRequest>,
    ) -> Result<tonic::Response<ViewSkillPackageFileReply>, tonic::Status> {
        let _actor = self.resource_actor(&request)?;
        self.handle_view_skill_package_file(request).await
    }

    async fn set_skill_package_state(
        &self,
        request: tonic::Request<SetSkillPackageStateRequest>,
    ) -> Result<tonic::Response<SetSkillPackageStateReply>, tonic::Status> {
        let actor = self.require_skill_admin(&request)?;
        let skill_name = request.get_ref().skill_name.clone();
        let reply = self.handle_set_skill_package_state(request).await?;
        if let Some(actor) = actor.as_ref() {
            self.record_team_skill_audit(actor, "skill.package.state_updated", Some(&skill_name))
                .await;
        }
        Ok(reply)
    }

    async fn explain_skill_package(
        &self,
        request: tonic::Request<ExplainSkillPackageRequest>,
    ) -> Result<tonic::Response<ExplainSkillPackageReply>, tonic::Status> {
        let _actor = self.resource_actor(&request)?;
        self.handle_explain_skill_package(request).await
    }

    async fn get_skill_usage(
        &self,
        mut request: tonic::Request<GetSkillUsageRequest>,
    ) -> Result<tonic::Response<GetSkillUsageReply>, tonic::Status> {
        if let Some(plan) = request.get_mut().daily_plan.take() {
            self.resource_actor(&request)?;
            let req = request.into_inner();
            if req.session_id.is_some()
                || req.page_size != 0
                || req.page_token.is_some()
                || req.refresh
            {
                return Err(tonic::Status::invalid_argument(
                    "daily plan cannot be combined with session, pagination or refresh options",
                ));
            }
            let snapshot = self
                .project_skill_daily_plan(zen_agent_app::PreviewSkillDailyPlanRequest {
                    workspace_id: req.workspace_id.unwrap_or_else(|| "default".to_owned()),
                    focus_skill_name: plan.focus_skill_name,
                    prompt_preview: plan.prompt_preview,
                    active_skill_names: plan.active_skill_names,
                    limit: plan.limit,
                })
                .await?;
            return Ok(tonic::Response::new(GetSkillUsageReply {
                snapshot: None,
                daily_plan: Some(snapshot),
            }));
        }
        if let Some(session_id) = request
            .get_ref()
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            self.require_skill_session_owner(&request, session_id)
                .await?;
        } else {
            let _actor = self.resource_actor(&request)?;
        }
        let req = request.into_inner();
        let snapshot = match req
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            Some(session_id) => self
                .app
                .extensions()
                .get_session_skill_usage(zen_agent_app::GetSessionSkillUsageRequest {
                    session_id: session_id.to_owned(),
                    page_size: if req.page_size == 0 {
                        20
                    } else {
                        req.page_size
                    },
                    page_token: req.page_token,
                    refresh: req.refresh,
                })
                .await
                .map_err(skill_usage::map_usage_error)?,
            None => self
                .app
                .extensions()
                .get_workspace_skill_usage(zen_agent_app::GetWorkspaceSkillUsageRequest {
                    workspace_id: req.workspace_id,
                    page_size: if req.page_size == 0 {
                        20
                    } else {
                        req.page_size
                    },
                    page_token: req.page_token,
                    refresh: req.refresh,
                })
                .await
                .map_err(skill_usage::map_usage_error)?,
        };
        Ok(tonic::Response::new(GetSkillUsageReply {
            snapshot: Some(skill_usage::map_session_skill_usage_snapshot(&snapshot)),
            daily_plan: None,
        }))
    }

    async fn prepare_skill_use(
        &self,
        request: tonic::Request<PrepareSkillUseRequest>,
    ) -> Result<tonic::Response<PrepareSkillUseReply>, tonic::Status> {
        let session_id = request.get_ref().session_id.clone();
        let _actor = self
            .require_skill_session_owner(&request, &session_id)
            .await?;
        self.handle_prepare_skill_use(request).await
    }

    async fn confirm_skill_use(
        &self,
        request: tonic::Request<ConfirmSkillUseRequest>,
    ) -> Result<tonic::Response<ConfirmSkillUseReply>, tonic::Status> {
        let session_id = request.get_ref().session_id.clone();
        let skill_name = request.get_ref().skill_name.clone();
        let actor = self
            .require_skill_session_owner(&request, &session_id)
            .await?;
        let reply = self.handle_confirm_skill_use(request).await?;
        let attached = reply.get_ref().snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.outcome == zen_agent_app::SkillUseOutcome::Attached.as_str()
        });
        if let Some(actor) = actor.as_ref().filter(|_| attached) {
            self.record_team_skill_audit(actor, "skill.session.confirmed", Some(&skill_name))
                .await;
        }
        Ok(reply)
    }

    async fn preview_skill_for_session(
        &self,
        request: tonic::Request<PreviewSkillForSessionRequest>,
    ) -> Result<tonic::Response<PreviewSkillForSessionReply>, tonic::Status> {
        let session_id = request.get_ref().session_id.clone();
        let _actor = self
            .require_skill_session_owner(&request, &session_id)
            .await?;
        self.handle_preview_skill_for_session(request).await
    }

    async fn resolve_skill_attachment_proposal(
        &self,
        request: tonic::Request<ResolveSkillAttachmentProposalRequest>,
    ) -> Result<tonic::Response<ResolveSkillAttachmentProposalReply>, tonic::Status> {
        let session_id = request.get_ref().session_id.clone();
        let proposal_id = request.get_ref().proposal_id.clone();
        let actor = self
            .require_skill_session_owner(&request, &session_id)
            .await?;
        let reply = self
            .handle_resolve_skill_attachment_proposal(request)
            .await?;
        if let Some(actor) = actor.as_ref() {
            self.record_team_skill_audit(actor, "skill.proposal.resolved", Some(&proposal_id))
                .await;
        }
        Ok(reply)
    }

    async fn attach_session_skill(
        &self,
        request: tonic::Request<AttachSessionSkillRequest>,
    ) -> Result<tonic::Response<AttachSessionSkillReply>, tonic::Status> {
        self.resource_actor(&request)?;
        Err(tonic::Status::failed_precondition(
            "review a proposal with PrepareSkillUse and confirm it with ConfirmSkillUse",
        ))
    }

    async fn detach_session_skill(
        &self,
        request: tonic::Request<DetachSessionSkillRequest>,
    ) -> Result<tonic::Response<DetachSessionSkillReply>, tonic::Status> {
        let session_id = request.get_ref().session_id.clone();
        let skill_name = request.get_ref().skill_name.clone();
        let actor = self
            .require_skill_session_owner(&request, &session_id)
            .await?;
        let reply = self.handle_detach_session_skill(request).await?;
        let detached = reply
            .get_ref()
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.posture == "detached");
        if let Some(actor) = actor.as_ref().filter(|_| detached) {
            self.record_team_skill_audit(actor, "skill.session.detached", Some(&skill_name))
                .await;
        }
        Ok(reply)
    }

    async fn get_session_skill_state(
        &self,
        request: tonic::Request<GetSessionSkillStateRequest>,
    ) -> Result<tonic::Response<GetSessionSkillStateReply>, tonic::Status> {
        let session_id = request.get_ref().session_id.clone();
        let _actor = self
            .require_skill_session_owner(&request, &session_id)
            .await?;
        self.handle_get_session_skill_state(request).await
    }

    async fn set_session_skill_stage(
        &self,
        request: tonic::Request<SetSessionSkillStageRequest>,
    ) -> Result<tonic::Response<SetSessionSkillStageReply>, tonic::Status> {
        let session_id = request.get_ref().session_id.clone();
        let actor = self
            .require_skill_session_owner(&request, &session_id)
            .await?;
        let reply = self.handle_set_session_skill_stage(request).await?;
        if let Some(actor) = actor.as_ref() {
            self.record_team_skill_audit(actor, "skill.session.stage_updated", Some(&session_id))
                .await;
        }
        Ok(reply)
    }

    async fn create_skill_package(
        &self,
        request: tonic::Request<CreateSkillPackageRequest>,
    ) -> Result<tonic::Response<CreateSkillPackageReply>, tonic::Status> {
        let actor = self.require_skill_admin(&request)?;
        let skill_name = request.get_ref().name.clone();
        let reply = self.handle_create_skill_package(request).await?;
        if let Some(actor) = actor.as_ref() {
            self.record_team_skill_audit(actor, "skill.package.created", Some(&skill_name))
                .await;
        }
        Ok(reply)
    }

    async fn check_skill_package(
        &self,
        request: tonic::Request<CheckSkillPackageRequest>,
    ) -> Result<tonic::Response<CheckSkillPackageReply>, tonic::Status> {
        let _actor = self.resource_actor(&request)?;
        self.handle_check_skill_package(request).await
    }

    async fn dry_run_skill_package(
        &self,
        request: tonic::Request<DryRunSkillPackageRequest>,
    ) -> Result<tonic::Response<DryRunSkillPackageReply>, tonic::Status> {
        let _actor = self.resource_actor(&request)?;
        self.handle_dry_run_skill_package(request).await
    }

    async fn record_explicit_skill_feedback(
        &self,
        request: tonic::Request<RecordExplicitSkillFeedbackRequest>,
    ) -> Result<tonic::Response<RecordExplicitSkillFeedbackReply>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        if let Some(actor) = &actor {
            self.require_skill_feedback_resources(actor, request.get_ref())
                .await?;
        }
        let skill_name = request.get_ref().stable_skill_name.clone();
        let reply = self.handle_record_explicit_skill_feedback(request).await?;
        if let Some(actor) = actor.as_ref() {
            self.record_team_skill_audit(actor, "skill.feedback.recorded", Some(&skill_name))
                .await;
        }
        Ok(reply)
    }

    async fn get_skill_effectiveness_feedback(
        &self,
        request: tonic::Request<GetSkillEffectivenessFeedbackRequest>,
    ) -> Result<tonic::Response<GetSkillEffectivenessFeedbackReply>, tonic::Status> {
        let _actor = self.resource_actor(&request)?;
        self.handle_get_skill_effectiveness_feedback(request).await
    }

    async fn list_skill_candidates(
        &self,
        request: tonic::Request<ListSkillCandidatesRequest>,
    ) -> Result<tonic::Response<ListSkillCandidatesReply>, tonic::Status> {
        let _actor = self.resource_actor(&request)?;
        self.handle_list_skill_candidates(request).await
    }

    async fn get_skill_candidate(
        &self,
        request: tonic::Request<GetSkillCandidateRequest>,
    ) -> Result<tonic::Response<GetSkillCandidateReply>, tonic::Status> {
        let _actor = self.resource_actor(&request)?;
        self.handle_get_skill_candidate(request).await
    }

    async fn review_skill_candidate(
        &self,
        request: tonic::Request<ReviewSkillCandidateRequest>,
    ) -> Result<tonic::Response<ReviewSkillCandidateReply>, tonic::Status> {
        let actor = self.require_skill_admin(&request)?;
        let candidate_id = request.get_ref().skill_candidate_id.clone();
        let reply = self.handle_review_skill_candidate(request).await?;
        if let Some(actor) = actor.as_ref() {
            self.record_team_skill_audit(actor, "skill.candidate.reviewed", Some(&candidate_id))
                .await;
        }
        Ok(reply)
    }

    async fn import_skill_candidate(
        &self,
        request: tonic::Request<ImportSkillCandidateRequest>,
    ) -> Result<tonic::Response<ImportSkillCandidateReply>, tonic::Status> {
        let actor = self.require_skill_admin(&request)?;
        let candidate_id = request.get_ref().skill_candidate_id.clone();
        let reply = self.handle_import_skill_candidate(request).await?;
        if let Some(actor) = actor.as_ref() {
            self.record_team_skill_audit(actor, "skill.lifecycle.imported", Some(&candidate_id))
                .await;
        }
        Ok(reply)
    }

    async fn import_skill_package(
        &self,
        request: tonic::Request<ImportSkillPackageRequest>,
    ) -> Result<tonic::Response<ImportSkillPackageReply>, tonic::Status> {
        let actor = self.require_skill_admin(&request)?;
        let skill_name = request.get_ref().skill_name.clone();
        let reply = self.handle_import_skill_package(request).await?;
        if let Some(actor) = actor.as_ref() {
            self.record_team_skill_audit(actor, "skill.lifecycle.imported", Some(&skill_name))
                .await;
        }
        Ok(reply)
    }

    async fn export_skill_package(
        &self,
        request: tonic::Request<ExportSkillPackageRequest>,
    ) -> Result<tonic::Response<ExportSkillPackageReply>, tonic::Status> {
        let actor = self.require_skill_admin(&request)?;
        let entry_id = request.get_ref().skill_registry_entry_id.clone();
        let reply = self.handle_export_skill_package(request).await?;
        if let Some(actor) = actor.as_ref() {
            self.record_team_skill_audit(actor, "skill.lifecycle.exported", Some(&entry_id))
                .await;
        }
        Ok(reply)
    }

    async fn list_skill_registry_entries(
        &self,
        request: tonic::Request<ListSkillRegistryEntriesRequest>,
    ) -> Result<tonic::Response<ListSkillRegistryEntriesReply>, tonic::Status> {
        let _actor = self.resource_actor(&request)?;
        self.handle_list_skill_registry_entries(request).await
    }

    async fn activate_skill_version(
        &self,
        request: tonic::Request<ActivateSkillVersionRequest>,
    ) -> Result<tonic::Response<SkillRegistryEntryReply>, tonic::Status> {
        let actor = self.require_skill_admin(&request)?;
        let entry_id = request.get_ref().skill_registry_entry_id.clone();
        let reply = self.handle_activate_skill_version(request).await?;
        if let Some(actor) = actor.as_ref() {
            self.record_team_skill_audit(actor, "skill.lifecycle.activated", Some(&entry_id))
                .await;
        }
        Ok(reply)
    }

    async fn disable_skill_registry_entry(
        &self,
        request: tonic::Request<DisableSkillRegistryEntryRequest>,
    ) -> Result<tonic::Response<SkillRegistryEntryReply>, tonic::Status> {
        let actor = self.require_skill_admin(&request)?;
        let entry_id = request.get_ref().skill_registry_entry_id.clone();
        let reply = self.handle_disable_skill_registry_entry(request).await?;
        if let Some(actor) = actor.as_ref() {
            self.record_team_skill_audit(actor, "skill.lifecycle.disabled", Some(&entry_id))
                .await;
        }
        Ok(reply)
    }

    async fn retire_skill_registry_entry(
        &self,
        request: tonic::Request<RetireSkillRegistryEntryRequest>,
    ) -> Result<tonic::Response<SkillRegistryEntryReply>, tonic::Status> {
        let actor = self.require_skill_admin(&request)?;
        let entry_id = request.get_ref().skill_registry_entry_id.clone();
        let reply = self.handle_retire_skill_registry_entry(request).await?;
        if let Some(actor) = actor.as_ref() {
            self.record_team_skill_audit(actor, "skill.lifecycle.retired", Some(&entry_id))
                .await;
        }
        Ok(reply)
    }

    async fn rollback_skill_registry_entry(
        &self,
        request: tonic::Request<RollbackSkillRegistryEntryRequest>,
    ) -> Result<tonic::Response<SkillRegistryEntryReply>, tonic::Status> {
        let actor = self.require_skill_admin(&request)?;
        let entry_id = request.get_ref().skill_registry_entry_id.clone();
        let reply = self.handle_rollback_skill_registry_entry(request).await?;
        if let Some(actor) = actor.as_ref() {
            self.record_team_skill_audit(actor, "skill.lifecycle.rolled_back", Some(&entry_id))
                .await;
        }
        Ok(reply)
    }
}
