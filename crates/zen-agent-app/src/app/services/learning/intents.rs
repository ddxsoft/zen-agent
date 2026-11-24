use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceRecord, ExperienceRecordId, LearningIntent, LearningIntentRiskLabel,
    LearningIntentRouteResult, LearningIntentRouteTarget, LearningIntentSourceKind,
    MemoryEvidenceSourceKind, ProfileFact, ProfileFactId, SkillCandidate,
    SkillCandidateContentBlock, SkillCandidateId, SkillCandidateRiskLabel,
    SkillCandidateSourceLink, SkillCandidateState,
};

use crate::{
    learning::{
        snapshot::{
            LearningIntentRouteResultSnapshot, LearningIntentSnapshot,
            LearningIntentSourceSnapshot, ProfileFactSnapshot,
        },
        workflow::profile_projection::derive_profile_fact_update,
    },
    memory::workflow::write::sanitize_memory_write_text,
};

use super::LearningService;

impl LearningService {
    pub(super) async fn route_profile_learning_intent(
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
        let Some(owner_id) = self
            .deps
            .tasks
            .get_learning_session_owner(&task.session_id)
            .await?
        else {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::ProfileFact,
                "profile intent source session owner not found",
            ));
        };
        let existing = self
            .deps
            .profiles
            .get_profile_fact_by_key(&owner_id, &profile_key)
            .await?;
        let Some(mut fact) = derive_profile_fact_update(
            owner_id,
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

    pub(super) async fn route_skill_candidate_learning_intent(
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

    pub(super) async fn route_memory_evidence_learning_intent(
        &self,
        intent: &LearningIntent,
    ) -> Result<LearningIntentRouteResult> {
        let sanitized = sanitize_memory_write_text(&intent.proposed_content);
        if sanitized.trim().is_empty() {
            return Ok(degraded_learning_route(
                LearningIntentRouteTarget::MemoryEvidence,
                "memory_evidence.empty_proposed_content",
            ));
        }
        let source_identity = format!("learning-intent-evidence:{}", intent.learning_intent_id.0);
        match self
            .deps
            .memory_evidence
            .record_learning_memory_evidence(
                &intent.workspace_id,
                &sanitized,
                MemoryEvidenceSourceKind::LearningIntentRouteResult,
                source_identity.clone(),
                intent.source_session_id.clone(),
                intent.source_task_id.clone(),
                intent.source_goal_id.clone(),
                intent.confidence.max(50),
            )
            .await
        {
            Ok(()) => Ok(LearningIntentRouteResult {
                target: LearningIntentRouteTarget::MemoryEvidence,
                target_id: Some(source_identity),
                status: "ROUTED".to_owned(),
                degraded_reason: None,
            }),
            Err(_) => Ok(degraded_learning_route(
                LearningIntentRouteTarget::MemoryEvidence,
                "memory_evidence.record_failed",
            )),
        }
    }

    pub(super) async fn route_goal_summary_learning_intent(
        &self,
        intent: &LearningIntent,
    ) -> Result<LearningIntentRouteResult> {
        let Some(goal_id) = intent
            .source_goal_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            return Ok(LearningIntentRouteResult {
                target: LearningIntentRouteTarget::DeferredReview,
                target_id: None,
                status: "DEFERRED".to_owned(),
                degraded_reason: Some("goal_learning_summary.missing_source_goal".to_owned()),
            });
        };

        let route_result = LearningIntentRouteResult {
            target: LearningIntentRouteTarget::GoalMemoryLink,
            target_id: Some(goal_id.to_owned()),
            status: "ROUTED".to_owned(),
            degraded_reason: None,
        };
        let mut projection = intent.clone();
        projection
            .source_goal_id
            .clone_from(&route_result.target_id);
        projection.route_result = Some(route_result.clone());
        // The link is idempotent by goal and intent. Keep the intent approved if the write fails.
        self.deps
            .goal_links
            .record_learning_intent_goal_link(&projection)
            .await?;
        Ok(route_result)
    }

    pub(crate) async fn get_profile_fact(
        &self,
        profile_fact_id: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        self.get_profile_fact_for_owner(
            &zen_agent_domain::UserId::local_single_user(),
            profile_fact_id,
        )
        .await
    }

    pub(crate) async fn get_profile_fact_for_owner(
        &self,
        owner_id: &zen_agent_domain::UserId,
        profile_fact_id: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        let profile_fact_id = ProfileFactId(Uuid::parse_str(&profile_fact_id)?);
        Ok(self
            .deps
            .profiles
            .get_profile_fact(owner_id, &profile_fact_id)
            .await?
            .map(build_profile_fact_snapshot))
    }

    pub(crate) async fn explain_profile_fact(
        &self,
        profile_fact_id: String,
    ) -> Result<Option<String>> {
        self.explain_profile_fact_for_owner(
            &zen_agent_domain::UserId::local_single_user(),
            profile_fact_id,
        )
        .await
    }

    pub(crate) async fn explain_profile_fact_for_owner(
        &self,
        owner_id: &zen_agent_domain::UserId,
        profile_fact_id: String,
    ) -> Result<Option<String>> {
        Ok(self
            .get_profile_fact_for_owner(owner_id, profile_fact_id)
            .await?
            .map(|fact| fact.explanation))
    }

    pub(crate) async fn disable_profile_fact(
        &self,
        profile_fact_id: String,
        reason: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        self.disable_profile_fact_for_owner(
            &zen_agent_domain::UserId::local_single_user(),
            profile_fact_id,
            reason,
        )
        .await
    }

    pub(crate) async fn disable_profile_fact_for_owner(
        &self,
        owner_id: &zen_agent_domain::UserId,
        profile_fact_id: String,
        reason: String,
    ) -> Result<Option<ProfileFactSnapshot>> {
        let profile_fact_id = ProfileFactId(Uuid::parse_str(&profile_fact_id)?);
        Ok(self
            .deps
            .profiles
            .disable_profile_fact(owner_id, &profile_fact_id, reason)
            .await?
            .map(build_profile_fact_snapshot))
    }

    pub(crate) async fn reset_profile_facts(&self) -> Result<u64> {
        self.reset_profile_facts_for_owner(&zen_agent_domain::UserId::local_single_user())
            .await
    }

    pub(crate) async fn reset_profile_facts_for_owner(
        &self,
        owner_id: &zen_agent_domain::UserId,
    ) -> Result<u64> {
        self.deps.profiles.reset_profile_facts(owner_id).await
    }
}

pub(super) fn build_learning_intent_snapshot(intent: LearningIntent) -> LearningIntentSnapshot {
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

pub(super) fn build_profile_fact_snapshot(fact: ProfileFact) -> ProfileFactSnapshot {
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

pub(super) fn derive_profile_key(
    experience: &ExperienceRecord,
    task_input_text: &str,
) -> Option<String> {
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
