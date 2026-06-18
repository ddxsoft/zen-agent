use std::sync::Arc;

use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ContextSignalEmittedPayload, MemoryEvidenceChunk, MemoryEvidenceQuery,
    MemoryEvidenceRetrievalScope, MemoryEvidenceSourceKind, MemoryFailureCategory, MemoryRecord,
    MemoryRuntimeState, RuntimeEventKind, RuntimeEventRecord, SessionId, SessionRecord,
    StewardshipGoalId, TaskId,
};
use zen_agent_ports::{MemoryEvidenceStorePort, MemoryStorePort};

use crate::{
    app::contracts::{
        LearningMemoryEvidenceRecorder, MemoryDiagnosticsReader,
        MemoryEvidenceDiagnosticsProjection, MemoryGoalLinkRecorder, MemoryGoalReader,
        MemorySessionReader, RuntimeEventJournal, SessionMemoryPromptDiagnosticsInput,
    },
    memory::{
        snapshot::{MemoryEvidenceSnapshot, MemorySnapshot},
        workflow::{
            evidence_ingestion::build_memory_evidence_ingest_batch,
            write::{admit_memory_record_write, sanitize_memory_write_text},
        },
    },
    session::workflow::prompt_execution::PromptExecutionWorkflow,
};

#[derive(Clone)]
pub(crate) struct MemoryServiceDeps {
    pub memories: Arc<dyn MemoryStorePort>,
    pub evidence: Arc<dyn MemoryEvidenceStorePort>,
    pub sessions: Arc<dyn MemorySessionReader>,
    pub goals: Arc<dyn MemoryGoalReader>,
    pub goal_links: Arc<dyn MemoryGoalLinkRecorder>,
    pub journal: Arc<dyn RuntimeEventJournal>,
}

#[derive(Clone)]
pub(crate) struct MemoryService {
    deps: MemoryServiceDeps,
}

impl MemoryService {
    pub(crate) fn new(deps: MemoryServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "memory"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.memories,
            &self.deps.evidence,
            &self.deps.sessions,
            &self.deps.goals,
            &self.deps.goal_links,
            &self.deps.journal,
        );
        6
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
        let stored = self.deps.memories.create_memory(admission.record).await?;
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
        let mut next_sequence_no = events.len() as i64 + 1;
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
                            .record_memory_evidence_chunk_link(goal_id.clone(), chunk_id)
                            .await;
                    }
                }
            }
        }
        Ok(receipt)
    }
}

#[async_trait::async_trait]
impl MemoryDiagnosticsReader for MemoryService {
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
        title: memory.title,
        content: memory.content,
    }
}

fn build_memory_evidence_snapshot(chunk: MemoryEvidenceChunk) -> MemoryEvidenceSnapshot {
    MemoryEvidenceSnapshot {
        chunk_id: chunk.chunk_id.0,
        workspace_id: chunk.workspace_id,
        normalized_content: chunk.normalized_content,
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
