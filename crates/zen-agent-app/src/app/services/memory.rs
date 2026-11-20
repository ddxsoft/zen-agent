use std::sync::{Arc, Mutex};

#[cfg(test)]
#[path = "memory_finalization_tests.rs"]
mod finalization_tests;

use anyhow::{anyhow, Result};
use serde_json::json;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    BackgroundJobCompletedPayload, BackgroundJobId, BackgroundJobLifecycleState,
    BackgroundJobRecord, ContextBudgetPolicy, ContextSignalEmittedPayload,
    LearningIntentReviewState, MemoryArchivistMode, MemoryDepositionCandidate,
    MemoryDepositionPolicy, MemoryDepositionRunSummary, MemoryDepositionSkipReason,
    MemoryDepositionState, MemoryEvidenceChunk, MemoryEvidenceQuery, MemoryEvidenceRetrievalScope,
    MemoryEvidenceSourceKind, MemoryFailureCategory, MemoryId, MemoryImportanceRecord,
    MemoryImportanceReviewState, MemoryImportanceSignal, MemoryImportanceSource,
    MemoryImportanceTag, MemoryQualityMetrics, MemoryQualitySnapshot, MemoryRecallAdapterPath,
    MemoryRecallDegradedReason, MemoryRecord, MemoryRuntimeState, MemoryScope, RuntimeEventKind,
    RuntimeEventRecord, SessionId, SessionRecord, StewardshipGoalId, TaskId,
    VectorCandidateReadiness,
};
use zen_agent_ports::{
    BackgroundJobStorePort, LearningIntentStorePort, MemoryDepositionStorePort,
    MemoryEvidenceStorePort, MemoryQualityRecallEvent, MemoryStorePort,
};

use crate::{
    app::contracts::{
        LearningMemoryEvidenceRecorder, MemoryDiagnosticsReader,
        MemoryEvidenceDiagnosticsProjection, MemoryGoalLinkRecorder, MemoryGoalReader,
        MemoryRecallToolRuntime, MemorySessionReader, RuntimeEventJournal,
        SessionMemoryPromptDiagnosticsInput,
    },
    memory::{
        diagnostics::{
            MemoryDepositionDiagnosticsSnapshot, MemoryDepositionHygieneSnapshot,
            MemoryOperatorDiagnosticsProjection, MemoryRecallToolDiagnosticsSnapshot,
        },
        snapshot::{MemoryEvidenceSnapshot, MemorySnapshot},
        workflow::{
            deposition::{build_memory_deposition_candidate, MemoryDepositionProposalInput},
            evidence_ingestion::build_memory_evidence_ingest_batch,
            on_demand_recall::{
                build_on_demand_recall_query, project_finalized_operator_recall_results,
                MemoryOnDemandRecallInput, MemoryOnDemandRecallProjection,
            },
            write::{admit_memory_record_write, sanitize_memory_write_text},
        },
    },
    session::workflow::prompt_execution::PromptExecutionWorkflow,
    stewardship::snapshot::GoalMemoryLinkSnapshot,
};

#[derive(Clone)]
pub(crate) struct MemoryServiceDeps {
    pub prompt_context: Arc<super::prompt_context::PromptContextService>,
    pub memories: Arc<dyn MemoryStorePort>,
    pub evidence: Arc<dyn MemoryEvidenceStorePort>,
    pub deposition: Arc<dyn MemoryDepositionStorePort>,
    pub sessions: Arc<dyn MemorySessionReader>,
    pub goals: Arc<dyn MemoryGoalReader>,
    pub goal_links: Arc<dyn MemoryGoalLinkRecorder>,
    pub journal: Arc<dyn RuntimeEventJournal>,
    pub background_jobs: Arc<dyn BackgroundJobStorePort>,
    pub learning_intents: Arc<dyn LearningIntentStorePort + Send + Sync>,
    pub deposition_policy: MemoryDepositionPolicy,
}

#[derive(Clone)]
pub(crate) struct MemoryService {
    deps: MemoryServiceDeps,
    archivist_running: Arc<Mutex<std::collections::BTreeSet<String>>>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HybridRecallTriageEvidenceInput {
    pub workspace_id: String,
    pub readiness_snapshot_ref: Option<String>,
    pub enabled_at_unix_secs: i64,
    pub enabled_by: String,
    pub rollback_contact: String,
    pub note: Option<String>,
}

impl HybridRecallTriageEvidenceInput {
    fn is_valid_for_workspace(&self, workspace_id: &str) -> bool {
        self.workspace_id == workspace_id
            && !self.workspace_id.trim().is_empty()
            && !self.enabled_by.trim().is_empty()
            && !self.rollback_contact.trim().is_empty()
            && self
                .note
                .as_ref()
                .is_none_or(|note| note.chars().count() <= 256)
    }

