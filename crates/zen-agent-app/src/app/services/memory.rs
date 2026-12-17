use std::sync::{Arc, Mutex};

mod deposition;
mod diagnostics;
mod importance;
mod recall;

#[cfg(test)]
#[path = "memory_finalization_tests.rs"]
mod finalization_tests;

use anyhow::{anyhow, Result};
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    BackgroundJobId, BackgroundJobLifecycleState, BackgroundJobRecord, ContextSignalEmittedPayload,
    MemoryAuthorityLevel, MemoryDepositionPolicy, MemoryEvidenceChunk, MemoryEvidenceQuery, MemoryEvidenceRetrievalScope,
    MemoryEvidenceSourceKind, MemoryFailureCategory, MemoryQualitySnapshot, MemoryRecord,
    MemoryRuntimeState, RuntimeEventKind, RuntimeEventRecord, SessionId, SessionRecord,
    StewardshipGoalId, TaskId,
};
use zen_agent_ports::{
    BackgroundJobStorePort, LearningIntentStorePort, MemoryDepositionStorePort,
    MemoryEvidenceStorePort, MemoryStorePort,
};

use crate::{
    app::contracts::{
        LearningMemoryEvidenceRecorder, MemoryDiagnosticsReader,
        MemoryEvidenceDiagnosticsProjection, MemoryGoalLinkRecorder, MemoryGoalReader,
        MemoryRecallToolRuntime, MemorySessionReader, RuntimeEventJournal,
        SessionMemoryPromptDiagnosticsInput,
    },
    memory::{
        diagnostics::MemoryOperatorDiagnosticsProjection,
        snapshot::{MemoryEvidenceSnapshot, MemorySnapshot},
        workflow::{
            evidence_ingestion::build_memory_evidence_ingest_batch,
            on_demand_recall::{MemoryOnDemandRecallInput, MemoryOnDemandRecallProjection},
            write::{admit_memory_record_write, sanitize_memory_write_text},
        },
    },
    session::workflow::prompt_execution::PromptExecutionWorkflow,
    stewardship::snapshot::GoalMemoryLinkSnapshot,
};

pub(crate) use diagnostics::fetch_workspace_memory_quality_snapshot;
pub use recall::{
    build_hybrid_recall_gate_decision, HybridRecallGateDecision, HybridRecallGateInput,
    HybridRecallTriageEvidenceInput,
};

#[cfg(test)]
use diagnostics::{
    build_memory_quality_snapshot_from_rows, project_recall_tool_diagnostics,
    MemoryQualityStoreCounts,
};

const MEMORY_EVIDENCE_DERIVATION_JOB_SCHEMA_VERSION: &str =
    crate::maintenance::evidence_derivation::PAYLOAD_SCHEMA;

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

    pub(crate) async fn recall_memory_on_demand(
        &self,
        input: MemoryOnDemandRecallInput,
    ) -> Result<MemoryOnDemandRecallProjection> {
        <Self as MemoryRecallToolRuntime>::recall_memory_on_demand(self, input).await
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
        self.remember_workspace_memory_with_metadata(
            workspace_id,
            title,
            content,
            MemoryAuthorityLevel::AdvisoryPreference,
            None,
        )
        .await
    }

    pub(crate) async fn remember_workspace_memory_with_metadata(
        &self,
        workspace_id: String,
        title: String,
        content: String,
        authority_level: MemoryAuthorityLevel,
        external_scope: Option<String>,
    ) -> Result<MemorySnapshot> {
        let now = OffsetDateTime::now_utc();
        let mut record = MemoryRecord::new_workspace(workspace_id, title, content, now);
        record.authority_level = authority_level;
        record.external_scope = external_scope;
        let admission = admit_memory_record_write(record);
        let stored = self.deps.memories.create_memory(admission.record).await?;
        Ok(build_memory_snapshot(stored))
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
impl MemoryDiagnosticsReader for MemoryService {
    async fn inspect_memory_operator_diagnostics(
        &self,
        workspace_id: &str,
        session_id: &SessionId,
    ) -> Result<MemoryOperatorDiagnosticsProjection> {
        self.inspect_memory_operator_diagnostics_impl(workspace_id, session_id)
            .await
    }

    async fn inspect_memory_evidence_diagnostics(
        &self,
        workspace_id: String,
        scope: MemoryEvidenceRetrievalScope,
        goal_id: Option<String>,
        session_id: Option<SessionId>,
    ) -> Result<MemoryEvidenceDiagnosticsProjection> {
        self.inspect_memory_evidence_diagnostics_impl(workspace_id, scope, goal_id, session_id)
            .await
    }

    async fn inspect_session_memory_prompt_diagnostics(
        &self,
        session: &SessionRecord,
        active_goal_id: Option<StewardshipGoalId>,
        limit: usize,
    ) -> Result<SessionMemoryPromptDiagnosticsInput> {
        self.inspect_session_memory_prompt_diagnostics_impl(session, active_goal_id, limit)
            .await
    }

    async fn inspect_memory_quality(&self, workspace_id: &str) -> Result<MemoryQualitySnapshot> {
        self.inspect_memory_quality(workspace_id).await
    }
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

fn build_memory_snapshot(memory: MemoryRecord) -> MemorySnapshot {
    MemorySnapshot {
        memory_id: memory.memory_id.0.to_string(),
        scope: memory.scope.as_str().to_owned(),
        authority_level: memory.authority_level.as_str().to_owned(),
        external_scope: memory.external_scope,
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

pub(self) fn normalize_deposition_match_text(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || ch.is_ascii_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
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
        let candidate_ready =
            crate::memory_quality_snapshot_for_readiness_test(60, 100, 0.20, 0.25, 0.20, 0.20, 1)?;
        let insufficient =
            crate::memory_quality_snapshot_for_readiness_test(49, 100, 0.20, 0.25, 0.20, 0.20, 1)?;
        let observe =
            crate::memory_quality_snapshot_for_readiness_test(60, 100, 0.20, 0.25, 0.05, 0.05, 1)?;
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
