use std::sync::Arc;

use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceRecord, ExperienceRecordId, GoalMemoryLinkKind, LearningIntent, LearningIntentId,
    LearningIntentKind, LearningIntentReviewState, LearningIntentRiskLabel,
    LearningIntentRouteResult, LearningIntentRouteTarget, LearningIntentSourceKind,
    MemoryEvidenceSourceKind, ProfileFact, ProfileFactId, RuntimeEventKind, RuntimeEventRecord,
    SessionId, SkillCandidate, SkillCandidateContentBlock, SkillCandidateId,
    SkillCandidateRiskLabel, SkillCandidateSourceLink, SkillCandidateState,
    SkillContextAttachedPayload, SkillContextBlock, SkillPackageScanVerdict, SkillRegistryEntry,
    SkillRegistryEntryId, SkillRegistryEntryState, SkillTerminalOutcome, SkillVersion,
    SkillVersionId, SkillVersionRolloutState, TaskId, TaskLifecycleState,
    TaskRecord,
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
        diagnostics::collect_active_skill_filesystem_diagnostics,
        snapshot::{
            ExperienceRecordSnapshot, LearningIntentRouteResultSnapshot, LearningIntentSnapshot,
            LearningIntentSourceSnapshot, ProfileFactSnapshot, SkillCandidateSnapshot,
            SkillLifecycleReadinessSnapshot, SkillPackageExportSnapshot,
            SkillRegistryEntrySnapshot,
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
                build_imported_skill_version,
                build_skill_lifecycle_readiness_snapshot_from_snapshots,
                build_skill_registry_entry_snapshot, content_hash_for_filesystem_package,
                derive_skill_registry_stable_name, derive_skill_version_content_hash,
                render_exported_skill_md, skill_md_body_from_package_file,
                stable_name_for_filesystem_package,
            },
            skill_rollout::ensure_skill_entry_can_activate,
            terminal_projection::{latest_assistant_text, latest_provider_error_payload},
        },
    },
    memory::workflow::write::sanitize_memory_write_text,
    readiness::{
        snapshot::ReadinessCheckSnapshot,
        workflow::{build_skill_lifecycle_readiness_check, SkillLifecycleReadinessCheckInput},
    },
    session::diagnostics::client_safe_relative_path,
    shared::parsing::{
        parse_learning_intent_review_state_value, parse_profile_fact_state_value,
        parse_skill_candidate_state_value, parse_skill_registry_entry_state_value,
    },
    task::workflow::tool_calls::latest_tool_outcome_projection,
};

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

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.experiences,
            &self.deps.learning_intents,
            &self.deps.profiles,
            &self.deps.skill_candidates,
            &self.deps.skill_registry,
            &self.deps.tasks,
            &self.deps.memory_evidence,
            &self.deps.goal_links,
            &self.deps.extension_catalog,
            &self.deps.journal,
            &self.deps.terminal_projection,
        );
        11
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
            LearningIntentKind::MemoryNote
            | LearningIntentKind::GoalLearningSummary
            | LearningIntentKind::ScheduleLearningFeedback
            | LearningIntentKind::MemoryEvidenceChunk => LearningIntentRouteResult {
                target: LearningIntentRouteTarget::DeferredReview,
                target_id: None,
                status: "DEFERRED".to_owned(),
                degraded_reason: Some("learning intent target is deferred in M3".to_owned()),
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
            self.deps
                .goal_links
                .record_learning_intent_goal_link(routed)
                .await?;
        }
        Ok(routed.map(build_learning_intent_snapshot))
    }

    async fn route_profile_learning_intent(
        &self,
        intent: &LearningIntent,
    ) -> Result<LearningIntentRouteResult> {
        let Some(source_task_id) = intent.source_task_id.as_ref() else {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::ProfileFact,
                "profile intent missing source task",
            ));
        };
        let Some(task) = self.deps.tasks.get_learning_task(source_task_id).await? else {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::ProfileFact,
                "profile intent source task not found",
            ));
        };
        let Some(experience_id) = first_experience_source_id(intent) else {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::ProfileFact,
                "profile intent missing experience source",
            ));
        };
        let Some(experience) = self
            .deps
            .experiences
            .get_experience_record(&experience_id)
            .await?
        else {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::ProfileFact,
                "profile intent experience source not found",
            ));
        };
        let Some(profile_key) = derive_profile_key(&experience, &task.input_text) else {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::ProfileFact,
                "profile intent profile key could not be derived",
            ));
        };
        let existing = self
            .deps
            .profiles
            .get_profile_fact_by_key(&profile_key)
            .await?;
        let Some(mut fact) = derive_profile_fact_update(
            &task.workspace_id,
            existing,
            &experience,
            &task.input_text,
            OffsetDateTime::now_utc(),
        ) else {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::ProfileFact,
                "profile intent did not satisfy stable update rules",
            ));
        };
        fact.value = sanitize_memory_write_text(&fact.value);
        fact.explanation = sanitize_memory_write_text(&fact.explanation);
        if let Some(disabled_reason) = fact.disabled_reason.as_mut() {
            *disabled_reason = sanitize_memory_write_text(disabled_reason);
        }
        let fact = self.deps.profiles.upsert_profile_fact(fact).await?;
        Ok(LearningIntentRouteResult {
            target: LearningIntentRouteTarget::ProfileFact,
            target_id: Some(fact.profile_fact_id.0.to_string()),
            status: "ROUTED".to_owned(),
            degraded_reason: None,
        })
    }

    async fn route_skill_candidate_learning_intent(
        &self,
        intent: &LearningIntent,
        operator_id: &str,
        route_note: &str,
    ) -> Result<LearningIntentRouteResult> {
        let dedupe_key = intent.dedupe_key.clone();
        let existing = self
            .deps
            .skill_candidates
            .get_skill_candidate_by_dedupe_key(&dedupe_key)
            .await?;
        let source_links = intent
            .source_links
            .iter()
            .filter(|source| source.source_kind == LearningIntentSourceKind::ExperienceRecord)
            .filter_map(|source| Uuid::parse_str(&source.source_id).ok())
            .map(|source_id| SkillCandidateSourceLink::experience(ExperienceRecordId(source_id)))
            .collect::<Vec<_>>();
        let risk_label = match intent.risk_label {
            LearningIntentRiskLabel::Low => SkillCandidateRiskLabel::Low,
            LearningIntentRiskLabel::Medium => SkillCandidateRiskLabel::Medium,
            LearningIntentRiskLabel::High => SkillCandidateRiskLabel::High,
        };
        let sanitized_route_note = sanitize_memory_write_text(route_note);
        let sanitized_proposed_content = sanitize_memory_write_text(&intent.proposed_content);
        let now = OffsetDateTime::now_utc();
        let candidate = match existing {
            Some(candidate)
                if matches!(
                    candidate.state,
                    SkillCandidateState::Accepted
                        | SkillCandidateState::Rejected
                        | SkillCandidateState::Archived
                ) =>
            {
                return Ok(degraded_learning_route(
                    LearningIntentRouteTarget::SkillCandidate,
                    "skill candidate already terminal",
                ));
            }
            Some(mut candidate) => {
                for source in source_links {
                    if !candidate.source_links.iter().any(|item| item == &source) {
                        candidate.source_links.push(source);
                    }
                }
                candidate.state = SkillCandidateState::NeedsReview;
                candidate.risk_label = risk_label;
                candidate.confidence = candidate.confidence.max(intent.confidence).min(95);
                candidate.rationale = sanitize_memory_write_text(&format!(
                    "Learning intent routed by {operator_id}: {sanitized_route_note}"
                ));
                for block in &mut candidate.proposed_blocks {
                    block.title = sanitize_memory_write_text(&block.title);
                    block.content = sanitize_memory_write_text(&block.content);
                }
                candidate.updated_at = now;
                candidate
            }
            None => SkillCandidate {
                skill_candidate_id: SkillCandidateId(Uuid::new_v4()),
                dedupe_key,
                title: "Learning intent skill candidate".to_owned(),
                rationale: sanitize_memory_write_text(&format!(
                    "Learning intent routed by {operator_id}: {sanitized_route_note}"
                )),
                proposed_blocks: vec![SkillCandidateContentBlock {
                    title: sanitize_memory_write_text("Learning intent proposal"),
                    content: sanitized_proposed_content,
                }],
                source_links,
                risk_label,
                state: SkillCandidateState::NeedsReview,
                confidence: intent.confidence,
                review_decision: None,
                created_at: now,
                updated_at: now,
            },
        };
        let candidate = self
            .deps
            .skill_candidates
            .upsert_skill_candidate(candidate)
            .await?;
        Ok(LearningIntentRouteResult {
            target: LearningIntentRouteTarget::SkillCandidate,
            target_id: Some(candidate.skill_candidate_id.0.to_string()),
            status: "ROUTED".to_owned(),
            degraded_reason: None,
        })
    }

    pub(crate) async fn list_profile_facts(
        &self,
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
            .list_profile_facts(parsed_state, limit)
            .await?;
        Ok(records
            .into_iter()
            .map(build_profile_fact_snapshot)
            .collect())
    }

    pub(crate) async fn get_profile_fact(
        &self,
        profile_fact_id: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        let profile_fact_id = ProfileFactId(Uuid::parse_str(&profile_fact_id)?);
        Ok(self
            .deps
            .profiles
            .get_profile_fact(&profile_fact_id)
            .await?
            .map(build_profile_fact_snapshot))
    }

    pub(crate) async fn explain_profile_fact(
        &self,
        profile_fact_id: String,
    ) -> Result<Option<String>> {
        Ok(self
            .get_profile_fact(profile_fact_id)
            .await?
            .map(|fact| fact.explanation))
    }

    pub(crate) async fn disable_profile_fact(
        &self,
        profile_fact_id: String,
        reason: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        let profile_fact_id = ProfileFactId(Uuid::parse_str(&profile_fact_id)?);
        Ok(self
            .deps
            .profiles
            .disable_profile_fact(&profile_fact_id, reason)
            .await?
            .map(build_profile_fact_snapshot))
    }

    pub(crate) async fn reset_profile_facts(&self) -> Result<u64> {
        self.deps.profiles.reset_profile_facts().await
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

    pub(crate) async fn inspect_skill_lifecycle_readiness(
        &self,
    ) -> Result<SkillLifecycleReadinessSnapshot> {
        let candidates = self.list_skill_candidates(None, 500).await?;
        let entries = self.list_skill_registry_entries(None, 500).await?;
        Ok(build_skill_lifecycle_readiness_snapshot_from_snapshots(
            candidates, entries,
        ))
    }

    pub(crate) async fn inspect_learning_readiness_checks(
        &self,
    ) -> Result<Vec<ReadinessCheckSnapshot>> {
        let readiness = self.inspect_skill_lifecycle_readiness().await?;
        Ok(vec![build_skill_lifecycle_readiness_check(
            SkillLifecycleReadinessCheckInput {
                active_version_count: readiness.active_version_count,
                rollback_capable_entry_count: readiness.rollback_capable_entry_count,
                candidate_needs_review_count: readiness.candidate_needs_review_count,
                reason_codes: readiness.reason_codes,
                evidence_json: readiness.evidence_json,
            },
        )])
    }

    #[allow(dead_code)] // convenience wrapper around project_terminal_experience_for_task
    pub(crate) async fn observe_terminal_task(&self, task: &TaskRecord) -> Result<()> {
        self.project_terminal_experience_for_task(task).await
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
        let profile_key = derive_profile_key(experience, &task.input_text);
        let existing = match profile_key.as_deref() {
            Some(profile_key) => {
                self.deps
                    .profiles
                    .get_profile_fact_by_key(profile_key)
                    .await?
            }
            None => None,
        };
        let Some(update) = derive_profile_fact_update(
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
        let active_profile_facts = self
            .deps
            .profiles
            .list_active_profile_facts_for_context(&task.workspace_id, 16)
            .await
            .unwrap_or_default();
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
        let intents = self
            .deps
            .learning_intents
            .list_learning_intents(workspace_id, None, limit)
            .await?;
        Ok(build_learning_intent_diagnostics(intents))
    }

    async fn inspect_session_learning_diagnostics(
        &self,
        session_id: &SessionId,
        workspace_id: &str,
        limit: usize,
    ) -> Result<SessionLearningDiagnosticsInput> {
        let latest_experience = self
            .deps
            .experiences
            .list_experience_records_for_session(session_id, 1)
            .await
            .ok()
            .and_then(|mut records| records.pop());
        let latest_skill_candidate = self
            .deps
            .skill_candidates
            .list_skill_candidates(None, 1)
            .await
            .ok()
            .and_then(|mut candidates| candidates.pop());
        let learning_intents = self
            .deps
            .learning_intents
            .list_learning_intents(workspace_id, None, limit)
            .await
            .unwrap_or_default();
        let learning_intent_diagnostics = build_learning_intent_diagnostics(learning_intents);

        Ok(SessionLearningDiagnosticsInput {
            latest_experience_id: latest_experience
                .as_ref()
                .map(|record| record.experience_id.0.to_string()),
            latest_experience_outcome: latest_experience
                .as_ref()
                .map(|record| record.outcome.as_str().to_owned()),
            latest_experience_extraction_status: latest_experience
                .as_ref()
                .map(|record| record.extraction_status.as_str().to_owned()),
            latest_experience_summary: latest_experience
                .as_ref()
                .map(|record| record.summary.clone()),
            latest_skill_candidate_id: latest_skill_candidate
                .as_ref()
                .map(|candidate| candidate.skill_candidate_id.0.to_string()),
            latest_skill_candidate_state: latest_skill_candidate
                .as_ref()
                .map(|candidate| candidate.state.as_str().to_owned()),
            latest_skill_candidate_risk_label: latest_skill_candidate
                .as_ref()
                .map(|candidate| candidate.risk_label.as_str().to_owned()),
            latest_skill_candidate_summary: latest_skill_candidate
                .as_ref()
                .map(|candidate| candidate.title.clone()),
            learning_intent_count: learning_intent_diagnostics.count,
            pending_learning_intent_count: learning_intent_diagnostics.pending_count,
            latest_learning_intent_kind: learning_intent_diagnostics.latest_kind,
            latest_learning_intent_state: learning_intent_diagnostics.latest_state,
            latest_learning_route_target: learning_intent_diagnostics.latest_route_target,
            learning_degraded_reason: learning_intent_diagnostics.degraded_reason,
        })
    }

    async fn inspect_session_active_skill_diagnostics(
        &self,
    ) -> Result<SessionActiveSkillDiagnosticsInput> {
        let active_skill_versions = self
            .deps
            .skill_registry
            .list_active_skill_versions()
            .await
            .unwrap_or_default();
        let filesystem_diagnostics = collect_active_skill_filesystem_diagnostics(
            &active_skill_versions,
            self.deps.skill_registry.as_ref(),
            self.deps.extension_catalog.as_ref(),
        )
        .await
        .unwrap_or_default();

        Ok(SessionActiveSkillDiagnosticsInput {
            active_skill_version_count: active_skill_versions.len() as u32,
            latest_active_skill_content_hash: filesystem_diagnostics.content_hash,
            latest_active_skill_filesystem_provenance_kind: filesystem_diagnostics
                .filesystem_provenance_kind,
            latest_active_skill_filesystem_package_name: filesystem_diagnostics
                .filesystem_package_name,
            latest_active_skill_filesystem_package_path: client_safe_relative_path(
                filesystem_diagnostics.filesystem_package_path,
            ),
            latest_exported_skill_package_path: client_safe_relative_path(
                filesystem_diagnostics.exported_package_path,
            ),
        })
    }

    fn inspect_session_skill_context_event_diagnostics(
        &self,
        events: &[RuntimeEventRecord],
        active_skill_version_count: u32,
    ) -> SessionSkillContextEventDiagnosticsInput {
        let latest_active_skill_version_ids = events
            .iter()
            .rev()
            .filter(|event| event.event_kind == RuntimeEventKind::SkillContextAttached)
            .filter_map(|event| {
                serde_json::from_str::<SkillContextAttachedPayload>(&event.payload_json).ok()
            })
            .filter(|payload| payload.source.as_deref() == Some("lifecycle"))
            .filter_map(|payload| payload.skill_version_id)
            .fold(Vec::<String>::new(), |mut acc, version_id| {
                if !acc.iter().any(|existing| existing == &version_id) {
                    acc.push(version_id);
                }
                acc
            });
        let has_recent_skill_attachment = events
            .iter()
            .rev()
            .any(|event| event.event_kind == RuntimeEventKind::SkillContextAttached);
        let has_recent_skill_skip = events
            .iter()
            .rev()
            .any(|event| event.event_kind == RuntimeEventKind::SkillContextSkipped);
        let skill_context_state = has_recent_skill_attachment
            .then(|| "OK".to_owned())
            .or_else(|| has_recent_skill_skip.then(|| "SKIPPED".to_owned()))
            .or_else(|| {
                (active_skill_version_count > 0).then(|| "ACTIVE_WITHOUT_RECENT_ATTACH".to_owned())
            });

        SessionSkillContextEventDiagnosticsInput {
            latest_active_skill_version_ids,
            skill_context_state,
        }
    }
}

fn build_learning_intent_diagnostics(intents: Vec<LearningIntent>) -> LearningIntentDiagnostics {
    let latest = intents.last();
    let pending_count = intents
        .iter()
        .filter(|intent| intent.review_state == LearningIntentReviewState::PendingReview)
        .count() as u32;
    LearningIntentDiagnostics {
        count: intents.len() as u32,
        pending_count,
        latest_kind: latest.map(|intent| intent.kind.as_str().to_owned()),
        latest_state: latest.map(|intent| intent.review_state.as_str().to_owned()),
        latest_route_target: latest
            .and_then(|intent| intent.route_result.as_ref())
            .map(|route| route.target.as_str().to_owned()),
        degraded_reason: latest.and_then(|intent| {
            intent
                .route_result
                .as_ref()
                .and_then(|route| route.degraded_reason.clone())
        }),
    }
}

fn build_experience_snapshot(record: ExperienceRecord) -> ExperienceRecordSnapshot {
    ExperienceRecordSnapshot {
        experience_id: record.experience_id.0.to_string(),
        session_id: record.session_id.0.to_string(),
        task_id: record.task_id.0.to_string(),
        outcome: record.outcome.as_str().to_owned(),
        extraction_status: record.extraction_status.as_str().to_owned(),
        source_first_sequence_no: record.source_first_sequence_no,
        source_last_sequence_no: record.source_last_sequence_no,
        summary: record.summary,
        signals: record
            .signals
            .into_iter()
            .map(|signal| signal.kind.as_str().to_owned())
            .collect(),
        confidence: record.confidence,
    }
}

fn build_learning_intent_snapshot(intent: LearningIntent) -> LearningIntentSnapshot {
    LearningIntentSnapshot {
        learning_intent_id: intent.learning_intent_id.0.to_string(),
        workspace_id: intent.workspace_id,
        kind: intent.kind.as_str().to_owned(),
        proposed_content: intent.proposed_content,
        confidence: intent.confidence,
        risk_label: intent.risk_label.as_str().to_owned(),
        dedupe_key: intent.dedupe_key,
        review_state: intent.review_state.as_str().to_owned(),
        source_session_id: intent.source_session_id.map(|id| id.0.to_string()),
        source_task_id: intent.source_task_id.map(|id| id.0.to_string()),
        source_goal_id: intent.source_goal_id,
        source_links: intent
            .source_links
            .into_iter()
            .map(|source| LearningIntentSourceSnapshot {
                source_kind: source.source_kind.as_str().to_owned(),
                source_id: source.source_id,
            })
            .collect(),
        route_result: intent
            .route_result
            .map(|route| LearningIntentRouteResultSnapshot {
                target: route.target.as_str().to_owned(),
                target_id: route.target_id,
                status: route.status,
                degraded_reason: route.degraded_reason,
            }),
    }
}

fn build_profile_fact_snapshot(fact: ProfileFact) -> ProfileFactSnapshot {
    ProfileFactSnapshot {
        profile_fact_id: fact.profile_fact_id.0.to_string(),
        profile_key: fact.profile_key,
        workspace_id: fact.workspace_id,
        kind: fact.kind.as_str().to_owned(),
        scope: fact.scope.as_str().to_owned(),
        state: fact.state.as_str().to_owned(),
        value: fact.value,
        explanation: fact.explanation,
        confidence: fact.confidence,
        stable_evidence_count: fact.stable_evidence_count,
        source_experience_ids: fact
            .source_experience_ids
            .into_iter()
            .map(|id| id.0.to_string())
            .collect(),
        disabled_reason: fact.disabled_reason,
    }
}

fn derive_profile_key(experience: &ExperienceRecord, task_input_text: &str) -> Option<String> {
    let lower = task_input_text.to_ascii_lowercase();
    if lower.contains("concise") && lower.contains("plan") {
        Some("preference.output.concise_plans".to_owned())
    } else if experience
        .signals
        .iter()
        .any(|signal| signal.kind.as_str() == "approval_denied")
    {
        Some("risk.approval.denied_actions".to_owned())
    } else if lower.contains("cargo test")
        || lower.contains("pytest")
        || lower.contains("workspace")
    {
        Some("workspace.default.validation_commands".to_owned())
    } else {
        None
    }
}

fn first_experience_source_id(intent: &LearningIntent) -> Option<ExperienceRecordId> {
    intent
        .source_links
        .iter()
        .find(|source| source.source_kind == LearningIntentSourceKind::ExperienceRecord)
        .and_then(|source| Uuid::parse_str(&source.source_id).ok())
        .map(ExperienceRecordId)
}

fn degraded_learning_route(
    target: LearningIntentRouteTarget,
    reason: impl Into<String>,
) -> LearningIntentRouteResult {
    LearningIntentRouteResult {
        target,
        target_id: None,
        status: "DEGRADED".to_owned(),
        degraded_reason: Some(reason.into()),
    }
}