    fn evidence_ref(&self, fallback: String) -> String {
        self.readiness_snapshot_ref
            .clone()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(fallback)
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HybridRecallGateInput {
    pub policy: ContextBudgetPolicy,
    pub memory_quality: MemoryQualitySnapshot,
    pub triage_evidence: Option<HybridRecallTriageEvidenceInput>,
    pub privacy_allowed: bool,
    pub vector_index_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HybridRecallGateDecision {
    pub allowed: bool,
    pub adapter_path_when_degraded: Option<MemoryRecallAdapterPath>,
    pub degraded_reason: Option<MemoryRecallDegradedReason>,
    pub evidence_ref: Option<String>,
    pub readiness_state: String,
    pub policy_state: String,
    pub privacy_state: String,
    pub index_state: String,
}

pub fn build_hybrid_recall_gate_decision(input: HybridRecallGateInput) -> HybridRecallGateDecision {
    let readiness_state = input
        .memory_quality
        .vector_candidate_readiness
        .as_str()
        .to_owned();
    let policy_state = if input.policy.hybrid_recall_enabled {
        "enabled"
    } else {
        "disabled"
    }
    .to_owned();
    let privacy_state = if input.privacy_allowed {
        "allowed"
    } else {
        "denied"
    }
    .to_owned();
    let index_state = if input.vector_index_available {
        "available"
    } else {
        "unavailable"
    }
    .to_owned();
    let fallback_ref = format!(
        "memory-quality:{}:{}",
        input.memory_quality.workspace_id,
        input.memory_quality.generated_at.unix_timestamp()
    );
    let triage_ref = input
        .triage_evidence
        .as_ref()
        .filter(|evidence| evidence.is_valid_for_workspace(&input.memory_quality.workspace_id))
        .map(|evidence| evidence.evidence_ref(fallback_ref.clone()));

    let degraded_reason = if !input.policy.hybrid_recall_enabled {
        Some(MemoryRecallDegradedReason::VectorPolicyDisabled)
    } else if input.memory_quality.vector_candidate_readiness
        != VectorCandidateReadiness::CandidateReady
    {
        Some(MemoryRecallDegradedReason::VectorReadinessNotMet)
    } else if input.policy.require_vector_triage_evidence && triage_ref.is_none() {
        Some(MemoryRecallDegradedReason::VectorTriageMissing)
    } else if !input.privacy_allowed {
        Some(MemoryRecallDegradedReason::VectorPrivacyDenied)
    } else if !input.vector_index_available {
        Some(MemoryRecallDegradedReason::VectorIndexUnavailable)
    } else {
        None
    };

    HybridRecallGateDecision {
        allowed: degraded_reason.is_none(),
        adapter_path_when_degraded: degraded_reason
            .is_some()
            .then_some(MemoryRecallAdapterPath::VectorDegradedToFts),
        degraded_reason,
        evidence_ref: triage_ref,
        readiness_state,
        policy_state,
        privacy_state,
        index_state,
    }
}

impl MemoryService {
    pub(crate) fn new(deps: MemoryServiceDeps) -> Self {
        Self {
            deps,
            archivist_running: Arc::new(Mutex::new(Default::default())),
        }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "memory"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.memories,
            &self.deps.evidence,
            &self.deps.deposition,
            &self.deps.sessions,
            &self.deps.goals,
            &self.deps.goal_links,
            &self.deps.journal,
            &self.deps.background_jobs,
            &self.deps.learning_intents,
            &self.deps.deposition_policy,
        );
        10
    }

    pub(crate) async fn recall_memory_on_demand(
        &self,
        input: MemoryOnDemandRecallInput,
    ) -> Result<MemoryOnDemandRecallProjection> {
        <Self as MemoryRecallToolRuntime>::recall_memory_on_demand(self, input).await
    }

    pub(crate) async fn inspect_memory_quality(
        &self,
        workspace_id: &str,
    ) -> Result<MemoryQualitySnapshot> {
        let now = OffsetDateTime::now_utc();
        match fetch_workspace_memory_quality_snapshot(
            self.deps.memories.as_ref(),
            self.deps.deposition.as_ref(),
            workspace_id,
        )
        .await
        {
            Ok(snapshot) => Ok(snapshot),
            Err(error) => {
                let mut degraded = MemoryQualitySnapshot::new(
                    workspace_id.to_owned(),
                    7,
                    30,
                    now,
                    MemoryQualityMetrics::default(),
                )?;
                degraded.degraded_reason = Some(format!("memory_quality_rollup_failed: {error}"));
                Ok(degraded)
            }
        }
    }

    pub(crate) async fn remember_user_memory(
        &self,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        let now = OffsetDateTime::now_utc();
        let record = MemoryRecord::new_user(title, content, now);
        let admission = admit_memory_record_write(record);
        let stored = self.deps.memories.create_memory(admission.record).await?;
        Ok(build_memory_snapshot(stored))
    }

    pub(crate) async fn remember_workspace_memory(
        &self,
        workspace_id: String,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        let now = OffsetDateTime::now_utc();
        let record = MemoryRecord::new_workspace(workspace_id, title, content, now);
        let admission = admit_memory_record_write(record);
        let stored = self.deps.memories.create_memory(admission.record).await?;
        Ok(build_memory_snapshot(stored))
    }

    pub(crate) async fn propose_memory_importance_for_test(
        &self,
        workspace_id: String,
        memory_id: String,
        tag: MemoryImportanceTag,
        signal: MemoryImportanceSignal,
    ) -> Result<MemoryImportanceRecord> {
        let memory_id = MemoryId(Uuid::parse_str(&memory_id)?);
        let record = MemoryImportanceRecord::new_proposal(
            workspace_id,
            memory_id,
            tag,
            signal,
            MemoryImportanceSource::HeuristicExtract,
            OffsetDateTime::now_utc(),
        )?;
        self.deps
            .deposition
            .persist_memory_importance_record(record)
            .await
    }

    pub(crate) async fn commit_memory_importance_for_test(
        &self,
        workspace_id: String,
        memory_id: String,
        operator_note: String,
    ) -> Result<MemoryImportanceRecord> {
        self.commit_memory_importance_tag(workspace_id, memory_id, operator_note)
            .await
    }

    pub(crate) async fn propose_memory_importance_tag_for_test(
        &self,
        workspace_id: String,
        memory_id: String,
        signal: MemoryImportanceSignal,
    ) -> Result<Option<MemoryImportanceRecord>> {
        self.propose_memory_importance_tag(workspace_id, memory_id, signal)
            .await
    }

    pub(crate) async fn propose_memory_importance_tag(
        &self,
        workspace_id: String,
        memory_id: String,
        signal: MemoryImportanceSignal,
    ) -> Result<Option<MemoryImportanceRecord>> {
        let memory_id = MemoryId(Uuid::parse_str(&memory_id)?);
        let Some(memory) = self.deps.memories.get_memory(&memory_id).await? else {
            return Err(anyhow!("memory not found"));
        };
        if memory
            .workspace_id
            .as_ref()
            .is_some_and(|memory_workspace_id| memory_workspace_id != &workspace_id)
        {
            return Err(anyhow!("memory workspace mismatch"));
        }
        if self
            .has_existing_importance_review_for_memory(&workspace_id, &memory_id)
            .await?
        {
            return Ok(None);
        }
        if self
            .has_pending_learning_intent_for_memory(&workspace_id, &memory)
            .await?
        {
            return Ok(None);
        }

        let record = MemoryImportanceRecord::new_proposal(
            workspace_id,
            memory_id,
            MemoryImportanceTag::from_signal(signal),
            signal,
            MemoryImportanceSource::HeuristicExtract,
            OffsetDateTime::now_utc(),
        )?;
        self.deps
            .deposition
            .persist_memory_importance_record(record)
            .await
            .map(Some)
    }

    pub(crate) async fn commit_memory_importance_tag(
        &self,
        workspace_id: String,
        memory_id: String,
        operator_note: String,
    ) -> Result<MemoryImportanceRecord> {
        let memory_id = MemoryId(Uuid::parse_str(&memory_id)?);
        self.deps
            .deposition
            .review_memory_importance_tag(
                &workspace_id,
                &memory_id,
                MemoryImportanceReviewState::Committed,
                Some(operator_note),
                OffsetDateTime::now_utc(),
            )
            .await?
            .ok_or_else(|| anyhow!("memory importance proposal not found"))
    }

    pub(crate) async fn reject_memory_importance_for_test(
        &self,
        workspace_id: String,
        memory_id: String,
        operator_note: String,
    ) -> Result<MemoryImportanceRecord> {
        self.reject_memory_importance_tag(workspace_id, memory_id, operator_note)
            .await
    }

    pub(crate) async fn reject_memory_importance_tag(
        &self,
        workspace_id: String,
        memory_id: String,
        operator_note: String,
    ) -> Result<MemoryImportanceRecord> {
        let memory_id = MemoryId(Uuid::parse_str(&memory_id)?);
        self.deps
            .deposition
            .review_memory_importance_tag(
                &workspace_id,
                &memory_id,
                MemoryImportanceReviewState::Rejected,
                Some(operator_note),
                OffsetDateTime::now_utc(),
            )
            .await?
            .ok_or_else(|| anyhow!("memory importance proposal not found"))
    }

    #[allow(dead_code)]
    pub(crate) async fn override_memory_importance_tag(
        &self,
        workspace_id: String,
        memory_id: String,
        tag: MemoryImportanceTag,
        signal: MemoryImportanceSignal,
        operator_note: String,
    ) -> Result<MemoryImportanceRecord> {
        let memory_id = MemoryId(Uuid::parse_str(&memory_id)?);
        let now = OffsetDateTime::now_utc();
        let mut record = MemoryImportanceRecord::new_proposal(
            workspace_id,
            memory_id,
            tag,
            signal,
            MemoryImportanceSource::OperatorOverride,
            now,
        )?;
        record.review_state = MemoryImportanceReviewState::Overridden;
        record.operator_note = Some(operator_note);
        self.deps
            .deposition
            .persist_memory_importance_record(record)
            .await
    }

    pub(crate) async fn remember_session_memory(
        &self,
        session_id: String,
        source_task_id: Option<String>,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.deps.sessions.get_memory_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let source_task_id = source_task_id
            .as_deref()
            .map(Uuid::parse_str)
            .transpose()?
            .map(TaskId);
        let now = OffsetDateTime::now_utc();
        let record = MemoryRecord::new_session(
            session.workspace_id.clone(),
            session.session_id,
            source_task_id,
            title,
            content,
            now,
        );
        let admission = admit_memory_record_write(record);
        let stored = if session.owner_id == zen_agent_domain::UserId::local_single_user() {
            self.deps.memories.create_memory(admission.record).await?
        } else {
            self.deps
                .memories
                .create_memory_for_owner(&session.owner_id, admission.record)
                .await?
        };
        Ok(build_memory_snapshot(stored))
    }

    pub(crate) async fn list_memory_evidence_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.deps.sessions.get_memory_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        self.list_memory_evidence(MemoryEvidenceQuery {
            workspace_id: session.workspace_id,
            scope: MemoryEvidenceRetrievalScope::Session,
            goal_id: None,
            session_id: Some(session_id),
            include_lifecycle_states: None,
            include_review_states: None,
            limit: limit as u32,
        })
        .await
    }

    pub(crate) async fn list_memory_evidence_for_goal(
        &self,
        goal_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        let goal_id_value = StewardshipGoalId(Uuid::parse_str(&goal_id)?);
        let Some(goal) = self.deps.goals.get_memory_goal(&goal_id_value).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        self.list_memory_evidence(MemoryEvidenceQuery {
            workspace_id: goal.workspace_id,
            scope: MemoryEvidenceRetrievalScope::Goal,
            goal_id: Some(goal_id),
            session_id: None,
            include_lifecycle_states: None,
            include_review_states: None,
            limit: limit as u32,
        })
        .await
    }

    pub(crate) async fn list_memory_evidence_for_workspace(
        &self,
        workspace_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        self.list_memory_evidence(MemoryEvidenceQuery {
            workspace_id,
            scope: MemoryEvidenceRetrievalScope::Workspace,
            goal_id: None,
            session_id: None,
            include_lifecycle_states: None,
            include_review_states: None,
            limit: limit as u32,
        })
        .await
    }

    pub(crate) async fn ingest_memory_evidence_for_test(
        &self,
        session_id: String,
        goal_id: Option<String>,
        source_text: String,
    ) -> Result<MemoryEvidenceSnapshot> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.deps.sessions.get_memory_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let receipt = self
            .ingest_memory_evidence_from_source(
                &session.workspace_id,
                &source_text,
                MemoryEvidenceSourceKind::Manual,
                format!("manual:test:{}", Uuid::new_v4()),
                Some(session_id),
                None,
                goal_id,
                None,
                None,
                None,
                80,
            )
            .await?;
        let Some(chunk_id) = receipt.chunk_ids.first() else {
            return Err(anyhow!("memory evidence ingest produced no chunks"));
        };
        let Some(chunk) = self
            .deps
            .evidence
            .get_memory_evidence_chunk(chunk_id)
            .await?
        else {
            return Err(anyhow!("memory evidence chunk not found after ingest"));
        };
        Ok(build_memory_evidence_snapshot(chunk))
    }

