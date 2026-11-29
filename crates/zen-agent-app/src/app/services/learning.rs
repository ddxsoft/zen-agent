use std::sync::Arc;

mod diagnostics;
mod intents;

use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceRecord, GoalMemoryLinkKind, LearningIntentId, LearningIntentKind,
    LearningIntentReviewState, LearningIntentRouteResult, LearningIntentRouteTarget,
    MemoryEvidenceSourceKind, RuntimeEventKind, RuntimeEventRecord, SessionId, SkillCandidateId,
    SkillCandidateState, SkillContextAttachedPayload, SkillContextBlock, SkillPackageScanVerdict,
    SkillRegistryEntry, SkillRegistryEntryId, SkillRegistryEntryState, SkillTerminalOutcome,
    SkillVersion, SkillVersionId, SkillVersionRolloutState, TaskId, TaskLifecycleState, TaskRecord,
};
use zen_agent_ports::{
    ExperienceRecordStorePort, ExtensionCatalogPort, LearningIntentStorePort, ProfileFactStorePort,
    SkillCandidateStorePort, SkillPackageExportRequest, SkillRegistryStorePort,
};

use crate::{
    app::contracts::{
        LearningDiagnosticsReader, LearningGoalLinkRecorder, LearningIntentDiagnostics,
        LearningMemoryEvidenceRecorder, LearningTaskReader, LearningTerminalProjectionPort,
        ReadinessLearningReader, RuntimeEventJournal, SessionActiveSkillDiagnosticsInput,
        SessionLearningDiagnosticsInput, SessionSkillContextEventDiagnosticsInput,
    },
    build_bootstrap_workspace,
    extensions::catalog_projection::SkillCatalogProjectionCache,
    learning::{
        snapshot::{
            ExperienceRecordSnapshot, LearningIntentSnapshot, ProfileFactSnapshot,
            SkillCandidateSnapshot, SkillPackageExportSnapshot, SkillRegistryEntrySnapshot,
        },
        workflow::{
            experience::{
                build_experience_record_from_terminal_task,
                extract_learning_intents_from_terminal_task,
            },
            profile_projection::derive_profile_fact_update,
            skill_candidate::{
                build_skill_candidate_snapshot, derive_skill_candidate_dedupe_key,
                derive_skill_candidate_update,
            },
            skill_registry::{
                build_imported_skill_version, build_skill_registry_entry_snapshot,
                content_hash_for_filesystem_package, derive_skill_registry_stable_name,
                derive_skill_version_content_hash, render_exported_skill_md,
                skill_md_body_from_package_file, stable_name_for_filesystem_package,
            },
            skill_rollout::ensure_skill_entry_can_activate,
            terminal_projection::{latest_assistant_text, latest_provider_error_payload},
        },
    },
    readiness::snapshot::ReadinessCheckSnapshot,
    shared::parsing::{
        parse_learning_intent_review_state_value, parse_profile_fact_state_value,
        parse_skill_candidate_state_value, parse_skill_registry_entry_state_value,
    },
    task::workflow::tool_calls::latest_tool_outcome_projection,
};

use diagnostics::build_experience_snapshot;
use intents::{build_learning_intent_snapshot, build_profile_fact_snapshot, derive_profile_key};

#[async_trait::async_trait]
impl ReadinessLearningReader for LearningService {
    async fn inspect_learning_readiness_checks(&self) -> Result<Vec<ReadinessCheckSnapshot>> {
        LearningService::inspect_learning_readiness_checks(self).await
    }
}

#[derive(Clone)]
pub(crate) struct LearningServiceDeps {
    pub experiences: Arc<dyn ExperienceRecordStorePort + Send + Sync>,
    pub learning_intents: Arc<dyn LearningIntentStorePort + Send + Sync>,
    pub profiles: Arc<dyn ProfileFactStorePort>,
    pub skill_candidates: Arc<dyn SkillCandidateStorePort>,
    pub skill_registry: Arc<dyn SkillRegistryStorePort>,
    pub skill_catalog_cache: Arc<SkillCatalogProjectionCache>,
    pub tasks: Arc<dyn LearningTaskReader>,
    pub memory_evidence: Arc<dyn LearningMemoryEvidenceRecorder>,
    pub goal_links: Arc<dyn LearningGoalLinkRecorder>,
    pub extension_catalog: Arc<dyn ExtensionCatalogPort>,
    pub journal: Arc<dyn RuntimeEventJournal>,
    pub terminal_projection: Arc<dyn LearningTerminalProjectionPort>,
    pub skill_effectiveness: Arc<crate::SkillEffectivenessLearningService>,
}

#[derive(Clone)]
pub(crate) struct LearningService {
    deps: LearningServiceDeps,
}

impl LearningService {
    pub(crate) fn new(deps: LearningServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "learning"
    }

    #[allow(dead_code)] // effectiveness service accessor for attachment feedback path
    pub(crate) fn skill_effectiveness(&self) -> &crate::SkillEffectivenessLearningService {
        &self.deps.skill_effectiveness
    }

    pub(crate) async fn record_explicit_skill_feedback(
        &self,
        request: crate::ExplicitSkillFeedbackRequest,
    ) -> Result<zen_agent_ports::ApplySkillFeedbackSignalResult, crate::ExplicitSkillFeedbackError>
    {
        self.deps
            .skill_effectiveness
            .record_explicit_feedback(request)
            .await
    }

    pub(crate) async fn get_skill_effectiveness_feedback(
        &self,
        request: crate::GetSkillEffectivenessFeedbackRequest,
    ) -> Result<
        zen_agent_domain::SkillEffectivenessFeedbackSnapshot,
        crate::SkillEffectivenessFeedbackReadError,
    > {
        self.deps
            .skill_effectiveness
            .get_feedback_summary(request)
            .await
    }

    pub(crate) fn inspect_skill_feedback_diagnostics(&self) -> Vec<crate::SkillFeedbackDiagnostic> {
        self.deps.skill_effectiveness.diagnostics()
    }

