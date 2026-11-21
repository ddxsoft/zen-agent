use anyhow::Result;
use zen_agent_domain::{
    ExperienceRecord, LearningIntent, LearningIntentReviewState, RuntimeEventKind,
    RuntimeEventRecord, SessionId, SkillContextAttachedPayload,
};

use crate::{
    app::contracts::{
        LearningIntentDiagnostics, SessionActiveSkillDiagnosticsInput,
        SessionLearningDiagnosticsInput, SessionSkillContextEventDiagnosticsInput,
    },
    learning::{
        diagnostics::collect_active_skill_filesystem_diagnostics,
        snapshot::{ExperienceRecordSnapshot, SkillLifecycleReadinessSnapshot},
        workflow::skill_registry::build_skill_lifecycle_readiness_snapshot_from_snapshots,
    },
    readiness::{
        snapshot::ReadinessCheckSnapshot,
        workflow::{build_skill_lifecycle_readiness_check, SkillLifecycleReadinessCheckInput},
    },
    session::diagnostics::client_safe_relative_path,
};

use super::LearningService;

impl LearningService {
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

    pub(super) async fn inspect_learning_intent_diagnostics_impl(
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

    pub(super) async fn inspect_session_learning_diagnostics_impl(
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

    pub(super) async fn inspect_session_active_skill_diagnostics_impl(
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

    pub(super) fn inspect_session_skill_context_event_diagnostics_impl(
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

pub(super) fn build_experience_snapshot(record: ExperienceRecord) -> ExperienceRecordSnapshot {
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