    pub(crate) async fn attempt_session_memory_write_for_test(
        &self,
        session_id: String,
        task_id: String,
        title: String,
        content: String,
    ) -> Result<()> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let Some(session) = self.deps.sessions.get_memory_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let record = MemoryRecord::new_session(
            session.workspace_id.clone(),
            session.session_id.clone(),
            Some(task_id.clone()),
            title,
            content,
            OffsetDateTime::now_utc(),
        );
        let (write_state, write_note, write_error) =
            match self.deps.memories.create_memory(record).await {
                Ok(_) => (MemoryRuntimeState::Ok, "written".to_owned(), None),
                Err(error) => (
                    MemoryRuntimeState::Degraded,
                    "write_failed_non_terminal".to_owned(),
                    Some(classify_memory_error_category(&error.to_string())),
                ),
            };
        let events = self.deps.journal.list(&session_id).await?;
        let latest_context = latest_context_payload(&events);
        let mut next_sequence_no = events
            .iter()
            .map(|event| event.sequence_no)
            .max()
            .unwrap_or(0)
            + 1;
        let mut note = format!(
            "memory_write={} memory_write_note={}",
            write_state.as_note_str(),
            write_note
        );
        if let Some(error_category) = write_error {
            note.push_str(" memory_write_error=");
            note.push_str(error_category.as_str());
        }
        self.deps
            .journal
            .append(
                &session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ContextSignalEmitted,
                serde_json::to_string(
                    &PromptExecutionWorkflow::memory_write_context_signal_emitted_payload(
                        task_id.0.to_string(),
                        latest_context.as_ref(),
                        note,
                    ),
                )?,
            )
            .await?;
        Ok(())
    }

    async fn list_memory_evidence(
        &self,
        query: MemoryEvidenceQuery,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        let chunks = self.deps.evidence.list_memory_evidence(query).await?;
        Ok(chunks
            .into_iter()
            .map(build_memory_evidence_snapshot)
            .collect())
    }

    pub(crate) fn memory_deposition_policy_for_test(&self) -> MemoryDepositionPolicy {
        self.deps.deposition_policy.clone()
    }

    pub(crate) async fn propose_memory_deposition_candidate_for_test(
        &self,
        candidate: MemoryDepositionCandidate,
    ) -> Result<MemoryDepositionCandidate> {
        if !self.deps.deposition_policy.enabled {
            let mut skipped = candidate;
            skipped.state = MemoryDepositionState::Skipped;
            skipped.skip_reason = Some(MemoryDepositionSkipReason::PolicyDisabled);
            skipped.updated_at = OffsetDateTime::now_utc();
            return Ok(skipped);
        }
        self.deps
            .deposition
            .persist_memory_deposition_candidate(candidate)
            .await
    }

    pub(crate) async fn propose_memory_deposition_for_test(
        &self,
        input: MemoryDepositionProposalInput,
    ) -> Result<MemoryDepositionCandidate> {
        self.propose_memory_deposition_candidate(input).await
    }

    pub(crate) async fn propose_memory_deposition_candidate(
        &self,
        input: MemoryDepositionProposalInput,
    ) -> Result<MemoryDepositionCandidate> {
        Ok(self
            .admit_memory_deposition_proposal(input)
            .await?
            .candidate)
    }

    async fn admit_memory_deposition_proposal(
        &self,
        input: MemoryDepositionProposalInput,
    ) -> Result<zen_agent_domain::MemoryDepositionAdmissionReceipt> {
        let now = OffsetDateTime::now_utc();
        let mut candidate = build_memory_deposition_candidate(
            input,
            self.deps.deposition_policy.max_preview_chars as usize,
            now,
        )?;

        if !self.deps.deposition_policy.enabled {
            candidate.state = MemoryDepositionState::Skipped;
            candidate.skip_reason = Some(MemoryDepositionSkipReason::PolicyDisabled);
            candidate.updated_at = now;
            return Ok(zen_agent_domain::MemoryDepositionAdmissionReceipt {
                candidate,
                inserted: false,
            });
        }

        if candidate.state == MemoryDepositionState::Proposed
            && self
                .has_pending_learning_intent_for_deposition(&candidate)
                .await?
        {
            candidate.state = MemoryDepositionState::Skipped;
            candidate.skip_reason = Some(MemoryDepositionSkipReason::PendingLearningIntent);
            candidate.updated_at = now;
        }

        let mut accepted_memory = None;
        if candidate.state == MemoryDepositionState::Proposed
            && self
                .deps
                .deposition_policy
                .auto_accept_kinds
                .contains(&candidate.kind)
        {
            let record = match candidate.scope {
                MemoryScope::User => MemoryRecord::new_user(
                    candidate.title_preview.clone(),
                    candidate.content_preview.clone(),
                    now,
                ),
                MemoryScope::Workspace => MemoryRecord::new_workspace(
                    candidate.workspace_id.clone(),
                    candidate.title_preview.clone(),
                    candidate.content_preview.clone(),
                    now,
                ),
                MemoryScope::Session => {
                    candidate.state = MemoryDepositionState::Skipped;
                    candidate.skip_reason = Some(MemoryDepositionSkipReason::BudgetExceeded);
                    candidate.updated_at = now;
                    return self
                        .deps
                        .deposition
                        .admit_memory_deposition(zen_agent_domain::MemoryDepositionAdmission {
                            candidate,
                            accepted_memory: None,
                        })
                        .await;
                }
            };
            let admission = admit_memory_record_write(record);
            candidate.state = MemoryDepositionState::Accepted;
            candidate.accepted_memory_id = Some(admission.record.memory_id.clone());
            accepted_memory = Some(admission.record);
            candidate.updated_at = now;
        }

        self.deps
            .deposition
            .admit_memory_deposition(zen_agent_domain::MemoryDepositionAdmission {
                candidate,
                accepted_memory,
            })
            .await
    }

    async fn has_pending_learning_intent_for_deposition(
        &self,
        candidate: &MemoryDepositionCandidate,
    ) -> Result<bool> {
        let pending = self
            .deps
            .learning_intents
            .list_learning_intents(
                &candidate.workspace_id,
                Some(LearningIntentReviewState::PendingReview),
                50,
            )
            .await?;
        let candidate_content = normalize_deposition_match_text(&candidate.content_preview);
        Ok(pending.iter().any(|intent| {
            let intent_content = normalize_deposition_match_text(&intent.proposed_content);
            !candidate_content.is_empty()
                && (intent_content.contains(&candidate_content)
                    || candidate_content.contains(&intent_content))
        }))
    }

    async fn has_existing_importance_review_for_memory(
        &self,
        workspace_id: &str,
        memory_id: &MemoryId,
    ) -> Result<bool> {
        let records = self
            .deps
            .deposition
            .list_latest_memory_importance_records(workspace_id, 100)
            .await?;
        Ok(records.iter().any(|record| {
            &record.memory_id == memory_id
                && matches!(
                    record.review_state,
                    MemoryImportanceReviewState::Proposed
                        | MemoryImportanceReviewState::Committed
                        | MemoryImportanceReviewState::Overridden
                )
        }))
    }

    async fn has_pending_learning_intent_for_memory(
        &self,
        workspace_id: &str,
        memory: &MemoryRecord,
    ) -> Result<bool> {
        let pending = self
            .deps
            .learning_intents
            .list_learning_intents(
                workspace_id,
                Some(LearningIntentReviewState::PendingReview),
                50,
            )
            .await?;
        let memory_content =
            normalize_deposition_match_text(&format!("{} {}", memory.title, memory.content));
        Ok(pending.iter().any(|intent| {
            let intent_content = normalize_deposition_match_text(&intent.proposed_content);
            !memory_content.is_empty()
                && (intent_content.contains(&memory_content)
                    || memory_content.contains(&intent_content))
        }))
    }