    pub(crate) async fn get_experience_record_for_task(
        &self,
        task_id: String,
    ) -> Result<Option<ExperienceRecordSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        Ok(self
            .deps
            .experiences
            .get_experience_record_for_task(&task_id)
            .await?
            .map(build_experience_snapshot))
    }

    pub(crate) async fn list_experience_records_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<Vec<ExperienceRecordSnapshot>> {
        let session_id = zen_agent_domain::SessionId(Uuid::parse_str(&session_id)?);
        let records = self
            .deps
            .experiences
            .list_experience_records_for_session(&session_id, limit)
            .await?;
        Ok(records.into_iter().map(build_experience_snapshot).collect())
    }

    pub(crate) async fn list_learning_intents(
        &self,
        workspace_id: String,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<LearningIntentSnapshot>> {
        let parsed_state = state
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(parse_learning_intent_review_state_value)
            .transpose()?;
        let records = self
            .deps
            .learning_intents
            .list_learning_intents(&workspace_id, parsed_state, limit)
            .await?;
        Ok(records
            .into_iter()
            .map(build_learning_intent_snapshot)
            .collect())
    }

    pub(crate) async fn get_learning_intent(
        &self,
        learning_intent_id: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        let learning_intent_id = LearningIntentId(Uuid::parse_str(&learning_intent_id)?);
        Ok(self
            .deps
            .learning_intents
            .get_learning_intent(&learning_intent_id)
            .await?
            .map(build_learning_intent_snapshot))
    }

    pub(crate) async fn review_learning_intent(
        &self,
        learning_intent_id: String,
        decision: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        let learning_intent_id = LearningIntentId(Uuid::parse_str(&learning_intent_id)?);
        let Some(intent) = self
            .deps
            .learning_intents
            .get_learning_intent(&learning_intent_id)
            .await?
        else {
            return Ok(None);
        };
        if intent.review_state == LearningIntentReviewState::Routed {
            return Err(anyhow!("routed learning intents cannot be reviewed"));
        }
        let state = match decision.as_str() {
            "APPROVED" => LearningIntentReviewState::Approved,
            "REJECTED" => LearningIntentReviewState::Rejected,
            _ => {
                return Err(anyhow!(
                    "unsupported learning intent review decision: {decision}"
                ));
            }
        };
        Ok(self
            .deps
            .learning_intents
            .update_learning_intent_review_state(
                &learning_intent_id,
                state,
                &reviewed_by,
                &review_note,
            )
            .await?
            .map(build_learning_intent_snapshot))
    }

    pub(crate) async fn route_learning_intent(
        &self,
        learning_intent_id: String,
        operator_id: String,
        route_note: String,
    ) -> Result<Option<LearningIntentSnapshot>> {
        let learning_intent_id = LearningIntentId(Uuid::parse_str(&learning_intent_id)?);
        let Some(intent) = self
            .deps
            .learning_intents
            .get_learning_intent(&learning_intent_id)
            .await?
        else {
            return Ok(None);
        };
        if intent.review_state != LearningIntentReviewState::Approved {
            return Err(anyhow!("only approved learning intents can route"));
        }
        let route_result = match intent.kind {
            LearningIntentKind::ProfileFactUpdate => {
                self.route_profile_learning_intent(&intent).await?
            }
            LearningIntentKind::SkillCandidate => {
                self.route_skill_candidate_learning_intent(&intent, &operator_id, &route_note)
                    .await?
            }
            LearningIntentKind::MemoryEvidenceChunk => {
                self.route_memory_evidence_learning_intent(&intent).await?
            }
            LearningIntentKind::GoalLearningSummary => {
                self.route_goal_summary_learning_intent(&intent).await?
            }
            LearningIntentKind::MemoryNote => LearningIntentRouteResult {
                target: LearningIntentRouteTarget::DeferredReview,
                target_id: None,
                status: "DEFERRED".to_owned(),
                degraded_reason: Some(
                    "learning.route.manual_review_required:memory_note".to_owned(),
                ),
            },
            LearningIntentKind::ScheduleLearningFeedback => LearningIntentRouteResult {
                target: LearningIntentRouteTarget::DeferredReview,
                target_id: None,
                status: "DEFERRED".to_owned(),
                degraded_reason: Some(
                    "learning.route.manual_review_required:schedule_learning_feedback".to_owned(),
                ),
            },
        };
        let routed = self
            .deps
            .learning_intents
            .update_learning_intent_route_result(&learning_intent_id, route_result)
            .await?;
        if let Some(routed) = routed.as_ref() {
            let source_text = serde_json::json!({
                "learning_intent_id": routed.learning_intent_id.0.to_string(),
                "kind": routed.kind.as_str(),
                "target": routed
                    .route_result
                    .as_ref()
                    .map(|route| route.target.as_str())
                    .unwrap_or("UNKNOWN"),
                "status": routed
                    .route_result
                    .as_ref()
                    .map(|route| route.status.as_str())
                    .unwrap_or("UNKNOWN"),
                "target_id": routed.route_result.as_ref().and_then(|route| route.target_id.clone()),
            })
            .to_string();
            let _ = self
                .deps
                .memory_evidence
                .record_learning_memory_evidence(
                    &routed.workspace_id,
                    &source_text,
                    MemoryEvidenceSourceKind::LearningIntentRouteResult,
                    format!("learning-intent-route:{}", routed.learning_intent_id.0),
                    routed.source_session_id.clone(),
                    routed.source_task_id.clone(),
                    routed.source_goal_id.clone(),
                    80,
                )
                .await;
            if routed.kind != LearningIntentKind::GoalLearningSummary {
                self.deps
                    .goal_links
                    .record_learning_intent_goal_link(routed)
                    .await?;
            }
        }
        Ok(routed.map(build_learning_intent_snapshot))
    }

    pub(crate) async fn list_profile_facts(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ProfileFactSnapshot>> {
        self.list_profile_facts_for_owner(
            &zen_agent_domain::UserId::local_single_user(),
            state,
            limit,
        )
        .await
    }

    pub(crate) async fn list_profile_facts_for_owner(
        &self,
        owner_id: &zen_agent_domain::UserId,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ProfileFactSnapshot>> {
        let parsed_state = state
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(parse_profile_fact_state_value)
            .transpose()?;
        let records = self
            .deps
            .profiles
            .list_profile_facts(owner_id, parsed_state, limit)
            .await?;
        Ok(records
            .into_iter()
            .map(build_profile_fact_snapshot)
            .collect())
    }

    pub(crate) async fn list_skill_candidates(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<SkillCandidateSnapshot>> {
        let parsed_state = state
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(parse_skill_candidate_state_value)
            .transpose()?;
        let records = self
            .deps
            .skill_candidates
            .list_skill_candidates(parsed_state, limit)
            .await?;
        Ok(records
            .into_iter()
            .map(build_skill_candidate_snapshot)
            .collect())
    }

    pub(crate) async fn get_skill_candidate(
        &self,
        skill_candidate_id: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        let skill_candidate_id = SkillCandidateId(Uuid::parse_str(&skill_candidate_id)?);
        Ok(self
            .deps
            .skill_candidates
            .get_skill_candidate(&skill_candidate_id)
            .await?
            .map(build_skill_candidate_snapshot))
    }

    pub(crate) async fn accept_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.review_skill_candidate(
            skill_candidate_id,
            SkillCandidateState::Accepted,
            operator_note,
        )
        .await
    }

    pub(crate) async fn reject_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.review_skill_candidate(
            skill_candidate_id,
            SkillCandidateState::Rejected,
            operator_note,
        )
        .await
    }

    pub(crate) async fn archive_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        self.review_skill_candidate(
            skill_candidate_id,
            SkillCandidateState::Archived,
            operator_note,
        )
        .await
    }

    async fn review_skill_candidate(
        &self,
        skill_candidate_id: String,
        state: SkillCandidateState,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>> {
        let skill_candidate_id = SkillCandidateId(Uuid::parse_str(&skill_candidate_id)?);
        Ok(self
            .deps
            .skill_candidates
            .review_skill_candidate(&skill_candidate_id, state, operator_note)
            .await?
            .map(build_skill_candidate_snapshot))
    }

    pub(crate) async fn import_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let skill_candidate_id = SkillCandidateId(Uuid::parse_str(&skill_candidate_id)?);
        let Some(candidate) = self
            .deps
            .skill_candidates
            .get_skill_candidate(&skill_candidate_id)
            .await?
        else {
            return Ok(None);
        };
        if candidate.state != SkillCandidateState::Accepted {
            return Err(anyhow!(
                "only ACCEPTED skill candidates can be imported into lifecycle registry"
            ));
        }

        let now = OffsetDateTime::now_utc();
        let stable_name = derive_skill_registry_stable_name(&candidate);
        let existing_entry = self
            .deps
            .skill_registry
            .get_skill_registry_entry_by_stable_name(&stable_name)
            .await?;
        let entry = if let Some(mut existing_entry) = existing_entry {
            existing_entry.display_name = candidate.title.clone();
            existing_entry.description = candidate.rationale.clone();
            existing_entry.source_candidate_id = Some(candidate.skill_candidate_id.clone());
            existing_entry.updated_at = now;
            self.deps
                .skill_registry
                .upsert_skill_registry_entry(existing_entry)
                .await?
        } else {
            self.deps
                .skill_registry
                .upsert_skill_registry_entry(SkillRegistryEntry {
                    skill_registry_entry_id: SkillRegistryEntryId(Uuid::new_v4()),
                    stable_name,
                    display_name: candidate.title.clone(),
                    description: candidate.rationale.clone(),
                    state: SkillRegistryEntryState::Active,
                    active_version_id: None,
                    source_candidate_id: Some(candidate.skill_candidate_id.clone()),
                    created_at: now,
                    updated_at: now,
                })
                .await?
        };
        let next_version = self
            .deps
            .skill_registry
            .list_skill_versions(&entry.skill_registry_entry_id)
            .await?
            .last()
            .map(|version| version.version + 1)
            .unwrap_or(1);
        self.deps
            .skill_registry
            .create_skill_version(SkillVersion {
                skill_version_id: SkillVersionId(Uuid::new_v4()),
                skill_registry_entry_id: entry.skill_registry_entry_id.clone(),
                version: next_version,
                source_candidate_id: Some(candidate.skill_candidate_id.clone()),
                content_hash: derive_skill_version_content_hash(&candidate, next_version),
                context_blocks: candidate
                    .proposed_blocks
                    .iter()
                    .map(|block| SkillContextBlock::new(block.title.clone(), block.content.clone()))
                    .collect(),
                rollout_state: SkillVersionRolloutState::Inactive,
                rollback_target_version_id: None,
                operator_note,
                filesystem_provenance: None,
                effectiveness: Default::default(),
                created_at: now,
                updated_at: now,
            })
            .await?;

        self.deps
            .skill_catalog_cache
            .invalidate_workspace(&build_bootstrap_workspace());
        self.get_skill_registry_entry(entry.skill_registry_entry_id.0.to_string())
            .await
    }

    pub(crate) async fn import_filesystem_skill_package(
        &self,
        skill_name: String,
        operator_note: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let Some(package) = self
            .deps
            .extension_catalog
            .get_skill_package(&skill_name)
            .await?
        else {
            return Ok(None);
        };
        if package.scan.verdict == SkillPackageScanVerdict::Block || !package.is_attachable {
            return Err(anyhow!(
                "blocked filesystem skill package cannot be imported"
            ));
        }
        let skill_md = self
            .deps
            .extension_catalog
            .view_skill_package_file(&skill_name, "SKILL.md", 65_536)
            .await?
            .ok_or_else(|| anyhow!("filesystem skill package SKILL.md is not viewable"))?;
        let body = skill_md_body_from_package_file(&skill_md.content);
        let now = OffsetDateTime::now_utc();
        let stable_name = stable_name_for_filesystem_package(&package.metadata.name);
        let existing_entry = self
            .deps
            .skill_registry
            .get_skill_registry_entry_by_stable_name(&stable_name)
            .await?;
        let entry = if let Some(mut existing_entry) = existing_entry {
            existing_entry.display_name = package.metadata.name.clone();
            existing_entry.description = package.metadata.description.clone();
            existing_entry.updated_at = now;
            self.deps
                .skill_registry
                .upsert_skill_registry_entry(existing_entry)
                .await?
        } else {
            self.deps
                .skill_registry
                .upsert_skill_registry_entry(SkillRegistryEntry {
                    skill_registry_entry_id: SkillRegistryEntryId(Uuid::new_v4()),
                    stable_name,
                    display_name: package.metadata.name.clone(),
                    description: package.metadata.description.clone(),
                    state: SkillRegistryEntryState::Active,
                    active_version_id: None,
                    source_candidate_id: None,
                    created_at: now,
                    updated_at: now,
                })
                .await?
        };

        let existing_versions = self
            .deps
            .skill_registry
            .list_skill_versions(&entry.skill_registry_entry_id)
            .await?;
        let content_hash = content_hash_for_filesystem_package(
            &package.metadata.name,
            &package.metadata.version,
            &body,
        );
        if existing_versions
            .iter()
            .any(|version| version.content_hash == content_hash)
        {
            return self
                .get_skill_registry_entry(entry.skill_registry_entry_id.0.to_string())
                .await;
        }
        let next_version = existing_versions
            .last()
            .map(|version| version.version + 1)
            .unwrap_or(1);
        let version = build_imported_skill_version(
            entry.skill_registry_entry_id.clone(),
            &package,
            body,
            next_version,
            operator_note,
            now,
        );
        self.deps
            .skill_registry
            .create_skill_version(version)
            .await?;

        self.deps
            .skill_catalog_cache
            .invalidate_workspace(&build_bootstrap_workspace());
        self.get_skill_registry_entry(entry.skill_registry_entry_id.0.to_string())
            .await
    }

    pub(crate) async fn list_skill_registry_entries(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<SkillRegistryEntrySnapshot>> {
        let parsed_state = state
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(parse_skill_registry_entry_state_value)
            .transpose()?;
        let entries = self
            .deps
            .skill_registry
            .list_skill_registry_entries(parsed_state, limit)
            .await?;
        let mut snapshots = Vec::with_capacity(entries.len());
        for entry in entries {
            snapshots.push(self.build_skill_registry_entry_snapshot(entry).await?);
        }
        Ok(snapshots)
    }

    pub(crate) async fn get_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let skill_registry_entry_id =
            SkillRegistryEntryId(Uuid::parse_str(&skill_registry_entry_id)?);
        let Some(entry) = self
            .deps
            .skill_registry
            .get_skill_registry_entry(&skill_registry_entry_id)
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(self.build_skill_registry_entry_snapshot(entry).await?))
    }

    pub(crate) async fn activate_skill_version(
        &self,
        skill_registry_entry_id: String,
        skill_version_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let entry_id = SkillRegistryEntryId(Uuid::parse_str(&skill_registry_entry_id)?);
        let version_id = SkillVersionId(Uuid::parse_str(&skill_version_id)?);
        let Some(entry) = self
            .deps
            .skill_registry
            .get_skill_registry_entry(&entry_id)
            .await?
        else {
            return Ok(None);
        };
        ensure_skill_entry_can_activate(&entry)?;
        self.deps
            .skill_registry
            .set_active_skill_version(&entry_id, &version_id)
            .await?;
        let _ = self
            .deps
            .skill_effectiveness
            .record_selection(crate::SelectionSucceededFact {
                workspace_id: build_bootstrap_workspace().0,
                mutation_id: format!("{}:{}", entry_id.0, version_id.0),
                stable_skill_name: entry.stable_name.clone(),
                lifecycle_version_id: Some(version_id.0.to_string()),
                occurred_at: OffsetDateTime::now_utc(),
            })
            .await;
        self.deps
            .skill_catalog_cache
            .invalidate_workspace(&build_bootstrap_workspace());
        self.get_skill_registry_entry(skill_registry_entry_id).await
    }

    pub(crate) async fn disable_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let snapshot = self
            .set_skill_registry_entry_state(
                skill_registry_entry_id,
                SkillRegistryEntryState::Disabled,
            )
            .await?;
        self.deps
            .skill_catalog_cache
            .invalidate_workspace(&build_bootstrap_workspace());
        Ok(snapshot)
    }

    pub(crate) async fn retire_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let snapshot = self
            .set_skill_registry_entry_state(
                skill_registry_entry_id,
                SkillRegistryEntryState::Retired,
            )
            .await?;
        self.deps
            .skill_catalog_cache
            .invalidate_workspace(&build_bootstrap_workspace());
        Ok(snapshot)
    }

    pub(crate) async fn rollback_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
        target_skill_version_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let entry_id = SkillRegistryEntryId(Uuid::parse_str(&skill_registry_entry_id)?);
        let target_version_id = SkillVersionId(Uuid::parse_str(&target_skill_version_id)?);
        let Some(entry) = self
            .deps
            .skill_registry
            .get_skill_registry_entry(&entry_id)
            .await?
        else {
            return Ok(None);
        };
        ensure_skill_entry_can_activate(&entry)?;
        if let Some(active_version_id) = entry.active_version_id.as_ref() {
            self.deps
                .skill_registry
                .mark_skill_version_rolled_back(active_version_id, &target_version_id)
                .await?;
        }
        self.deps
            .skill_registry
            .set_active_skill_version(&entry_id, &target_version_id)
            .await?;
        self.deps
            .skill_catalog_cache
            .invalidate_workspace(&build_bootstrap_workspace());
        self.get_skill_registry_entry(skill_registry_entry_id).await
    }

    pub(crate) async fn export_active_skill_version(
        &self,
        skill_registry_entry_id: String,
        target_package_dir: Option<String>,
        overwrite: bool,
        operator_note: String,
    ) -> Result<Option<SkillPackageExportSnapshot>> {
        let entry_id = SkillRegistryEntryId(Uuid::parse_str(&skill_registry_entry_id)?);
        let Some(entry) = self
            .deps
            .skill_registry
            .get_skill_registry_entry(&entry_id)
            .await?
        else {
            return Ok(None);
        };
        let active_version_id = entry
            .active_version_id
            .clone()
            .ok_or_else(|| anyhow!("skill registry entry has no active version"))?;
        let version = self
            .deps
            .skill_registry
            .get_skill_version(&active_version_id)
            .await?
            .ok_or_else(|| anyhow!("active skill version not found"))?;
        if version.rollout_state != SkillVersionRolloutState::Active {
            return Err(anyhow!("active skill version is not ACTIVE"));
        }
        let generated_at = OffsetDateTime::now_utc();
        let skill_md = render_exported_skill_md(&entry, &version, &operator_note, generated_at);
        let package_dir =
            target_package_dir.unwrap_or_else(|| format!("exported/{}", entry.stable_name));
        let export = self
            .deps
            .extension_catalog
            .export_skill_package(SkillPackageExportRequest {
                package_dir,
                skill_md,
                overwrite,
            })
            .await?;

        Ok(Some(SkillPackageExportSnapshot {
            skill_registry_entry_id: entry.skill_registry_entry_id.0.to_string(),
            skill_version_id: version.skill_version_id.0.to_string(),
            stable_name: entry.stable_name,
            package_dir: export.package_dir,
            skill_md_relative_path: export.skill_md_relative_path,
            content_hash: version.content_hash,
            operator_note,
            overwritten: export.overwritten,
        }))
    }

    pub(crate) async fn project_terminal_experience_for_task(
        &self,
        task: &TaskRecord,
    ) -> Result<()> {
        if self
            .deps
            .experiences
            .get_experience_record_for_task(&task.task_id)
            .await?
            .is_some()
        {
            return Ok(());
        }

        let runtime_events = self.deps.journal.list(&task.session_id).await?;
        let latest_tool_outcome_projection = latest_tool_outcome_projection(&runtime_events);
        let latest_tool_outcome = latest_tool_outcome_projection
            .as_ref()
            .map(|item| item.outcome.as_str());
        let latest_provider_error = latest_provider_error_payload(&runtime_events);
        let latest_provider_error_category = latest_provider_error
            .as_ref()
            .map(|item| item.category.as_str());
        let experience = build_experience_record_from_terminal_task(
            task.session_id.clone(),
            task,
            &runtime_events,
            latest_tool_outcome,
            latest_provider_error_category,
            OffsetDateTime::now_utc(),
        )?;
        let experience = self
            .deps
            .experiences
            .create_experience_record(experience)
            .await?;
        let active_goal = self
            .deps
            .terminal_projection
            .active_goal_for_terminal_projection(&task.session_id)
            .await?;
        let assistant_text = latest_assistant_text(&runtime_events).unwrap_or_default();
        for intent in extract_learning_intents_from_terminal_task(
            &task.workspace_id,
            &experience,
            task,
            &assistant_text,
            &runtime_events,
            active_goal.as_ref().map(|goal| goal.goal_id.0.to_string()),
            OffsetDateTime::now_utc(),
        ) {
            self.deps
                .learning_intents
                .upsert_learning_intent(intent)
                .await?;
        }
        if let Some(goal) = active_goal {
            self.deps
                .terminal_projection
                .record_terminal_projection_goal_link(
                    goal.goal_id.clone(),
                    GoalMemoryLinkKind::Task,
                    task.task_id.0.to_string(),
                    format!(
                        "Task {} terminal outcome {} for session {}",
                        task.task_id.0,
                        task.lifecycle_state.as_str(),
                        task.session_id.0
                    ),
                    format!("TASK:{}", task.task_id.0),
                    90,
                )
                .await?;
            self.deps
                .terminal_projection
                .record_terminal_projection_goal_link(
                    goal.goal_id,
                    GoalMemoryLinkKind::ExperienceRecord,
                    experience.experience_id.0.to_string(),
                    format!(
                        "Experience {} derived from task {}",
                        experience.experience_id.0, task.task_id.0
                    ),
                    format!("EXPERIENCE_RECORD:{}", experience.experience_id.0),
                    experience.confidence,
                )
                .await?;
        }
        self.project_profile_for_experience(task, &experience)
            .await?;
        self.project_skill_candidate_for_experience(task, &experience)
            .await?;
        let _ = self
            .update_skill_effectiveness_for_terminal_task(task)
            .await;
        let attached_skills = runtime_events
            .iter()
            .filter(|event| event.event_kind == RuntimeEventKind::SkillContextAttached)
            .filter_map(|event| {
                serde_json::from_str::<SkillContextAttachedPayload>(&event.payload_json).ok()
            })
            .filter(|payload| payload.task_id == task.task_id.0.to_string())
            .fold(
                Vec::<crate::AttributedSkill>::new(),
                |mut skills, payload| {
                    if !skills
                        .iter()
                        .any(|skill| skill.stable_skill_name == payload.skill_name)
                    {
                        skills.push(crate::AttributedSkill {
                            stable_skill_name: payload.skill_name,
                            lifecycle_version_id: payload.skill_version_id,
                        });
                    }
                    skills
                },
            );
        let outcome = match &task.lifecycle_state {
            TaskLifecycleState::Completed => SkillTerminalOutcome::Succeeded,
            TaskLifecycleState::Failed => SkillTerminalOutcome::Failed,
            other => SkillTerminalOutcome::Other(other.as_str().to_owned()),
        };
        let _ = self
            .deps
            .skill_effectiveness
            .record_terminal_outcome(crate::TerminalOutcomeFact {
                workspace_id: task.workspace_id.clone(),
                task_id: task.task_id.0.to_string(),
                session_id: Some(task.session_id.0.to_string()),
                attached_skills,
                outcome,
                occurred_at: OffsetDateTime::now_utc(),
            })
            .await;
        Ok(())
    }

    async fn project_profile_for_experience(
        &self,
        task: &TaskRecord,
        experience: &ExperienceRecord,
    ) -> Result<()> {
        let Some(owner_id) = self
            .deps
            .tasks
            .get_learning_session_owner(&task.session_id)
            .await?
        else {
            return Ok(());
        };
        let profile_key = derive_profile_key(experience, &task.input_text);
        let existing = match profile_key.as_deref() {
            Some(profile_key) => {
                self.deps
                    .profiles
                    .get_profile_fact_by_key(&owner_id, profile_key)
                    .await?
            }
            None => None,
        };
        let Some(update) = derive_profile_fact_update(
            owner_id,
            &task.workspace_id,
            existing,
            experience,
            &task.input_text,
            OffsetDateTime::now_utc(),
        ) else {
            return Ok(());
        };
        let profile_fact = self.deps.profiles.upsert_profile_fact(update).await?;
        if let Some(goal) = self
            .deps
            .terminal_projection
            .active_goal_for_terminal_projection(&task.session_id)
            .await?
        {
            self.deps
                .terminal_projection
                .record_terminal_projection_goal_link(
                    goal.goal_id,
                    GoalMemoryLinkKind::ProfileFact,
                    profile_fact.profile_fact_id.0.to_string(),
                    format!(
                        "Profile fact {} used or updated from experience {}",
                        profile_fact.profile_key, experience.experience_id.0
                    ),
                    format!("PROFILE_FACT:{}", profile_fact.profile_fact_id.0),
                    profile_fact.confidence,
                )
                .await?;
        }
        Ok(())
    }

    async fn project_skill_candidate_for_experience(
        &self,
        task: &TaskRecord,
        experience: &ExperienceRecord,
    ) -> Result<()> {
        let Some(dedupe_key) = derive_skill_candidate_dedupe_key(experience, &task.input_text)
        else {
            return Ok(());
        };
        let existing = self
            .deps
            .skill_candidates
            .get_skill_candidate_by_dedupe_key(&dedupe_key)
            .await?;
        let active_profile_facts = match self
            .deps
            .tasks
            .get_learning_session_owner(&task.session_id)
            .await?
        {
            Some(owner_id) => self
                .deps
                .profiles
                .list_active_profile_facts_for_context(&owner_id, &task.workspace_id, 16)
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let Some(candidate) = derive_skill_candidate_update(
            existing,
            experience,
            &active_profile_facts,
            &task.input_text,
            OffsetDateTime::now_utc(),
        ) else {
            return Ok(());
        };
        self.deps
            .skill_candidates
            .upsert_skill_candidate(candidate)
            .await?;
        Ok(())
    }

    async fn update_skill_effectiveness_for_terminal_task(&self, task: &TaskRecord) -> Result<()> {
        let runtime_events = self.deps.journal.list(&task.session_id).await?;
        let version_ids = runtime_events
            .into_iter()
            .filter(|event| event.event_kind == RuntimeEventKind::SkillContextAttached)
            .filter_map(|event| {
                serde_json::from_str::<SkillContextAttachedPayload>(&event.payload_json).ok()
            })
            .filter(|payload| payload.task_id == task.task_id.0.to_string())
            .filter(|payload| payload.source.as_deref() == Some("lifecycle"))
            .filter_map(|payload| payload.skill_version_id)
            .fold(Vec::<String>::new(), |mut acc, version_id| {
                if !acc.iter().any(|existing| existing == &version_id) {
                    acc.push(version_id);
                }
                acc
            });

        for version_id in version_ids {
            let version_id = SkillVersionId(Uuid::parse_str(&version_id)?);
            let Some(mut version) = self
                .deps
                .skill_registry
                .get_skill_version(&version_id)
                .await?
            else {
                continue;
            };
            version.effectiveness.usage_count += 1;
            match task.lifecycle_state {
                TaskLifecycleState::Completed => {
                    version.effectiveness.successful_usage_count += 1;
                }
                TaskLifecycleState::Failed | TaskLifecycleState::Canceled => {
                    version.effectiveness.failed_usage_count += 1;
                }
                _ => {}
            }
            version.effectiveness.latest_outcome = Some(task.lifecycle_state.as_str().to_owned());
            version.updated_at = OffsetDateTime::now_utc();
            if self
                .deps
                .skill_registry
                .update_skill_version_effectiveness(version)
                .await
                .is_ok()
            {
                self.deps
                    .skill_catalog_cache
                    .invalidate_workspace(&build_bootstrap_workspace());
            }
        }

        Ok(())
    }

    async fn set_skill_registry_entry_state(
        &self,
        skill_registry_entry_id: String,
        state: SkillRegistryEntryState,
    ) -> Result<Option<SkillRegistryEntrySnapshot>> {
        let entry_id = SkillRegistryEntryId(Uuid::parse_str(&skill_registry_entry_id)?);
        let updated = self
            .deps
            .skill_registry
            .set_skill_registry_entry_state(&entry_id, state)
            .await?;
        match updated {
            Some(entry) => Ok(Some(self.build_skill_registry_entry_snapshot(entry).await?)),
            None => Ok(None),
        }
    }

    async fn build_skill_registry_entry_snapshot(
        &self,
        entry: SkillRegistryEntry,
    ) -> Result<SkillRegistryEntrySnapshot> {
        let versions = self
            .deps
            .skill_registry
            .list_skill_versions(&entry.skill_registry_entry_id)
            .await?;
        Ok(build_skill_registry_entry_snapshot(entry, versions))
    }
}

