#[allow(unused_imports)]
use super::*;

impl ControlPlaneGrpc {
    pub(super) async fn handle_import_skill_candidate(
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

    pub(super) async fn handle_import_skill_package(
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

    pub(super) async fn handle_export_skill_package(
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

    pub(super) async fn handle_list_skill_registry_entries(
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

    pub(super) async fn handle_activate_skill_version(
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

    pub(super) async fn handle_disable_skill_registry_entry(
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

    pub(super) async fn handle_retire_skill_registry_entry(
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

    pub(super) async fn handle_rollback_skill_registry_entry(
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

    pub(super) async fn handle_list_skill_candidates(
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

    pub(super) async fn handle_get_skill_candidate(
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

    pub(super) async fn handle_review_skill_candidate(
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