    pub(crate) async fn list_latest_memory_deposition_candidates_for_test(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionCandidate>> {
        self.deps
            .deposition
            .list_latest_memory_deposition_candidates(workspace_id, limit)
            .await
    }

    pub(crate) async fn list_latest_memory_importance_for_test(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryImportanceRecord>> {
        self.deps
            .deposition
            .list_latest_memory_importance_records(workspace_id, limit)
            .await
    }

    pub(crate) async fn run_memory_archivist_for_test(
        &self,
        workspace_id: String,
        session_id: Option<String>,
    ) -> Result<MemoryDepositionRunSummary> {
        self.run_memory_archivist("explicit", workspace_id, session_id)
            .await
    }

    pub(crate) async fn run_memory_archivist_with_source_for_test(
        &self,
        workspace_id: String,
        source_text: String,
    ) -> Result<MemoryDepositionRunSummary> {
        let now = OffsetDateTime::now_utc();
        let proposal = MemoryDepositionProposalInput {
            workspace_id: workspace_id.clone(),
            scope: MemoryScope::Workspace,
            signal: MemoryImportanceSignal::StableWorkspaceDecision,
            rule_sub_key: None,
            title: "Archivist extracted workspace decision".to_owned(),
            content: source_text,
            confidence_label: "high".to_owned(),
            source_event_ids: vec!["manual:test".to_owned()],
            source_sequence_start: Some(1),
            source_sequence_end: Some(1),
        };
        let receipt = self.admit_memory_deposition_proposal(proposal).await?;
        let duplicate = !receipt.inserted;
        let candidate = receipt.candidate;
        let run = MemoryDepositionRunSummary::new(
            workspace_id,
            "explicit".to_owned(),
            1,
            1,
            u32::from(
                !duplicate
                    && (candidate.state == MemoryDepositionState::Proposed
                        || candidate.state == MemoryDepositionState::Accepted),
            ),
            u32::from(duplicate || candidate.state == MemoryDepositionState::Skipped),
            u32::from(duplicate),
            now,
        )?;
        self.deps
            .deposition
            .persist_memory_deposition_run(run)
            .await
    }

    pub(crate) async fn mark_memory_archivist_running_for_test(
        &self,
        workspace_id: String,
    ) -> Result<()> {
        self.archivist_running
            .lock()
            .expect("memory archivist guard poisoned")
            .insert(workspace_id);
        Ok(())
    }

    pub(crate) async fn run_memory_archivist(
        &self,
        trigger: &str,
        workspace_id: String,
        session_id: Option<String>,
    ) -> Result<MemoryDepositionRunSummary> {
        let now = OffsetDateTime::now_utc();
        if !self.deps.deposition_policy.enabled
            || self.deps.deposition_policy.archivist_mode != MemoryArchivistMode::Deterministic
        {
            return MemoryDepositionRunSummary::new(
                workspace_id,
                trigger.to_owned(),
                0,
                0,
                0,
                1,
                0,
                now,
            );
        }

        if !self.acquire_memory_archivist_run(&workspace_id).await {
            let mut run = MemoryDepositionRunSummary::new(
                workspace_id,
                trigger.to_owned(),
                0,
                0,
                0,
                0,
                0,
                now,
            )?;
            run.degraded_count = 1;
            run.degraded_reason =
                Some(zen_agent_domain::MemoryDepositionDegradedReason::ReentrySuppressed);
            run.session_id = session_id
                .as_deref()
                .map(|id| Uuid::parse_str(id).map(SessionId))
                .transpose()?;
            return self
                .deps
                .deposition
                .persist_memory_deposition_run(run)
                .await;
        }

        let result = self
            .run_memory_archivist_inner(trigger, workspace_id.clone(), session_id)
            .await;
        self.release_memory_archivist_run(&workspace_id).await;
        result
    }

    async fn run_memory_archivist_inner(
        &self,
        trigger: &str,
        workspace_id: String,
        session_id: Option<String>,
    ) -> Result<MemoryDepositionRunSummary> {
        crate::memory::workflow::archivist_page::run_archivist_page(
            self.deps.journal.as_ref(),
            self.deps.deposition.as_ref(),
            self.deps.learning_intents.as_ref(),
            &self.deps.deposition_policy,
            workspace_id,
            session_id,
            trigger,
        )
        .await
    }

    async fn acquire_memory_archivist_run(&self, workspace_id: &str) -> bool {
        self.archivist_running
            .lock()
            .expect("memory archivist guard poisoned")
            .insert(workspace_id.to_owned())
    }

    async fn release_memory_archivist_run(&self, workspace_id: &str) {
        self.archivist_running
            .lock()
            .expect("memory archivist guard poisoned")
            .remove(workspace_id);
    }

    pub(crate) async fn list_latest_memory_deposition_runs_for_test(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionRunSummary>> {
        self.deps
            .deposition
            .list_latest_memory_deposition_runs(workspace_id, limit)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn ingest_memory_evidence_from_source(
        &self,
        workspace_id: &str,
        source_text: &str,
        source_kind: MemoryEvidenceSourceKind,
        source_identity: String,
        source_session_id: Option<SessionId>,
        source_task_id: Option<TaskId>,
        source_goal_id: Option<String>,
        source_tool_call_id: Option<String>,
        source_channel_id: Option<String>,
        source_runtime_event_id: Option<String>,
        score: u8,
    ) -> Result<zen_agent_domain::MemoryEvidenceIngestReceipt> {
        let link_goal_id = source_goal_id.clone();
        let derivation_session_id = source_session_id.clone();
        let derivation_task_id = source_task_id.clone();
        let sanitized_source_text = sanitize_memory_write_text(source_text);
        let batch = build_memory_evidence_ingest_batch(
            workspace_id,
            &sanitized_source_text,
            source_kind,
            source_identity,
            source_session_id,
            source_task_id,
            source_goal_id,
            source_tool_call_id,
            source_channel_id,
            source_runtime_event_id,
            score,
            OffsetDateTime::now_utc(),
        )?;
        let receipt = self.deps.evidence.ingest_memory_evidence(batch).await?;
        if let Some(goal_id) = link_goal_id {
            let goal_id = StewardshipGoalId(Uuid::parse_str(&goal_id)?);
            for chunk_id in &receipt.chunk_ids {
                if let Ok(Some(chunk)) =
                    self.deps.evidence.get_memory_evidence_chunk(chunk_id).await
                {
                    if chunk.is_prompt_eligible() {
                        let _ = self
                            .deps
                            .goal_links
                            .record_memory_evidence_chunk_link(
                                goal_id.clone(),
                                chunk_id,
                                format!("Memory evidence chunk {}", chunk_id.0),
                                format!("MEMORY_EVIDENCE_CHUNK:{}", chunk_id.0),
                                chunk.score,
                            )
                            .await;
                    }
                }
            }
        }
        if let (Some(session_id), Some(task_id)) = (derivation_session_id, derivation_task_id) {
            if receipt.admitted_count > 0 {
                self.queue_memory_evidence_derivation_jobs(
                    session_id,
                    task_id,
                    receipt
                        .chunk_ids
                        .iter()
                        .map(|chunk_id| chunk_id.0.clone())
                        .collect(),
                    OffsetDateTime::now_utc(),
                )
                .await?;
            }
        }
        Ok(receipt)
    }

    pub(crate) async fn link_memory_evidence_chunk_to_goal_memory(
        &self,
        goal_id: &str,
        chunk_id: &str,
    ) -> Result<GoalMemoryLinkSnapshot> {
        let goal_id_value = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        let Some(goal) = self.deps.goals.get_memory_goal(&goal_id_value).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        let chunk_id_value = zen_agent_domain::MemoryEvidenceChunkId(chunk_id.to_owned());
        let Some(chunk) = self
            .deps
            .evidence
            .get_memory_evidence_chunk(&chunk_id_value)
            .await?
        else {
            return Err(anyhow!("memory evidence chunk not found"));
        };
        if chunk.workspace_id != goal.workspace_id {
            return Err(anyhow!("memory evidence chunk workspace mismatch"));
        }
        if !chunk.is_prompt_eligible() {
            return Err(anyhow!(
                "memory evidence chunk is not admitted and accepted"
            ));
        }
        if chunk
            .provenance
            .source_goal_id
            .as_deref()
            .is_some_and(|source_goal_id| source_goal_id != goal_id)
        {
            return Err(anyhow!("memory evidence chunk goal mismatch"));
        }

        self.deps
            .goal_links
            .record_memory_evidence_chunk_link(
                goal_id_value,
                &chunk.chunk_id,
                format!("Memory evidence chunk {}", chunk.chunk_id.0),
                format!("MEMORY_EVIDENCE_CHUNK:{}", chunk.chunk_id.0),
                chunk.score,
            )
            .await
    }

    async fn queue_memory_evidence_derivation_jobs(
        &self,
        session_id: SessionId,
        task_id: TaskId,
        chunk_ids: Vec<String>,
        now: OffsetDateTime,
    ) -> Result<()> {
        let payload_json = json!({
            "chunk_ids": chunk_ids,
            "schema_version": MEMORY_EVIDENCE_DERIVATION_JOB_SCHEMA_VERSION,
        })
        .to_string();

        for job_type in ["memory_evidence.rescore", "memory_evidence.summary"] {
            let unsupported = job_type == "memory_evidence.rescore";
            self.deps
                .background_jobs
                .create_background_job(BackgroundJobRecord {
                    background_job_id: BackgroundJobId(Uuid::new_v4()),
                    task_id: task_id.clone(),
                    session_id: session_id.clone(),
                    job_type: job_type.to_owned(),
                    payload_json: payload_json.clone(),
                    due_at: if unsupported {
                        now
                    } else {
                        now + time::Duration::minutes(5)
                    },
                    lifecycle_state: if unsupported {
                        BackgroundJobLifecycleState::Failed
                    } else {
                        BackgroundJobLifecycleState::Pending
                    },
                    output_json: None,
                    last_error: unsupported.then(|| {
                        crate::maintenance::evidence_derivation::RESCORE_UNSUPPORTED.to_owned()
                    }),
                    created_at: now,
                    updated_at: now,
                    started_at: None,
                    finished_at: unsupported.then_some(now),
                })
                .await?;
        }

        Ok(())
    }
}

#[async_trait::async_trait]
impl MemoryRecallToolRuntime for MemoryService {
    async fn recall_memory_for_model(
        &self,
        context: crate::app::contracts::TrustedModelRecallContext,
        args: crate::memory::workflow::on_demand_recall::ModelMemoryRecallArgs,
    ) -> Result<zen_agent_domain::MemoryRecallOutcome> {
        let session = self
            .deps
            .sessions
            .authorize_memory_session(&context.session().session_id, context.actor())
            .await?;
        anyhow::ensure!(&session == context.session(), "team.retrieval.denied");
        let input = MemoryOnDemandRecallInput {
            workspace_id: session.workspace_id.clone(),
            session_id: Some(session.session_id.0.to_string()),
            query_text: args.query_text,
            scopes: args.scopes,
            limit: args.limit,
            min_score: args.min_score,
            char_budget: args.char_budget,
        };
        let mut query = build_on_demand_recall_query(&input, OffsetDateTime::now_utc())?;
        query.owner_id = session.owner_id;
        let outcome = self.recall_finalized_query(query, true).await?;
        let current = self
            .deps
            .sessions
            .authorize_memory_session(&session.session_id, context.actor())
            .await?;
        anyhow::ensure!(current == session, "team.retrieval.denied");
        Ok(outcome)
    }
    async fn recall_memory_on_demand(
        &self,
        input: MemoryOnDemandRecallInput,
    ) -> Result<MemoryOnDemandRecallProjection> {
        let mut query = match build_on_demand_recall_query(&input, OffsetDateTime::now_utc()) {
            Ok(query) => query,
            Err(_) => {
                return Ok(MemoryOnDemandRecallProjection {
                    state: "degraded".to_owned(),
                    reason: "validation_failed".to_owned(),
                    summary: Some("Memory recall was not executed: invalid arguments. Retry with nonblank query_text (1..512 characters), nonempty scopes containing only USER, WORKSPACE, or SESSION (case-sensitive), limit 1..20, and optional char_budget 1..8192 and min_score 0..4294967295. SESSION requires a valid current session.".to_owned()),
                    citations: Vec::new(),
                    rendered_chars: 0,
                    adapter_path: "unknown".to_owned(),
                    candidate_count: 0,
                    scored_count: 0,
                    post_min_score_count: 0,
                    selected_count: 0,
                    zero_match_bucket: None,
                    degraded_reason: Some("validation_failed".to_owned()),
                    top_result_breakdown: None,
                });
            }
        };
        if let Some(id) = query.session_id.as_ref() {
            let session = self
                .deps
                .sessions
                .authorize_memory_session(id, None)
                .await?;
            anyhow::ensure!(
                session.workspace_id == query.workspace_id,
                "team.retrieval.denied"
            );
            query.owner_id = session.owner_id;
        } else {
            anyhow::ensure!(
                self.deps.sessions.local_memory_profile_enabled(),
                "team.retrieval.denied"
            );
        }
        let caller_limit = input.limit;
        let result = self.recall_finalized_query(query, false).await;
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error)
                if error
                    .chain()
                    .any(|cause| cause.to_string().contains(".denied")) =>
            {
                return Err(error)
            }
            Err(_) => {
                return Ok(MemoryOnDemandRecallProjection {
                    state: "degraded".to_owned(),
                    reason: "store_unavailable".to_owned(),
                    summary: None,
                    citations: Vec::new(),
                    rendered_chars: 0,
                    adapter_path: "unknown".to_owned(),
                    candidate_count: 0,
                    scored_count: 0,
                    post_min_score_count: 0,
                    selected_count: 0,
                    zero_match_bucket: None,
                    degraded_reason: Some("store_unavailable".to_owned()),
                    top_result_breakdown: None,
                });
            }
        };
        Ok(project_finalized_operator_recall_results(
            outcome,
            caller_limit,
            input.char_budget,
        ))
    }
}

impl MemoryService {
    async fn recall_finalized_query(
        &self,
        query: zen_agent_domain::MemoryRecallQuery,
        model: bool,
    ) -> Result<zen_agent_domain::MemoryRecallOutcome> {
        let execution = if model {
            self.deps
                .prompt_context
                .recall_memories_for_model(query)
                .await?
        } else {
            self.deps
                .prompt_context
                .recall_memories_on_demand(query)
                .await?
        };
        anyhow::ensure!(
            !matches!(
                execution.status,
                zen_agent_domain::MemoryRecallExecutionStatus::AllChannelsFailed
                    | zen_agent_domain::MemoryRecallExecutionStatus::AuthoritativeStoreFailed
            ),
            "memory.recall.store_unavailable"
        );
        Ok(execution.outcome)
    }
}

const MEMORY_EVIDENCE_DERIVATION_JOB_SCHEMA_VERSION: &str =
    crate::maintenance::evidence_derivation::PAYLOAD_SCHEMA;

fn build_memory_deposition_hygiene_snapshot(
    policy: &MemoryDepositionPolicy,
    runs: &[MemoryDepositionRunSummary],
    candidates: &[MemoryDepositionCandidate],
    run_retention_limit: u32,
    candidate_retention_limit: u32,
    accepted_count: u32,
) -> MemoryDepositionHygieneSnapshot {
    let candidate_duplicate_count = candidates
        .iter()
        .filter(|candidate| candidate.skip_reason == Some(MemoryDepositionSkipReason::Duplicate))
        .count() as u32;
    let duplicate_count = runs
        .iter()
        .map(|run| run.duplicate_count)
        .sum::<u32>()
        .max(candidate_duplicate_count);
    let latest_duplicate_reason = candidates
        .iter()
        .find(|candidate| candidate.skip_reason == Some(MemoryDepositionSkipReason::Duplicate))
        .map(|_| "duplicate".to_owned())
        .or_else(|| (duplicate_count > 0).then(|| "duplicate".to_owned()));
    let zero_accepted_run_streak = if policy.enabled && accepted_count == 0 {
        runs.len() as u32
    } else {
        0
    };
    let mut misconfiguration_hints = Vec::new();
    if zero_accepted_run_streak >= policy.duplicate_window.max(1) {
        misconfiguration_hints.push("enabled_zero_accepted_runs".to_owned());
    }
    if duplicate_count >= policy.duplicate_window.max(1) {
        misconfiguration_hints.push("duplicate_window_saturated".to_owned());
    }
    MemoryDepositionHygieneSnapshot {
        run_retention_limit,
        candidate_retention_limit,
        duplicate_window: policy.duplicate_window,
        observed_run_count: runs.len() as u32,
        observed_candidate_count: candidates.len() as u32,
        duplicate_count,
        latest_duplicate_reason,
        accepted_count,
        accepted_sanitized_count: accepted_count,
        zero_accepted_run_streak,
        misconfiguration_hints,
        degraded_reason: None,
    }
}

#[async_trait::async_trait]
impl MemoryDiagnosticsReader for MemoryService {
    async fn inspect_memory_operator_diagnostics(
        &self,
        workspace_id: &str,
        session_id: &SessionId,
    ) -> Result<MemoryOperatorDiagnosticsProjection> {
        const RUN_RETENTION_LIMIT: u32 = 100;
        const CANDIDATE_RETENTION_LIMIT: u32 = 100;

        let (runs, runs_degraded_reason) = match self
            .deps
            .deposition
            .list_latest_memory_deposition_runs(workspace_id, RUN_RETENTION_LIMIT)
            .await
        {
            Ok(runs) => (runs, None),
            Err(_) => (Vec::new(), Some("deposition_runs_unavailable".to_owned())),
        };
        let (candidates, candidates_degraded_reason) = match self
            .deps
            .deposition
            .list_latest_memory_deposition_candidates(workspace_id, CANDIDATE_RETENTION_LIMIT)
            .await
        {
            Ok(candidates) => (candidates, None),
            Err(_) => (
                Vec::new(),
                Some("deposition_candidates_unavailable".to_owned()),
            ),
        };
        let importance_records = self
            .deps
            .deposition
            .list_latest_memory_importance_records(workspace_id, CANDIDATE_RETENTION_LIMIT)
            .await?;
        let latest_run = runs.first();
        let latest_candidate = candidates.first();
        let latest_importance = importance_records.first();
        let accepted_count = candidates
            .iter()
            .filter(|candidate| candidate.state == MemoryDepositionState::Accepted)
            .count() as u32;
        let importance_proposed_count = importance_records
            .iter()
            .filter(|record| record.review_state == MemoryImportanceReviewState::Proposed)
            .count() as u32;
        let importance_committed_count = importance_records
            .iter()
            .filter(|record| record.review_state == MemoryImportanceReviewState::Committed)
            .count() as u32;
        let importance_rejected_count = importance_records
            .iter()
            .filter(|record| record.review_state == MemoryImportanceReviewState::Rejected)
            .count() as u32;
        let hygiene = build_memory_deposition_hygiene_snapshot(
            &self.deps.deposition_policy,
            &runs,
            &candidates,
            RUN_RETENTION_LIMIT,
            CANDIDATE_RETENTION_LIMIT,
            accepted_count,
        )
        .with_degraded_reason(runs_degraded_reason.or(candidates_degraded_reason));
        let diagnostics_degraded_reason = hygiene.degraded_reason.clone();
        let journal_events = self.deps.journal.list(session_id).await?;
        let deposition = MemoryDepositionDiagnosticsSnapshot {
            policy_enabled: self.deps.deposition_policy.enabled,
            archivist_mode: self
                .deps
                .deposition_policy
                .archivist_mode
                .as_str()
                .to_owned(),
            archivist_trigger: self
                .deps
                .deposition_policy
                .archivist_trigger
                .as_str()
                .to_owned(),
            archivist_preset: self.deps.deposition_policy.preset.as_str().to_owned(),
            threshold_opt_in_effective: self.deps.deposition_policy.enabled
                && self.deps.deposition_policy.preset.allows_threshold()
                && self.deps.deposition_policy.thresholds.enabled,
            threshold_turn_count: self.deps.deposition_policy.thresholds.turn_count,
            threshold_tool_call_count: self.deps.deposition_policy.thresholds.tool_call_count,
            threshold_context_pressure_basis_points: self
                .deps
                .deposition_policy
                .thresholds
                .context_pressure_basis_points
                as u32,
            latest_threshold_outcome: latest_memory_archivist_threshold_outcome(&journal_events),
            latest_run_trigger: latest_run.as_ref().map(|run| run.trigger.clone()),
            latest_run_source_sequence_start: latest_run
                .as_ref()
                .and_then(|run| run.source_sequence_start),
            latest_run_source_sequence_end: latest_run
                .as_ref()
                .and_then(|run| run.source_sequence_end),
            proposed_count: latest_run.as_ref().map_or(0, |run| run.proposed_count),
            skipped_count: latest_run.as_ref().map_or(0, |run| run.skipped_count),
            accepted_count,
            degraded_count: latest_run.as_ref().map_or(0, |run| run.degraded_count),
            duplicate_count: latest_run.as_ref().map_or(0, |run| run.duplicate_count),
            latest_candidate_kind: latest_candidate
                .map(|candidate| candidate.kind.as_str().to_owned()),
            latest_candidate_state: latest_candidate
                .map(|candidate| candidate.state.as_str().to_owned()),
            latest_skip_reason: latest_candidate
                .and_then(|candidate| candidate.skip_reason.as_ref())
                .map(|reason| reason.as_str().to_owned()),
            latest_degraded_reason: latest_candidate
                .and_then(|candidate| candidate.degraded_reason.as_ref())
                .map(|reason| reason.as_str().to_owned()),
            latest_confidence_label: latest_candidate
                .map(|candidate| candidate.confidence_label.clone()),
            accepted_write_count: accepted_count,
            accepted_write_sanitization_posture: if accepted_count == 0 {
                "none".to_owned()
            } else {
                "sanitized_metadata_only".to_owned()
            },
            confidence_vs_recall_score_note:
                "deposition confidence and recall score are separate signals".to_owned(),
            importance_proposed_count,
            importance_committed_count,
            importance_rejected_count,
            latest_importance_tag: latest_importance.map(|record| record.tag.as_str().to_owned()),
            latest_importance_review_state: latest_importance
                .map(|record| record.review_state.as_str().to_owned()),
            latest_importance_source: latest_importance
                .map(|record| record.source.as_str().to_owned()),
            hygiene,
            diagnostics_degraded_reason,
        };

        let recall_tool = journal_events
            .into_iter()
            .rev()
            .filter(|event| event.event_kind == RuntimeEventKind::ToolCallCompleted)
            .find_map(|event| {
                let payload = serde_json::from_str::<zen_agent_domain::ToolCallCompletedPayload>(
                    &event.payload_json,
                )
                .ok()?;
                if payload.tool_name != "memory.recall_on_demand" {
                    return None;
                }
                project_recall_tool_diagnostics(&payload.output_json)
            });

        Ok(MemoryOperatorDiagnosticsProjection {
            deposition,
            recall_tool,
        })
    }

    async fn inspect_memory_evidence_diagnostics(
        &self,
        workspace_id: String,
        scope: MemoryEvidenceRetrievalScope,
        goal_id: Option<String>,
        session_id: Option<SessionId>,
    ) -> Result<MemoryEvidenceDiagnosticsProjection> {
        let chunks = self
            .deps
            .evidence
            .list_memory_evidence(MemoryEvidenceQuery {
                workspace_id,
                scope,
                goal_id,
                session_id,
                include_lifecycle_states: None,
                include_review_states: None,
                limit: u32::MAX,
            })
            .await?;
        let latest = chunks.first();
        let pending_review_count = chunks
            .iter()
            .filter(|chunk| {
                chunk.review_state == zen_agent_domain::MemoryEvidenceReviewState::PendingReview
            })
            .count() as u32;
        let degraded_reason = latest.and_then(|chunk| {
            if chunk.lifecycle_state != zen_agent_domain::MemoryEvidenceLifecycleState::Admitted {
                return Some(format!(
                    "latest_chunk_not_admitted lifecycle={}",
                    chunk.lifecycle_state.as_str()
                ));
            }
            if chunk.review_state != zen_agent_domain::MemoryEvidenceReviewState::Accepted {
                return Some(format!(
                    "latest_chunk_requires_review review_state={}",
                    chunk.review_state.as_str()
                ));
            }
            None
        });

        Ok(MemoryEvidenceDiagnosticsProjection {
            chunk_count: chunks.len() as u32,
            pending_review_count,
            latest_chunk_id: latest.map(|chunk| chunk.chunk_id.0.clone()),
            latest_source_kind: latest
                .map(|chunk| chunk.provenance.source_kind.as_str().to_owned()),
            latest_lifecycle_state: latest.map(|chunk| chunk.lifecycle_state.as_str().to_owned()),
            degraded_reason,
        })
    }

    async fn inspect_session_memory_prompt_diagnostics(
        &self,
        session: &SessionRecord,
        active_goal_id: Option<StewardshipGoalId>,
        limit: usize,
    ) -> Result<SessionMemoryPromptDiagnosticsInput> {
        let mut chunks = Vec::new();
        if let Some(goal_id) = active_goal_id {
            self.append_prompt_memory_evidence_query_results(
                &mut chunks,
                MemoryEvidenceQuery {
                    workspace_id: session.workspace_id.clone(),
                    scope: MemoryEvidenceRetrievalScope::Goal,
                    goal_id: Some(goal_id.0.to_string()),
                    session_id: None,
                    include_lifecycle_states: None,
                    include_review_states: None,
                    limit: limit as u32,
                },
                limit,
            )
            .await?;
            if chunks.len() < limit {
                let remaining = limit - chunks.len();
                self.append_prompt_memory_evidence_query_results(
                    &mut chunks,
                    MemoryEvidenceQuery {
                        workspace_id: session.workspace_id.clone(),
                        scope: MemoryEvidenceRetrievalScope::Session,
                        goal_id: None,
                        session_id: Some(session.session_id.clone()),
                        include_lifecycle_states: None,
                        include_review_states: None,
                        limit: remaining as u32,
                    },
                    limit,
                )
                .await?;
            }
            if chunks.len() < limit {
                let remaining = limit - chunks.len();
                self.append_prompt_memory_evidence_query_results(
                    &mut chunks,
                    MemoryEvidenceQuery {
                        workspace_id: session.workspace_id.clone(),
                        scope: MemoryEvidenceRetrievalScope::Workspace,
                        goal_id: None,
                        session_id: None,
                        include_lifecycle_states: None,
                        include_review_states: None,
                        limit: remaining as u32,
                    },
                    limit,
                )
                .await?;
            }
        } else {
            self.append_prompt_memory_evidence_query_results(
                &mut chunks,
                MemoryEvidenceQuery {
                    workspace_id: session.workspace_id.clone(),
                    scope: MemoryEvidenceRetrievalScope::Session,
                    goal_id: None,
                    session_id: Some(session.session_id.clone()),
                    include_lifecycle_states: None,
                    include_review_states: None,
                    limit: limit as u32,
                },
                limit,
            )
            .await?;
        }

        Ok(SessionMemoryPromptDiagnosticsInput {
            prompt_summary_count: chunks
                .iter()
                .filter(|chunk| chunk.is_prompt_eligible())
                .take(limit)
                .count() as u32,
        })
    }

    async fn inspect_memory_quality(&self, workspace_id: &str) -> Result<MemoryQualitySnapshot> {
        self.inspect_memory_quality(workspace_id).await
    }
}

fn project_recall_tool_diagnostics(output: &str) -> Option<MemoryRecallToolDiagnosticsSnapshot> {
    if let Ok(projection) = serde_json::from_str::<MemoryOnDemandRecallProjection>(output) {
        return Some(MemoryRecallToolDiagnosticsSnapshot {
            state: projection.state,
            reason: projection.reason,
            citation_count: projection.citations.len() as u32,
            summary: projection.summary,
            rendered_chars: projection.rendered_chars,
            diagnostics_degraded_reason: None,
            adapter_path: projection.adapter_path,
            candidate_count: projection.candidate_count,
            scored_count: projection.scored_count,
            post_min_score_count: projection.post_min_score_count,
            selected_count: projection.selected_count,
            zero_match_bucket: projection.zero_match_bucket,
            degraded_reason: projection.degraded_reason,
            top_result_breakdown: projection.top_result_breakdown,
        });
    }
    // Model excerpts remain source data. Only fixed vocabulary and counters
    // may enter operator diagnostics; never copy entry text into a summary.
    let value: serde_json::Value = serde_json::from_str(output).ok()?;
    let state = value["state"].as_str()?;
    let reason = value["reason"].as_str()?;
    if value["content_trust"] != "untrusted_recalled_data"
        || !matches!(state, "ok" | "skipped")
        || !matches!(reason, "matched" | "budget_exhausted" | "no_match")
    {
        return None;
    }
    let count = |key: &str| value[key].as_u64().and_then(|n| u32::try_from(n).ok());
    let selected = count("selected_count")?;
    if selected as usize != value["entries"].as_array()?.len()
        || selected as usize != value["citations"].as_array()?.len()
    {
        return None;
    }
    Some(MemoryRecallToolDiagnosticsSnapshot {
        state: state.into(),
        reason: reason.into(),
        citation_count: selected,
        summary: None,
        rendered_chars: usize::try_from(value["rendered_chars"].as_u64()?).ok()?,
        diagnostics_degraded_reason: None,
        adapter_path: "model_projection".into(),
        candidate_count: count("candidate_count")?,
        scored_count: count("scored_count")?,
        post_min_score_count: count("post_min_score_count")?,
        selected_count: selected,
        zero_match_bucket: None,
        degraded_reason: None,
        top_result_breakdown: None,
    })
}

fn latest_memory_archivist_threshold_outcome(events: &[RuntimeEventRecord]) -> Option<String> {
    events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::BackgroundJobCompleted {
            return None;
        }
        let payload =
            serde_json::from_str::<BackgroundJobCompletedPayload>(&event.payload_json).ok()?;
        let output = serde_json::from_str::<serde_json::Value>(&payload.output_json).ok()?;
        (output["status"].as_str() == Some("threshold_evaluated"))
            .then(|| output["outcome"].as_str().map(str::to_owned))
            .flatten()
    })
}