#[async_trait::async_trait]
impl LearningDiagnosticsReader for LearningService {
    async fn inspect_learning_intent_diagnostics(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<LearningIntentDiagnostics> {
        self.inspect_learning_intent_diagnostics_impl(workspace_id, limit)
            .await
    }

    async fn inspect_session_learning_diagnostics(
        &self,
        session_id: &SessionId,
        workspace_id: &str,
        limit: usize,
    ) -> Result<SessionLearningDiagnosticsInput> {
        self.inspect_session_learning_diagnostics_impl(session_id, workspace_id, limit)
            .await
    }

    async fn inspect_session_active_skill_diagnostics(
        &self,
    ) -> Result<SessionActiveSkillDiagnosticsInput> {
        self.inspect_session_active_skill_diagnostics_impl().await
    }

    fn inspect_session_skill_context_event_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
        active_skill_version_count: u32,
    ) -> SessionSkillContextEventDiagnosticsInput {
        self.inspect_session_skill_context_event_diagnostics_impl(
            events,
            active_skill_version_count,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use zen_agent_domain::{
        LearningIntent, LearningIntentId, LearningIntentKind, LearningIntentRiskLabel, ProfileFact,
        ProfileFactId, ProfileFactState,
    };

    #[derive(Default)]
    struct CountingProfileStore {
        reset_calls: AtomicUsize,
        upsert_calls: AtomicUsize,
        fail_reset: bool,
    }

    #[async_trait]
    impl ProfileFactStorePort for CountingProfileStore {
        async fn upsert_profile_fact(&self, fact: ProfileFact) -> Result<ProfileFact> {
            self.upsert_calls.fetch_add(1, Ordering::SeqCst);
            Ok(fact)
        }
        async fn get_profile_fact(
            &self,
            _owner_id: &zen_agent_domain::UserId,
            _profile_fact_id: &ProfileFactId,
        ) -> Result<Option<ProfileFact>> {
            Ok(None)
        }
        async fn get_profile_fact_by_key(
            &self,
            _owner_id: &zen_agent_domain::UserId,
            _profile_key: &str,
        ) -> Result<Option<ProfileFact>> {
            Ok(None)
        }
        async fn list_profile_facts(
            &self,
            _owner_id: &zen_agent_domain::UserId,
            _state: Option<ProfileFactState>,
            _limit: usize,
        ) -> Result<Vec<ProfileFact>> {
            Ok(Vec::new())
        }
        async fn list_active_profile_facts_for_context(
            &self,
            _owner_id: &zen_agent_domain::UserId,
            _workspace_id: &str,
            _limit: usize,
        ) -> Result<Vec<ProfileFact>> {
            Ok(Vec::new())
        }
        async fn disable_profile_fact(
            &self,
            _owner_id: &zen_agent_domain::UserId,
            _profile_fact_id: &ProfileFactId,
            _reason: String,
        ) -> Result<Option<ProfileFact>> {
            Ok(None)
        }
        async fn reset_profile_facts(&self, _owner_id: &zen_agent_domain::UserId) -> Result<u64> {
            self.reset_calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_reset {
                anyhow::bail!("learning.profile.injected_reset_failure");
            }
            Ok(3)
        }
    }

    struct StubLearningIntentStore {
        intent: LearningIntent,
        review_updates: AtomicUsize,
        route_updates: AtomicUsize,
    }

    #[async_trait]
    impl LearningIntentStorePort for StubLearningIntentStore {
        async fn upsert_learning_intent(&self, intent: LearningIntent) -> Result<LearningIntent> {
            Ok(intent)
        }
        async fn get_learning_intent(
            &self,
            id: &LearningIntentId,
        ) -> Result<Option<LearningIntent>> {
            Ok((id == &self.intent.learning_intent_id).then(|| self.intent.clone()))
        }
        async fn get_learning_intent_by_dedupe_key(
            &self,
            _workspace_id: &str,
            _dedupe_key: &str,
        ) -> Result<Option<LearningIntent>> {
            Ok(None)
        }
        async fn list_learning_intents(
            &self,
            _workspace_id: &str,
            _state: Option<LearningIntentReviewState>,
            _limit: usize,
        ) -> Result<Vec<LearningIntent>> {
            Ok(vec![self.intent.clone()])
        }
        async fn update_learning_intent_review_state(
            &self,
            _id: &LearningIntentId,
            _state: LearningIntentReviewState,
            _reviewed_by: &str,
            _review_note: &str,
        ) -> Result<Option<LearningIntent>> {
            self.review_updates.fetch_add(1, Ordering::SeqCst);
            Ok(Some(self.intent.clone()))
        }
        async fn update_learning_intent_route_result(
            &self,
            _id: &LearningIntentId,
            _route_result: LearningIntentRouteResult,
        ) -> Result<Option<LearningIntent>> {
            self.route_updates.fetch_add(1, Ordering::SeqCst);
            Ok(Some(self.intent.clone()))
        }
    }

    fn sample_pending_intent() -> LearningIntent {
        let now = OffsetDateTime::now_utc();
        LearningIntent {
            learning_intent_id: LearningIntentId(Uuid::new_v4()),
            workspace_id: "default".to_owned(),
            kind: LearningIntentKind::ProfileFactUpdate,
            proposed_content: "Prefer concise plans".to_owned(),
            confidence: 80,
            risk_label: LearningIntentRiskLabel::Low,
            dedupe_key: "dedupe-1".to_owned(),
            review_state: LearningIntentReviewState::PendingReview,
            source_session_id: None,
            source_task_id: None,
            source_goal_id: None,
            source_links: Vec::new(),
            route_result: None,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn learning_reset_profile_facts_invokes_store_once_and_propagates_error() -> Result<()> {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| -> Result<()> {
                tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .thread_stack_size(16 * 1024 * 1024)
                    .build()?
                    .block_on(Box::pin(async {
                        let app = crate::build_sqlite_zen_agent_app().await?;
                        let mut service = app.architecture().learning_service().clone();

                        let ok_store = Arc::new(CountingProfileStore::default());
                        service.deps.profiles = ok_store.clone();
                        let facade = crate::learning::service::LearningAppService::new(&service);
                        assert_eq!(facade.reset_profile_facts().await?, 3);
                        assert_eq!(ok_store.reset_calls.load(Ordering::SeqCst), 1);

                        let failing_store = Arc::new(CountingProfileStore {
                            fail_reset: true,
                            ..Default::default()
                        });
                        service.deps.profiles = failing_store.clone();
                        let facade = crate::learning::service::LearningAppService::new(&service);
                        let err = facade
                            .reset_profile_facts()
                            .await
                            .expect_err("profile reset error must propagate");
                        assert!(err
                            .to_string()
                            .contains("learning.profile.injected_reset_failure"));
                        assert_eq!(failing_store.reset_calls.load(Ordering::SeqCst), 1);
                        Ok(())
                    }))
            })?
            .join()
            .expect("learning profile reset test panicked")
    }

    #[test]
    fn learning_review_and_route_deny_invalid_transitions_without_side_effects() -> Result<()> {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| -> Result<()> {
                tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .thread_stack_size(16 * 1024 * 1024)
                    .build()?
                    .block_on(Box::pin(async {
                        let app = crate::build_sqlite_zen_agent_app().await?;
                        let mut service = app.architecture().learning_service().clone();
                        let intent = sample_pending_intent();
                        let intent_id = intent.learning_intent_id.0.to_string();
                        let intent_store = Arc::new(StubLearningIntentStore {
                            intent,
                            review_updates: AtomicUsize::new(0),
                            route_updates: AtomicUsize::new(0),
                        });
                        let profile_store = Arc::new(CountingProfileStore::default());
                        service.deps.learning_intents = intent_store.clone();
                        service.deps.profiles = profile_store.clone();

                        let err = service
                            .review_learning_intent(
                                intent_id.clone(),
                                "UNKNOWN_DECISION".into(),
                                "op".into(),
                                "note".into(),
                            )
                            .await
                            .expect_err("invalid review decision must fail");
                        assert!(err
                            .to_string()
                            .contains("unsupported learning intent review decision"));
                        assert_eq!(intent_store.review_updates.load(Ordering::SeqCst), 0);

                        let err = service
                            .route_learning_intent(intent_id, "op".into(), "note".into())
                            .await
                            .expect_err("unapproved intent must not route");
                        assert!(err
                            .to_string()
                            .contains("only approved learning intents can route"));
                        assert_eq!(intent_store.route_updates.load(Ordering::SeqCst), 0);
                        assert_eq!(profile_store.upsert_calls.load(Ordering::SeqCst), 0);
                        Ok(())
                    }))
            })?
            .join()
            .expect("learning intent denial test panicked")
    }

    #[test]
    fn learning_domain_has_no_runtime_architecture_delegate_pass_throughs() -> Result<()> {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(
            !manifest_dir
                .join("src/app/runtime_architecture_learning_delegates.rs")
                .exists(),
            "retired learning delegates pass-through file must be removed"
        );
        let composition = std::fs::read_to_string(manifest_dir.join("src/app/composition.rs"))?;
        assert!(
            !composition.contains("runtime_architecture_learning_delegates.rs"),
            "composition.rs must not include retired learning delegates"
        );

        let stewardship_boundary =
            std::fs::read_to_string(manifest_dir.join("src/app/boundaries/stewardship.rs"))?;
        for forbidden in [
            "RuntimeArchitecture::link_task_to_goal_memory",
            "RuntimeArchitecture::link_experience_to_goal_memory",
            "RuntimeArchitecture::link_profile_fact_to_goal_memory",
            "RuntimeArchitecture::link_skill_version_to_goal_memory",
        ] {
            assert!(
                !stewardship_boundary.contains(forbidden),
                "stewardship boundary must call stewardship_service() directly: {forbidden}"
            );
        }

        let learning_root =
            std::fs::read_to_string(manifest_dir.join("src/app/services/learning.rs"))?;
        let learning_prod = learning_root
            .split("#[cfg(test)]")
            .next()
            .unwrap_or(&learning_root);
        assert!(
            !learning_prod.contains("async fn observe_terminal_task("),
            "LearningService must not retain unused observe_terminal_task forwarder"
        );

        for submodule in [
            "src/app/services/learning/intents.rs",
            "src/app/services/learning/diagnostics.rs",
        ] {
            let path = manifest_dir.join(submodule);
            let src = std::fs::read_to_string(&path)
                .unwrap_or_else(|err| panic!("expected split submodule {}: {err}", path.display()));
            assert!(
                !src.contains("SqliteRuntimeStateStore"),
                "{submodule} must not depend on concrete SQLite store"
            );
        }
        Ok(())
    }

    struct RecordingLearningIntentStore {
        intent: std::sync::Mutex<LearningIntent>,
    }

    #[async_trait::async_trait]
    impl LearningIntentStorePort for RecordingLearningIntentStore {
        async fn upsert_learning_intent(&self, intent: LearningIntent) -> Result<LearningIntent> {
            *self.intent.lock().unwrap() = intent.clone();
            Ok(intent)
        }
        async fn get_learning_intent(
            &self,
            _id: &LearningIntentId,
        ) -> Result<Option<LearningIntent>> {
            Ok(Some(self.intent.lock().unwrap().clone()))
        }
        async fn get_learning_intent_by_dedupe_key(
            &self,
            _workspace_id: &str,
            _dedupe_key: &str,
        ) -> Result<Option<LearningIntent>> {
            Ok(None)
        }
        async fn list_learning_intents(
            &self,
            _workspace_id: &str,
            _state: Option<LearningIntentReviewState>,
            _limit: usize,
        ) -> Result<Vec<LearningIntent>> {
            Ok(vec![self.intent.lock().unwrap().clone()])
        }
        async fn update_learning_intent_review_state(
            &self,
            _id: &LearningIntentId,
            state: LearningIntentReviewState,
            _reviewed_by: &str,
            _review_note: &str,
        ) -> Result<Option<LearningIntent>> {
            let mut guard = self.intent.lock().unwrap();
            guard.review_state = state;
            Ok(Some(guard.clone()))
        }
        async fn update_learning_intent_route_result(
            &self,
            _id: &LearningIntentId,
            route_result: LearningIntentRouteResult,
        ) -> Result<Option<LearningIntent>> {
            let mut guard = self.intent.lock().unwrap();
            guard.review_state = LearningIntentReviewState::Routed;
            guard.route_result = Some(route_result);
            Ok(Some(guard.clone()))
        }
    }

    #[derive(Default)]
    struct RecordingEvidenceRecorder {
        entries: std::sync::Mutex<Vec<(String, String)>>,
    }

    #[async_trait::async_trait]
    impl LearningMemoryEvidenceRecorder for RecordingEvidenceRecorder {
        async fn record_learning_memory_evidence(
            &self,
            _workspace_id: &str,
            source_text: &str,
            _source_kind: MemoryEvidenceSourceKind,
            source_identity: String,
            _source_session_id: Option<SessionId>,
            _source_task_id: Option<TaskId>,
            _source_goal_id: Option<String>,
            _score: u8,
        ) -> Result<()> {
            self.entries
                .lock()
                .unwrap()
                .push((source_identity, source_text.to_owned()));
            Ok(())
        }
    }

    #[derive(Default)]
    struct RecordingGoalLinkRecorder {
        linked_intent_ids: std::sync::Mutex<Vec<LearningIntentId>>,
    }

    #[async_trait::async_trait]
    impl LearningGoalLinkRecorder for RecordingGoalLinkRecorder {
        async fn record_learning_intent_goal_link(&self, intent: &LearningIntent) -> Result<()> {
            self.linked_intent_ids
                .lock()
                .unwrap()
                .push(intent.learning_intent_id.clone());
            Ok(())
        }
    }

    #[test]
    fn m3_t23_learning_intent_routing_aligns_evidence_goal_and_deferred_contracts() -> Result<()> {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let learning_root =
            std::fs::read_to_string(manifest_dir.join("src/app/services/learning.rs"))?;
        let learning_prod = learning_root
            .split("#[cfg(test)]")
            .next()
            .unwrap_or(&learning_root);
        assert!(
            !learning_prod.contains("deferred in M3"),
            "production learning routing must not emit stale 'deferred in M3' message"
        );

        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| -> Result<()> {
                tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .thread_stack_size(16 * 1024 * 1024)
                    .build()?
                    .block_on(Box::pin(async {
                        let app = crate::build_sqlite_zen_agent_app().await?;
                        let base_service = app.architecture().learning_service().clone();
                        let source_link = zen_agent_domain::LearningIntentSourceLink::experience(
                            zen_agent_domain::ExperienceRecordId(Uuid::new_v4()),
                        );

                        // 1. MemoryEvidenceChunk routes deterministically to MEMORY_EVIDENCE with redaction and source links preserved.
                        let mut evidence_intent = sample_pending_intent();
                        evidence_intent.kind = LearningIntentKind::MemoryEvidenceChunk;
                        evidence_intent.review_state = LearningIntentReviewState::Approved;
                        evidence_intent.proposed_content =
                            "Remember token=raw-evidence-secret sk-live-secret-99 for docs"
                                .to_owned();
                        evidence_intent.source_links = vec![source_link.clone()];
                        let evidence_intent_id = evidence_intent.learning_intent_id.0.to_string();
                        let evidence_recorder = Arc::new(RecordingEvidenceRecorder::default());
                        let mut svc = base_service.clone();
                        svc.deps.learning_intents = Arc::new(RecordingLearningIntentStore {
                            intent: std::sync::Mutex::new(evidence_intent),
                        });
                        svc.deps.memory_evidence = evidence_recorder.clone();
                        svc.deps.goal_links = Arc::new(RecordingGoalLinkRecorder::default());
                        let routed = svc
                            .route_learning_intent(
                                evidence_intent_id.clone(),
                                "operator".into(),
                                "route evidence".into(),
                            )
                            .await?
                            .expect("routed evidence intent");
                        let route = routed.route_result.as_ref().expect("route result");
                        assert_eq!(route.target, "MEMORY_EVIDENCE");
                        assert_eq!(route.status, "ROUTED");
                        assert!(route.degraded_reason.is_none());
                        assert_eq!(
                            route.target_id.as_deref(),
                            Some(format!("learning-intent-evidence:{evidence_intent_id}").as_str())
                        );
                        assert_eq!(routed.source_links.len(), 1);
                        let recorded = evidence_recorder.entries.lock().unwrap();
                        let content_entry = recorded
                            .iter()
                            .find(|(id, _)| {
                                id == &format!("learning-intent-evidence:{evidence_intent_id}")
                            })
                            .expect("recorded sanitized evidence chunk");
                        assert!(content_entry.1.contains("[REDACTED]"));
                        assert!(!content_entry.1.contains("raw-evidence-secret"));
                        assert!(!content_entry.1.contains("sk-live-secret-99"));

                        // 2. GoalLearningSummary with source_goal_id routes deterministically to GOAL_MEMORY_LINK.
                        let mut goal_intent = sample_pending_intent();
                        goal_intent.kind = LearningIntentKind::GoalLearningSummary;
                        goal_intent.review_state = LearningIntentReviewState::Approved;
                        goal_intent.source_goal_id = Some("goal-42".to_owned());
                        let goal_intent_id = goal_intent.learning_intent_id.0.to_string();
                        let goal_recorder = Arc::new(RecordingGoalLinkRecorder::default());
                        let mut svc = base_service.clone();
                        svc.deps.learning_intents = Arc::new(RecordingLearningIntentStore {
                            intent: std::sync::Mutex::new(goal_intent),
                        });
                        svc.deps.memory_evidence = Arc::new(RecordingEvidenceRecorder::default());
                        svc.deps.goal_links = goal_recorder.clone();
                        let routed_goal = svc
                            .route_learning_intent(
                                goal_intent_id,
                                "operator".into(),
                                "route goal summary".into(),
                            )
                            .await?
                            .expect("routed goal intent");
                        let goal_route = routed_goal.route_result.as_ref().expect("goal route");
                        assert_eq!(goal_route.target, "GOAL_MEMORY_LINK");
                        assert_eq!(goal_route.status, "ROUTED");
                        assert_eq!(goal_route.target_id.as_deref(), Some("goal-42"));
                        assert!(goal_route.degraded_reason.is_none());
                        assert_eq!(goal_recorder.linked_intent_ids.lock().unwrap().len(), 1);

                        // 3. GoalLearningSummary without source_goal_id returns explicit deferred reason.
                        let mut missing_goal = sample_pending_intent();
                        missing_goal.kind = LearningIntentKind::GoalLearningSummary;
                        missing_goal.review_state = LearningIntentReviewState::Approved;
                        missing_goal.source_goal_id = None;
                        let mut svc = base_service.clone();
                        svc.deps.learning_intents = Arc::new(RecordingLearningIntentStore {
                            intent: std::sync::Mutex::new(missing_goal.clone()),
                        });
                        svc.deps.memory_evidence = Arc::new(RecordingEvidenceRecorder::default());
                        svc.deps.goal_links = Arc::new(RecordingGoalLinkRecorder::default());
                        let deferred_goal = svc
                            .route_learning_intent(
                                missing_goal.learning_intent_id.0.to_string(),
                                "operator".into(),
                                "no goal".into(),
                            )
                            .await?
                            .expect("deferred goal");
                        let route = deferred_goal.route_result.as_ref().expect("route");
                        assert_eq!(route.target, "DEFERRED_REVIEW");
                        assert_eq!(route.status, "DEFERRED");
                        assert_eq!(
                            route.degraded_reason.as_deref(),
                            Some("goal_learning_summary.missing_source_goal")
                        );

                        // 4. MemoryNote and ScheduleLearningFeedback return explicit capability codes.
                        for (kind, expected_reason) in [
                            (
                                LearningIntentKind::MemoryNote,
                                "learning.route.manual_review_required:memory_note",
                            ),
                            (
                                LearningIntentKind::ScheduleLearningFeedback,
                                "learning.route.manual_review_required:schedule_learning_feedback",
                            ),
                        ] {
                            let mut intent = sample_pending_intent();
                            intent.kind = kind;
                            intent.review_state = LearningIntentReviewState::Approved;
                            let mut svc = base_service.clone();
                            svc.deps.learning_intents = Arc::new(RecordingLearningIntentStore {
                                intent: std::sync::Mutex::new(intent.clone()),
                            });
                            svc.deps.memory_evidence =
                                Arc::new(RecordingEvidenceRecorder::default());
                            svc.deps.goal_links = Arc::new(RecordingGoalLinkRecorder::default());
                            let routed = svc
                                .route_learning_intent(
                                    intent.learning_intent_id.0.to_string(),
                                    "operator".into(),
                                    "manual".into(),
                                )
                                .await?
                                .expect("routed");
                            let route = routed.route_result.as_ref().expect("route");
                            assert_eq!(route.target, "DEFERRED_REVIEW");
                            assert_eq!(route.status, "DEFERRED");
                            assert_eq!(route.degraded_reason.as_deref(), Some(expected_reason));
                        }
                        Ok(())
                    }))
            })?
            .join()
            .expect("learning routing test panicked")
    }
}