impl MemoryService {
    async fn append_prompt_memory_evidence_query_results(
        &self,
        chunks: &mut Vec<MemoryEvidenceChunk>,
        query: MemoryEvidenceQuery,
        limit: usize,
    ) -> Result<()> {
        for chunk in self.deps.evidence.list_memory_evidence(query).await? {
            if chunks
                .iter()
                .any(|existing| existing.chunk_id == chunk.chunk_id)
            {
                continue;
            }
            chunks.push(chunk);
            if chunks.len() >= limit {
                break;
            }
        }
        Ok(())
    }
}

fn build_memory_snapshot(memory: MemoryRecord) -> MemorySnapshot {
    MemorySnapshot {
        memory_id: memory.memory_id.0.to_string(),
        scope: memory.scope.as_str().to_owned(),
        workspace_id: memory.workspace_id,
        session_id: memory.session_id.map(|id| id.0.to_string()),
        source_task_id: memory.source_task_id.map(|id| id.0.to_string()),
        title: sanitize_memory_write_text(&memory.title),
        content: sanitize_memory_write_text(&memory.content),
    }
}

fn build_memory_evidence_snapshot(chunk: MemoryEvidenceChunk) -> MemoryEvidenceSnapshot {
    MemoryEvidenceSnapshot {
        chunk_id: chunk.chunk_id.0,
        workspace_id: chunk.workspace_id,
        normalized_content: sanitize_memory_write_text(&chunk.normalized_content),
        chunk_index: chunk.chunk_index,
        score: chunk.score,
        lifecycle_state: chunk.lifecycle_state.as_str().to_owned(),
        review_state: chunk.review_state.as_str().to_owned(),
        source_kind: chunk.provenance.source_kind.as_str().to_owned(),
        source_identity: chunk.provenance.source_identity,
        source_session_id: chunk
            .provenance
            .source_session_id
            .map(|id| id.0.to_string()),
        source_task_id: chunk.provenance.source_task_id.map(|id| id.0.to_string()),
        source_goal_id: chunk.provenance.source_goal_id,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct MemoryQualityStoreCounts {
    committed_memory_count: u32,
    committed_importance_tag_count: u32,
    deposition_proposed_count: u32,
    deposition_accepted_write_count: u32,
}

pub(crate) async fn fetch_workspace_memory_quality_snapshot(
    memories: &dyn zen_agent_ports::MemoryStorePort,
    deposition: &dyn zen_agent_ports::MemoryDepositionStorePort,
    workspace_id: &str,
) -> Result<MemoryQualitySnapshot> {
    let now = OffsetDateTime::now_utc();
    let active_since = now - Duration::days(7);
    let archive_since = now - Duration::days(30);
    let rows = memories
        .list_memory_quality_recall_events(workspace_id, active_since, now, 10_000)
        .await?;
    let committed_memory_count = memories.count_committed_memories(workspace_id).await?;
    let committed_importance_tag_count = deposition
        .count_committed_memory_importance_tags(workspace_id)
        .await?;
    let deposition_counts = deposition
        .count_deposition_candidates_by_state(workspace_id, archive_since, now)
        .await?;
    build_memory_quality_snapshot_from_rows(
        workspace_id,
        now,
        rows,
        MemoryQualityStoreCounts {
            committed_memory_count,
            committed_importance_tag_count,
            deposition_proposed_count: deposition_counts
                .proposed_count
                .saturating_add(deposition_counts.accepted_write_count)
                .saturating_add(deposition_counts.rejected_count)
                .saturating_add(deposition_counts.skipped_count)
                .saturating_add(deposition_counts.degraded_count),
            deposition_accepted_write_count: deposition_counts.accepted_write_count,
        },
    )
}

fn build_memory_quality_snapshot_from_rows(
    workspace_id: &str,
    generated_at: OffsetDateTime,
    rows: Vec<MemoryQualityRecallEvent>,
    counts: MemoryQualityStoreCounts,
) -> Result<MemoryQualitySnapshot> {
    let mut metrics = MemoryQualityMetrics {
        turn_sample_count: rows.len() as u32,
        committed_memory_count: counts.committed_memory_count,
        committed_importance_tag_count: counts.committed_importance_tag_count,
        deposition_proposed_count: counts.deposition_proposed_count,
        deposition_accepted_write_count: counts.deposition_accepted_write_count,
        ..MemoryQualityMetrics::default()
    };

    for row in rows {
        if row.event_kind == "memory.recall_on_demand" || row.recall_state == "ok" {
            metrics.on_demand_recall_turn_count += 1;
        }
        match row.recall_state.as_str() {
            "ok" if row.degraded_reason.is_none() => metrics.recall_ok_count += 1,
            "skipped" => metrics.recall_skipped_count += 1,
            "degraded" => metrics.recall_degraded_count += 1,
            _ if row.degraded_reason.is_some() => metrics.recall_degraded_count += 1,
            _ => {}
        }
        match row.zero_match_bucket.as_deref() {
            Some("store_empty") => metrics.zero_match_store_empty_count += 1,
            Some("no_terms") => metrics.zero_match_no_terms_count += 1,
            Some("below_min_score") => metrics.zero_match_below_min_score_count += 1,
            Some("budget_exhausted") => metrics.zero_match_budget_exhausted_count += 1,
            _ => {}
        }
        match row.adapter_path.as_deref() {
            Some("fts") => metrics.fts_count += 1,
            Some("keyword_fallback") => metrics.keyword_fallback_count += 1,
            _ => {}
        }
        if row.selected_count == 0 && row.zero_match_bucket.as_deref() != Some("store_empty") {
            metrics.paraphrase_proxy_miss_count += 1;
        }
        metrics.selected_memory_counts.push(row.selected_count);
    }

    MemoryQualitySnapshot::new(workspace_id.to_owned(), 7, 30, generated_at, metrics)
}

fn classify_memory_error_category(message: &str) -> MemoryFailureCategory {
    let lower = message.to_ascii_lowercase();
    if lower.contains("sqlite") || lower.contains("database") || lower.contains("sql") {
        MemoryFailureCategory::Store
    } else if lower.contains("validation") || lower.contains("invalid") || lower.contains("must ") {
        MemoryFailureCategory::Validation
    } else if lower.contains("io") || lower.contains("path") || lower.contains("file") {
        MemoryFailureCategory::Io
    } else {
        MemoryFailureCategory::Unknown
    }
}

fn latest_context_payload(events: &[RuntimeEventRecord]) -> Option<ContextSignalEmittedPayload> {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ContextSignalEmitted)
        .and_then(|event| {
            serde_json::from_str::<ContextSignalEmittedPayload>(&event.payload_json).ok()
        })
}

fn normalize_deposition_match_text(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || ch.is_ascii_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

#[async_trait::async_trait]
impl LearningMemoryEvidenceRecorder for MemoryService {
    async fn record_learning_memory_evidence(
        &self,
        workspace_id: &str,
        source_text: &str,
        source_kind: MemoryEvidenceSourceKind,
        source_identity: String,
        source_session_id: Option<SessionId>,
        source_task_id: Option<TaskId>,
        source_goal_id: Option<String>,
        score: u8,
    ) -> Result<()> {
        self.ingest_memory_evidence_from_source(
            workspace_id,
            source_text,
            source_kind,
            source_identity,
            source_session_id,
            source_task_id,
            source_goal_id,
            None,
            None,
            None,
            score,
        )
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod quality_tests {
    use super::{
        build_hybrid_recall_gate_decision, build_memory_quality_snapshot_from_rows,
        HybridRecallGateInput, HybridRecallTriageEvidenceInput, MemoryQualityStoreCounts,
    };
    use anyhow::Result;
    use time::OffsetDateTime;
    use zen_agent_domain::ContextBudgetPolicy;
    use zen_agent_ports::MemoryQualityRecallEvent;

    fn recall_row(
        recall_state: &str,
        adapter_path: &str,
        selected_count: u32,
        zero_match_bucket: Option<&str>,
    ) -> MemoryQualityRecallEvent {
        MemoryQualityRecallEvent {
            workspace_id: "default".to_owned(),
            event_kind: "memory.recall_on_demand".to_owned(),
            recall_state: recall_state.to_owned(),
            adapter_path: Some(adapter_path.to_owned()),
            selected_count,
            zero_match_bucket: zero_match_bucket.map(str::to_owned),
            degraded_reason: None,
            recorded_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn memory_quality_metric_matrix_counts_rates_and_percentiles() -> Result<()> {
        let snapshot = build_memory_quality_snapshot_from_rows(
            "default",
            OffsetDateTime::UNIX_EPOCH,
            vec![
                recall_row("ok", "fts", 3, None),
                recall_row("skipped", "keyword_fallback", 0, Some("no_terms")),
                recall_row("skipped", "keyword_fallback", 0, Some("below_min_score")),
                recall_row("degraded", "fts", 1, Some("budget_exhausted")),
            ],
            MemoryQualityStoreCounts {
                committed_memory_count: 100,
                committed_importance_tag_count: 10,
                deposition_proposed_count: 5,
                deposition_accepted_write_count: 2,
            },
        )?;

        assert_eq!(snapshot.turn_sample_count, 4);
        assert_eq!(snapshot.recall_state_rate.skipped, 0.5);
        assert_eq!(snapshot.adapter_path_rate.keyword_fallback, 0.5);
        assert_eq!(snapshot.zero_match_bucket_rate.no_terms, 0.25);
        assert_eq!(snapshot.importance_coverage_rate, 0.10);
        assert_eq!(snapshot.deposition_accept_rate, 0.40);
        assert!(snapshot.paraphrase_miss_proxy_rate > 0.0);
        Ok(())
    }

    #[test]
    fn hybrid_recall_gate_requires_policy_candidate_ready_and_triage() -> Result<()> {
        let candidate_ready = crate::memory_quality_snapshot_for_readiness_test(
            60, 100, 0.20, 0.25, 0.20, 0.20, 1,
        )?;
        let insufficient = crate::memory_quality_snapshot_for_readiness_test(
            49, 100, 0.20, 0.25, 0.20, 0.20, 1,
        )?;
        let observe = crate::memory_quality_snapshot_for_readiness_test(
            60, 100, 0.20, 0.25, 0.05, 0.05, 1,
        )?;
        let triage = HybridRecallTriageEvidenceInput {
            workspace_id: "default".to_owned(),
            readiness_snapshot_ref: Some("memory-quality:default:epoch".to_owned()),
            enabled_at_unix_secs: 1,
            enabled_by: "operator:test".to_owned(),
            rollback_contact: "ops@example.test".to_owned(),
            note: Some("candidate checked".to_owned()),
        };

        let disabled = build_hybrid_recall_gate_decision(HybridRecallGateInput {
            policy: ContextBudgetPolicy::legacy_default(),
            memory_quality: candidate_ready.clone(),
            triage_evidence: Some(triage.clone()),
            privacy_allowed: true,
            vector_index_available: true,
        });
        assert!(!disabled.allowed);
        assert_eq!(disabled.readiness_state, "candidate_ready");
        assert_eq!(disabled.policy_state, "disabled");
        assert_eq!(
            disabled.degraded_reason.expect("reason").as_str(),
            "vector_policy_disabled"
        );

        let mut enabled_policy = ContextBudgetPolicy::legacy_default();
        enabled_policy.hybrid_recall_enabled = true;
        let insufficient_decision = build_hybrid_recall_gate_decision(HybridRecallGateInput {
            policy: enabled_policy.clone(),
            memory_quality: insufficient,
            triage_evidence: Some(triage.clone()),
            privacy_allowed: true,
            vector_index_available: true,
        });
        assert!(!insufficient_decision.allowed);
        assert_eq!(insufficient_decision.readiness_state, "insufficient");
        assert_eq!(
            insufficient_decision
                .degraded_reason
                .expect("reason")
                .as_str(),
            "vector_readiness_not_met"
        );

        let observe_decision = build_hybrid_recall_gate_decision(HybridRecallGateInput {
            policy: enabled_policy.clone(),
            memory_quality: observe,
            triage_evidence: Some(triage.clone()),
            privacy_allowed: true,
            vector_index_available: true,
        });
        assert!(!observe_decision.allowed);
        assert_eq!(observe_decision.readiness_state, "observe");
        assert_eq!(
            observe_decision.degraded_reason.expect("reason").as_str(),
            "vector_readiness_not_met"
        );

        let missing_triage = build_hybrid_recall_gate_decision(HybridRecallGateInput {
            policy: enabled_policy.clone(),
            memory_quality: candidate_ready.clone(),
            triage_evidence: None,
            privacy_allowed: true,
            vector_index_available: true,
        });
        assert!(!missing_triage.allowed);
        assert_eq!(
            missing_triage.degraded_reason.expect("reason").as_str(),
            "vector_triage_missing"
        );

        let allowed = build_hybrid_recall_gate_decision(HybridRecallGateInput {
            policy: enabled_policy,
            memory_quality: candidate_ready,
            triage_evidence: Some(triage),
            privacy_allowed: true,
            vector_index_available: true,
        });
        assert!(allowed.allowed);
        assert_eq!(allowed.policy_state, "enabled");
        assert_eq!(allowed.readiness_state, "candidate_ready");
        assert_eq!(
            allowed.evidence_ref.as_deref(),
            Some("memory-quality:default:epoch")
        );
        assert!(allowed.degraded_reason.is_none());

        let rendered = serde_json::to_string(&allowed)?;
        assert!(!rendered.contains("raw prompt"));
        assert!(!rendered.contains("raw memory"));
        assert!(!rendered.contains("sk-live-secret"));
        Ok(())
    }
}
