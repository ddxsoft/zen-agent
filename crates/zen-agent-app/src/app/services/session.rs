use std::{future::Future, path::PathBuf, sync::Arc};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ContextGuardState, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId,
    SessionInterruptedPayload, SessionLifecycleState, SessionRecord, SessionResumedPayload,
    SessionSkillStateRestoredPayload,
};
use zen_agent_ports::{
    BackgroundJobStorePort, ContextGuardStorePort, ContextProjectionStorePort,
    LegacyApprovalHistoryReader, RuntimeEventStorePort, SessionStorePort, TaskStorePort,
};

use zen_agent_runtime_query::{build_session_snapshot, SessionQueries, SessionQueryPorts};

use crate::{
    app::{
        contracts::{
            ChannelControlSessionPort, ChannelSessionInterruptOutcome, ChannelSessionResolver,
            MemorySessionReader, RuntimeEventJournal, SessionDiagnosticsBaseInput,
            SessionDiagnosticsReader, SessionRuntimeReader, StewardshipSessionReader,
        },
        scoped_approval_handoff::ScopedApprovalHandoff,
    },
    build_bootstrap_workspace,
    memory::{
        diagnostics::{diagnostic_recall_citations, diagnostic_recall_text},
        workflow::retrieval::CapturedMessagesPort,
    },
    session::{
        api::{InterruptSessionResult, ResumeSessionResult, StartSessionInput},
        session_skill_state::SessionSkillStateService,
        snapshot::{
            RuntimeEventDeltaSnapshot, SessionRuntimeSnapshot, SessionTranscriptItemSnapshot,
            SessionTranscriptSnapshot,
        },
        workflow::{replay::project_transcript, resume_interrupt::build_interrupt_snapshot},
    },
};

#[derive(Clone)]
pub(crate) struct SessionServiceDeps {
    pub authorization_root: PathBuf,
    pub sessions: Arc<dyn SessionStorePort>,
    pub runtime_events: Arc<dyn RuntimeEventStorePort>,
    #[allow(dead_code)]
    pub context_projections: Arc<dyn ContextProjectionStorePort>,
    pub context_guard: Arc<dyn ContextGuardStorePort>,
    pub tasks: Arc<dyn TaskStorePort>,
    pub approvals: Arc<dyn LegacyApprovalHistoryReader>,
    pub scoped_approvals: Option<Arc<ScopedApprovalHandoff>>,
    pub background_jobs: Arc<dyn BackgroundJobStorePort>,
    pub session_skills: Arc<SessionSkillStateService>,
    /// Drains promoted managed-program handles when the session is interrupted.
    pub program_async_manager:
        Option<Arc<crate::app::program_async_manager::ProgramAsyncRunManager>>,
    /// Drains promoted background shell handles when the session is interrupted.
    pub shell_async_manager: Arc<crate::app::shell_async_manager::ShellAsyncRunManager>,
}

#[derive(Clone)]
pub(crate) struct SessionService {
    deps: SessionServiceDeps,
    queries: SessionQueries,
    team_store: Option<zen_agent_ports::TeamWorkspaceStoreBundle>,
    session_workspace: Option<Arc<crate::workspace::WorkspaceService>>,
}

#[async_trait]
impl ChannelControlSessionPort for SessionService {
    async fn interrupt_channel_session(
        &self,
        session_id: &SessionId,
    ) -> Result<ChannelSessionInterruptOutcome> {
        let before = self
            .deps
            .sessions
            .get_session(session_id)
            .await?
            .ok_or_else(|| anyhow!("session not found"))?;
        let changed = before.lifecycle_state != SessionLifecycleState::Interrupted;
        let interrupted = self.interrupt_session(session_id.0.to_string()).await?;
        Ok(ChannelSessionInterruptOutcome {
            lifecycle_state: interrupted.lifecycle_state,
            changed,
        })
    }
}

impl SessionService {
    pub(crate) fn with_session_workspace(
        mut self,
        workspace: Option<Arc<crate::workspace::WorkspaceService>>,
    ) -> Self {
        self.session_workspace = workspace;
        self
    }
    #[cfg(test)]
    pub(crate) fn shell_async_manager_for_test(
        &self,
    ) -> Arc<crate::app::shell_async_manager::ShellAsyncRunManager> {
        self.deps.shell_async_manager.clone()
    }
    pub(crate) fn with_team_identity_store(
        mut self,
        store: Option<zen_agent_ports::TeamWorkspaceStoreBundle>,
    ) -> Self {
        self.team_store = store;
        self
    }

    pub(crate) fn new(deps: SessionServiceDeps) -> Self {
        let queries = SessionQueries::new(SessionQueryPorts {
            sessions: deps.sessions.clone(),
            runtime_events: deps.runtime_events.clone(),
            tasks: deps.tasks.clone(),
            approvals: deps.approvals.clone(),
            scoped_approvals: deps
                .scoped_approvals
                .as_deref()
                .map(ScopedApprovalHandoff::authority_handle),
            background_jobs: deps.background_jobs.clone(),
        });
        Self {
            deps,
            queries,
            team_store: None,
            session_workspace: None,
        }
    }

    pub(crate) fn queries(&self) -> &SessionQueries {
        &self.queries
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "session"
    }

    pub(crate) async fn start_session(&self) -> Result<SessionRuntimeSnapshot> {
        self.start_session_with_input(StartSessionInput::default())
            .await
    }

    pub(crate) async fn start_session_with_input(
        &self,
        input: StartSessionInput,
    ) -> Result<SessionRuntimeSnapshot> {
        let session = self.create_record_with_input(input).await?;
        let events = self
            .deps
            .runtime_events
            .list_session_events(&session.session_id)
            .await?;
        Ok(build_session_snapshot(&session, &events, None, None, None))
    }

    pub(crate) async fn create_record(&self) -> Result<SessionRecord> {
        self.create_record_with_input(StartSessionInput::default())
            .await
    }

    async fn create_record_with_input(&self, input: StartSessionInput) -> Result<SessionRecord> {
        let working_directory = self.resolve_working_directory(input)?;
        let now = OffsetDateTime::now_utc();
        let session = self
            .deps
            .sessions
            .create_session(SessionRecord {
                owner_id: zen_agent_domain::UserId::local_single_user(),
                project_id: None,
                repository_binding_id: None,
                repository_binding_version: None,
                base_sha: None,
                head_branch: None,
                session_id: SessionId(Uuid::new_v4()),
                workspace_id: build_bootstrap_workspace().0,
                authorization_root: self.deps.authorization_root.clone(),
                working_directory,
                lifecycle_state: SessionLifecycleState::Idle,
                created_at: now,
                updated_at: now,
            })
            .await?;
        self.deps
            .runtime_events
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: 1,
                event_kind: RuntimeEventKind::SessionStarted,
                payload_json: json!({
                    "session_id": session.session_id.0.to_string(),
                })
                .to_string(),
                recorded_at: now,
            })
            .await?;
        Ok(session)
    }

    fn resolve_working_directory(&self, input: StartSessionInput) -> Result<PathBuf> {
        let Some(requested) = input.requested_working_directory else {
            return Ok(self.deps.authorization_root.clone());
        };
        if !requested.is_absolute() {
            return Err(anyhow!("session.working_directory.must_be_absolute"));
        }
        let metadata = match std::fs::metadata(&requested) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(anyhow!("session.working_directory.not_found"));
            }
            Err(_) => {
                return Err(anyhow!("session.working_directory.canonicalization_failed"));
            }
        };
        if !metadata.is_dir() {
            return Err(anyhow!("session.working_directory.not_directory"));
        }
        let working_directory = std::fs::canonicalize(requested)
            .map_err(|_| anyhow!("session.working_directory.canonicalization_failed"))?;
        if !working_directory.starts_with(&self.deps.authorization_root) {
            return Err(anyhow!(
                "session.working_directory.outside_authorization_root"
            ));
        }
        Ok(working_directory)
    }

    pub(crate) async fn submit_prompt_and_capture_messages<F, M>(
        &self,
        submit: F,
        chat_model: &M,
        expected_user_prompt: Option<&str>,
    ) -> Result<Vec<zen_agent_domain::ModelMessage>>
    where
        F: Future<Output = Result<crate::session::api::SubmitPromptResult>>,
        M: CapturedMessagesPort + ?Sized,
    {
        use std::time::Duration;
        use tokio::time::{sleep, timeout};
        use zen_agent_domain::{AssistantTurnCompletedPayload, ModelMessageRole};

        let ack = submit.await?;
        timeout(Duration::from_secs(10), async {
            loop {
                let events = self
                    .list_runtime_events_after(ack.session_id.clone(), 0)
                    .await?;
                if events.iter().any(|event| {
                    event.event_kind == "AssistantTurnCompleted"
                        && serde_json::from_str::<AssistantTurnCompletedPayload>(
                            &event.payload_json,
                        )
                        .map(|payload| payload.turn_id == ack.turn_id)
                        .unwrap_or(false)
                }) {
                    break;
                }
                sleep(Duration::from_millis(20)).await;
            }
            Ok::<(), anyhow::Error>(())
        })
        .await
        .map_err(|_| anyhow!("timeout waiting for prompt model capture"))??;

        if let Some(expected_prompt) = expected_user_prompt {
            timeout(Duration::from_secs(10), async {
                loop {
                    let messages = chat_model.captured_messages();
                    if messages.iter().any(|message| {
                        message.role == ModelMessageRole::User
                            && message.content.contains(expected_prompt)
                    }) {
                        break;
                    }
                    sleep(Duration::from_millis(20)).await;
                }
                Ok::<(), anyhow::Error>(())
            })
            .await
            .map_err(|_| anyhow!("timeout waiting for captured user prompt"))??;
        }

        Ok(chat_model.captured_messages())
    }

    pub(crate) fn captured_messages_for_test<M>(
        &self,
        chat_model: &M,
    ) -> Vec<zen_agent_domain::ModelMessage>
    where
        M: CapturedMessagesPort + ?Sized,
    {
        chat_model.captured_messages()
    }

    pub(crate) fn captured_requests_for_test<M>(
        &self,
        chat_model: &M,
    ) -> Vec<zen_agent_domain::ChatCompletionRequest>
    where
        M: CapturedMessagesPort + ?Sized,
    {
        chat_model.captured_requests()
    }

    pub(crate) async fn get_record(&self, session_id: &SessionId) -> Result<Option<SessionRecord>> {
        self.deps.sessions.get_session(session_id).await
    }

    pub(crate) async fn local_context_attempt(
        &self,
        session_id: &SessionId,
        ingress: &crate::session::api::TrustedIngressContext,
    ) -> Result<Option<Option<zen_agent_domain::ContextAttemptView>>> {
        if !ingress.is_local_workbench()
            || self.team_store.is_some()
            || self.session_workspace.is_some()
        {
            return Ok(None);
        }
        self.deps
            .runtime_events
            .latest_local_context_attempt(session_id, &build_bootstrap_workspace().0)
            .await
    }

    pub(crate) async fn local_readiness_record(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<SessionRecord>> {
        if !self.local_memory_profile_enabled() {
            return Ok(None);
        }
        let record = self
            .deps
            .sessions
            .get_local_session_for_readiness(session_id)
            .await?;
        Ok(record.filter(|session| {
            session.session_id == *session_id
                && session.owner_id == zen_agent_domain::UserId::local_single_user()
                && session.project_id.is_none()
        }))
    }

    async fn public_session_record(&self, session_id: &SessionId) -> Result<SessionRecord> {
        anyhow::ensure!(
            !self
                .deps
                .sessions
                .is_internal_subagent_session(session_id)
                .await?,
            "session not found"
        );
        self.deps
            .sessions
            .get_session(session_id)
            .await?
            .ok_or_else(|| anyhow!("session not found"))
    }

    pub(crate) async fn bind_ingress(
        &self,
        session_id: &SessionId,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> Result<crate::session::api::TrustedIngressContext> {
        anyhow::ensure!(
            !self
                .deps
                .sessions
                .is_internal_subagent_session(session_id)
                .await?,
            "session not found"
        );
        let session = self
            .deps
            .sessions
            .get_session(session_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("team.execution.denied"))?;
        if session.owner_id != zen_agent_domain::UserId::local_single_user() {
            let actor = ingress
                .actor()
                .ok_or_else(|| anyhow::anyhow!("team.execution.actor_required"))?;
            anyhow::ensure!(
                actor.on_behalf_of().is_none()
                    && self
                        .deps
                        .sessions
                        .get_session_for_owner(&actor.user_id(), session_id)
                        .await?
                        .is_some(),
                "team.execution.denied"
            );
        } else {
            anyhow::ensure!(ingress.actor().is_none(), "team.execution.denied");
        }
        let restriction = match ingress.origin() {
            Some(origin) if origin != zen_agent_domain::ExecutionOrigin::LocalInteractive => {
                self.deps
                    .sessions
                    .restrict_session_ingress(session_id, Some(origin))
                    .await?
            }
            Some(_) => {
                self.deps
                    .sessions
                    .session_authority_restriction(session_id)
                    .await?
            }
            None => {
                self.deps
                    .sessions
                    .restrict_session_ingress(session_id, None)
                    .await?
            }
        };
        Ok(ingress.with_session_restriction(restriction))
    }

    pub(crate) async fn interrupt_session(
        &self,
        session_id: String,
    ) -> Result<InterruptSessionResult> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let mut session = self.public_session_record(&session_id).await?;
        let mut events = self
            .deps
            .runtime_events
            .list_session_events(&session_id)
            .await?;
        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            // Re-attempt draining even on retry so live handles that outlived
            // an earlier bounded drain grace are still cancelled and cleaned up.
            self.drain_session_async_handles(&session).await;
            return Ok(build_interrupt_snapshot(&session, &events));
        }
        session.lifecycle_state = SessionLifecycleState::Interrupted;
        session.updated_at = OffsetDateTime::now_utc();
        let session = self.deps.sessions.update_session(session).await?;
        let event = self
            .deps
            .runtime_events
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: events
                    .iter()
                    .map(|event| event.sequence_no)
                    .max()
                    .unwrap_or(0)
                    + 1,
                event_kind: RuntimeEventKind::SessionInterrupted,
                payload_json: serde_json::to_string(&SessionInterruptedPayload {
                    reason: "operator request".to_owned(),
                })?,
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
        events.push(event);
        self.drain_session_async_handles(&session).await;
        Ok(build_interrupt_snapshot(&session, &events))
    }

    async fn drain_session_async_handles(&self, session: &SessionRecord) {
        // Session shutdown owns every background managed-program handle it
        // promoted: cancel and wait (bounded) for them so a client cannot leave
        // a detached child running past the session's lifetime. A drain failure
        // must not fail the interrupt itself.
        if let Some(manager) = self.deps.program_async_manager.as_ref() {
            let workspace_id = session.workspace_id.clone();
            let session_id = session.session_id.0.to_string();
            if let Err(error) = manager
                .drain_session_handles(&workspace_id, &session_id)
                .await
            {
                tracing::warn!(
                    session_id = %session_id,
                    error = %error,
                    "failed to drain managed program handles on session interrupt"
                );
            }
        }
        // Background shell handles promoted by `native.shell.run` belong to
        // this session as well: cancel and wait (bounded) for them so a client
        // cannot leave a detached shell running past the session's lifetime. A
        // drain failure must not fail the interrupt itself.
        let workspace_id = session.workspace_id.clone();
        let session_id = session.session_id.0.to_string();
        if let Err(error) = self
            .deps
            .shell_async_manager
            .drain_session_handles(&workspace_id, &session_id)
            .await
        {
            tracing::warn!(
                session_id = %session_id,
                error = %error,
                "failed to drain background shell handles on session interrupt"
            );
        }
    }

    pub(crate) async fn resume_session(&self, session_id: String) -> Result<ResumeSessionResult> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let mut session = self.public_session_record(&session_id).await?;
        let mut events = self
            .deps
            .runtime_events
            .list_session_events(&session_id)
            .await?;
        if session.lifecycle_state == SessionLifecycleState::Idle {
            return Ok(build_interrupt_snapshot(&session, &events));
        }
        session.lifecycle_state = SessionLifecycleState::Idle;
        session.updated_at = OffsetDateTime::now_utc();
        let session = self.deps.sessions.update_session(session).await?;
        let event = self
            .deps
            .runtime_events
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: events
                    .iter()
                    .map(|event| event.sequence_no)
                    .max()
                    .unwrap_or(0)
                    + 1,
                event_kind: RuntimeEventKind::SessionResumed,
                payload_json: serde_json::to_string(&SessionResumedPayload {
                    resumed_from: SessionLifecycleState::Interrupted.as_str().to_owned(),
                })?,
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
        events.push(event);
        if let Some(state) = self
            .deps
            .session_skills
            .read_persisted_state(&session.session_id)
            .await?
            .filter(|state| !state.active_attachments.is_empty())
        {
            let now = OffsetDateTime::now_utc();
            let restored = self
                .deps
                .runtime_events
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: session.session_id.clone(),
                    sequence_no: events
                        .iter()
                        .map(|event| event.sequence_no)
                        .max()
                        .unwrap_or(0)
                        + 1,
                    event_kind: RuntimeEventKind::SessionSkillStateRestored,
                    payload_json: serde_json::to_string(&SessionSkillStateRestoredPayload::new(
                        session.session_id.0.to_string(),
                        state.active_attachments.len() as u32,
                        state.revision,
                        now.unix_timestamp(),
                    )?)?,
                    recorded_at: now,
                })
                .await?;
            events.push(restored);
        }
        Ok(build_interrupt_snapshot(&session, &events))
    }

    pub(crate) async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> Result<SessionTranscriptSnapshot> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let session = self.public_session_record(&session_id).await?;
        let events = self
            .deps
            .runtime_events
            .list_session_events_by_kinds(
                &session_id,
                &[
                    "UserPromptSubmitted",
                    "AssistantTurnCompleted",
                    "AssistantTurnInterrupted",
                    "ToolCallCompleted",
                    "ToolCallFailed",
                ],
            )
            .await?;
        let summary = self
            .deps
            .runtime_events
            .summarize_session_events(&session_id)
            .await?;
        let items = project_transcript(&events)?
            .into_iter()
            .map(|item| {
                Ok(SessionTranscriptItemSnapshot {
                    sequence_no: item.sequence_no,
                    role: item.role.as_str().to_owned(),
                    text: item.text,
                    source_event_type: item.source_event_type,
                    recorded_at: item
                        .recorded_at
                        .format(&time::format_description::well_known::Rfc3339)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(SessionTranscriptSnapshot {
            session_id: session.session_id.0.to_string(),
            items,
            runtime_event_count: summary.event_count,
            last_event_type: summary.last_event_kind,
        })
    }

    pub(crate) async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.list_runtime_events_after_bounded(session_id, after_sequence_no, usize::MAX)
            .await
    }

    pub(crate) async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        self.public_session_record(&session_id).await?;
        self.deps
            .runtime_events
            .list_session_events_after_bounded(&session_id, after_sequence_no, limit.clamp(1, 512))
            .await?
            .into_iter()
            .map(|mut event| {
                crate::session::snapshot::strip_private_replay_data(
                    &event.event_kind,
                    &mut event.payload_json,
                )?;
                Ok(RuntimeEventDeltaSnapshot {
                    sequence_no: event.sequence_no,
                    event_kind: event.event_kind.as_str().to_owned(),
                    payload_json: event.payload_json,
                    recorded_at: event
                        .recorded_at
                        .format(&time::format_description::well_known::Rfc3339)?,
                })
            })
            .collect()
    }
}

// Diagnostics expose event metadata. Apply the same policy to every page,
// including echoes in answers, interrupted turns and tool outputs.
fn diagnostic_event_page(
    events: &[RuntimeEventRecord],
    after: i64,
    limit: usize,
) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
    use RuntimeEventKind::*;
    let mut page = Vec::new();
    for event in events
        .iter()
        .filter(|e| e.sequence_no > after)
        .take(limit.clamp(1, 512))
    {
        let mut payload_json = event.payload_json.clone();
        crate::session::snapshot::strip_private_replay_data(&event.event_kind, &mut payload_json)?;
        let hidden: &[&str] = match event.event_kind {
            UserPromptSubmitted => &["prompt_text"],
            AssistantDelta | AssistantThinkingDelta => &["delta_text"],
            AssistantTurnCompleted => &["assistant_text"],
            AssistantTurnInterrupted => &["partial_text"],
            ToolCallCompleted | BackgroundJobCompleted => &["output_json"],
            ApprovalRequired => &[
                "requested_action",
                "reason",
                "operator_explanation",
                "pattern_key",
                "risk_reason",
                "command",
                "path",
                "workspace_root",
                "cwd_relative",
            ],
            ApprovalResolved => &["note"],
            ApprovalRememberedDecisionApplied | ApprovalRememberedDecisionRejected => {
                &["pattern_key", "reason"]
            }
            ShellRunStarted => &["command_preview", "cwd_relative"],
            ShellRunProgress => &["line"],
            ProgramRunProgress => &["line_redacted"],
            _ => &[],
        };
        if !hidden.is_empty() || event.event_kind == ContextSignalEmitted {
            let mut payload: serde_json::Map<String, serde_json::Value> =
                serde_json::from_str(&payload_json)?;
            if event.event_kind == ContextSignalEmitted {
                // Older signals included the prompt terms in both the note
                // and summary. Project only the recall fields so unrelated
                // evidence and newer event fields survive inspection.
                for field in ["note", "memory_recall_summary"] {
                    if let Some(serde_json::Value::String(text)) = payload.get_mut(field) {
                        *text = diagnostic_recall_text(text);
                    }
                }
                if let Some(value) = payload.get_mut("memory_recall_citations") {
                    let citations: Vec<zen_agent_domain::MemoryRecallCitationPayload> =
                        serde_json::from_value(value.take()).unwrap_or_default();
                    *value = serde_json::to_value(diagnostic_recall_citations(&citations))?;
                }
            }
            for &field in hidden {
                if let Some(value) = payload.get_mut(field).filter(|v| !v.is_null()) {
                    *value = if field == "output_json" {
                        json!("{}")
                    } else {
                        json!("[redacted]")
                    };
                }
            }
            if event.event_kind == ToolCallCompleted {
                payload.remove("output_projection_json");
            }
            payload_json = serde_json::to_string(&payload)?;
        }
        page.push(RuntimeEventDeltaSnapshot {
            sequence_no: event.sequence_no,
            event_kind: event.event_kind.as_str().to_owned(),
            payload_json,
            recorded_at: event
                .recorded_at
                .format(&time::format_description::well_known::Rfc3339)?,
        });
    }
    Ok(page)
}

#[async_trait]
impl SessionDiagnosticsReader for SessionService {
    async fn read_session_diagnostics_base(
        &self,
        session_id: &str,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<SessionDiagnosticsBaseInput> {
        let session_id_value = SessionId(Uuid::parse_str(session_id)?);
        let session_record = self
            .local_readiness_record(&session_id_value)
            .await?
            .ok_or_else(|| anyhow!("session not found"))?;
        let session = self
            .queries
            .get_session(session_id.to_owned())
            .await?
            .ok_or_else(|| anyhow!("session not found"))?;
        let all_runtime_events = self
            .deps
            .runtime_events
            .list_session_events(&session_id_value)
            .await?;
        let latest_runtime_sequence_no = all_runtime_events
            .last()
            .map(|event| event.sequence_no)
            .unwrap_or(0);
        let runtime_events = diagnostic_event_page(&all_runtime_events, after_sequence_no, limit)?;

        Ok(SessionDiagnosticsBaseInput {
            session,
            session_record,
            all_runtime_events,
            runtime_events,
            latest_runtime_sequence_no,
        })
    }

    async fn read_session_runtime_events(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.deps
            .runtime_events
            .list_session_events(session_id)
            .await
    }

    async fn read_context_guard_state(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ContextGuardState>> {
        self.deps
            .context_guard
            .get_context_guard_state(session_id)
            .await
    }
}

#[async_trait]
impl RuntimeEventJournal for SessionService {
    async fn archivist_latest_sequence(&self, session_id: &SessionId) -> Result<i64> {
        Ok(self
            .deps
            .runtime_events
            .summarize_session_events(session_id)
            .await?
            .last_sequence_no
            .unwrap_or(0))
    }
    async fn archivist_metrics(
        &self,
        session_id: &SessionId,
        after: i64,
        through: i64,
    ) -> Result<zen_agent_domain::MemoryArchivistWindowMetrics> {
        self.deps
            .runtime_events
            .summarize_memory_archivist_window(session_id, after, through)
            .await
    }
    async fn archivist_page(
        &self,
        session_id: &SessionId,
        after: i64,
        through: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.deps
            .runtime_events
            .list_memory_archivist_events(session_id, after, through, limit)
            .await
    }
    async fn archivist_verdicts(
        &self,
        session_id: &SessionId,
        task_ids: &[String],
        through: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.deps
            .runtime_events
            .list_memory_archivist_verdicts(session_id, task_ids, through)
            .await
    }

    async fn append(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<RuntimeEventRecord> {
        let event = self
            .deps
            .runtime_events
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no: *next_sequence_no,
                event_kind,
                payload_json,
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
        // Store may reallocate when the caller's cursor is stale; keep local
        // next_sequence_no aligned to the persisted sequence.
        *next_sequence_no = event.sequence_no.saturating_add(1);
        Ok(event)
    }

    async fn list(&self, session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>> {
        self.deps
            .runtime_events
            .list_session_events(session_id)
            .await
    }
}

#[async_trait]
impl SessionRuntimeReader for SessionService {
    async fn get_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>> {
        self.deps.sessions.get_session(session_id).await
    }
}

#[async_trait]
impl MemorySessionReader for SessionService {
    fn local_memory_profile_enabled(&self) -> bool {
        self.team_store.is_none() && self.session_workspace.is_none()
    }
    async fn authorize_memory_session(
        &self,
        id: &SessionId,
        actor: Option<&zen_agent_domain::ActorContext>,
    ) -> Result<SessionRecord> {
        let session = self
            .deps
            .sessions
            .get_session(id)
            .await?
            .ok_or_else(|| anyhow!("team.retrieval.denied"))?;
        if session.owner_id == zen_agent_domain::UserId::local_single_user() {
            anyhow::ensure!(
                self.local_memory_profile_enabled() && actor.is_none(),
                "team.retrieval.denied"
            );
        } else {
            let actor = actor.ok_or_else(|| anyhow!("team.retrieval.denied"))?;
            anyhow::ensure!(
                actor.user_id() == session.owner_id && actor.on_behalf_of().is_none(),
                "team.retrieval.denied"
            );
            let store = self
                .team_store
                .as_ref()
                .ok_or_else(|| anyhow!("team.retrieval.denied"))?;
            anyhow::ensure!(
                store
                    .identities
                    .get_user(&actor.user_id())
                    .await?
                    .is_some_and(|u| u.enabled),
                "team.retrieval.denied"
            );
            let workspace = store
                .workspaces
                .get_workspace(
                    &actor.user_id(),
                    &zen_agent_domain::WorkspaceId(session.workspace_id.clone()),
                )
                .await?
                .ok_or_else(|| anyhow!("team.retrieval.denied"))?;
            anyhow::ensure!(
                workspace.owner_id == session.owner_id
                    && workspace.project_id == session.project_id
                    && !workspace.archived,
                "team.retrieval.denied"
            );
            if let Some(project) = session.project_id.as_ref() {
                anyhow::ensure!(
                    store
                        .identities
                        .get_project(project)
                        .await?
                        .is_some_and(|p| p.enabled)
                        && store
                            .identities
                            .project_role(project, &actor.user_id())
                            .await?
                            .is_some(),
                    "team.retrieval.denied"
                );
            }
        }
        Ok(session)
    }
    async fn get_memory_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>> {
        self.deps.sessions.get_session(session_id).await
    }
}

#[async_trait]
impl ChannelSessionResolver for SessionService {
    async fn resolve_channel_actor(
        &self,
        identity: &zen_agent_domain::ExternalIdentity,
    ) -> Result<zen_agent_domain::ActorContext> {
        let store = self
            .team_store
            .clone()
            .ok_or_else(|| anyhow!("team.channel.not_configured"))?;
        let user = crate::team_iam::TeamIdentityService::new(store.identities)
            .resolve_enabled(identity)
            .await?;
        Ok(zen_agent_domain::ActorContext::from_verified(
            &user,
            zen_agent_domain::ExecutionOrigin::Channel,
        ))
    }
    async fn create_channel_session_for_actor(
        &self,
        actor: &zen_agent_domain::ActorContext,
    ) -> Result<SessionRecord> {
        if let Some(workspace) = &self.session_workspace {
            let record = workspace.create_session(actor, None, None).await?;
            workspace
                .prepare_session(actor, &record.session_id, &[])
                .await?;
            return Ok(record);
        }
        let store = self
            .team_store
            .clone()
            .ok_or_else(|| anyhow!("team.channel.not_configured"))?;
        let workspace =
            crate::workspace::WorkspaceService::new(store, self.deps.authorization_root.clone())?;
        workspace.create_session(actor, None, None).await
    }

    async fn create_channel_session(&self) -> Result<SessionRecord> {
        self.create_record().await
    }

    async fn get_channel_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>> {
        self.deps.sessions.get_session(session_id).await
    }
}

#[async_trait]
impl StewardshipSessionReader for SessionService {
    async fn create_stewardship_session(&self) -> Result<SessionRecord> {
        self.create_record().await
    }

    async fn get_stewardship_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<SessionRecord>> {
        self.deps.sessions.get_session(session_id).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use anyhow::Result;
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_adapters::SqliteRuntimeStateStore;
    use zen_agent_domain::{
        RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId, SessionLifecycleState,
        SessionRecord,
    };
    use zen_agent_ports::{RuntimeEventStorePort, SessionStorePort};

    use super::{SessionService, SessionServiceDeps};

    use crate::{
        app::test_support::{FullHistorySpyMode, ProjectionReadSpyRuntimeEventStore},
        session::session_skill_state::SessionSkillStateService,
    };

    #[test]
    fn diagnostic_events_omit_private_resume_checkpoint() -> Result<()> {
        let event = RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: SessionId(Uuid::new_v4()),
            sequence_no: 17,
            event_kind: RuntimeEventKind::ModelCallCompleted,
            payload_json: serde_json::json!({
                "task_id": "fixture",
                "outcome": "TOOL_CALLS",
                "output_text_len": 0,
                "future_field": 23,
                "approval_resume": {"profile_id": "private-profile"}
            })
            .to_string(),
            recorded_at: OffsetDateTime::UNIX_EPOCH,
        };
        let page = super::diagnostic_event_page(std::slice::from_ref(&event), 16, 1)?;
        let payload: serde_json::Value = serde_json::from_str(&page[0].payload_json)?;
        assert_eq!(payload["future_field"], 23);
        assert_eq!(payload["outcome"], "TOOL_CALLS");
        assert!(payload.get("approval_resume").is_none());
        assert!(event.payload_json.contains("private-profile"));

        let knowledge = RuntimeEventRecord {
            event_kind: RuntimeEventKind::KnowledgeRetrievalCompleted,
            payload_json:
                serde_json::json!({"replay_sources": ["private-source"], "future_field": 23})
                    .to_string(),
            ..event
        };
        let page = super::diagnostic_event_page(std::slice::from_ref(&knowledge), 16, 1)?;
        let payload: serde_json::Value = serde_json::from_str(&page[0].payload_json)?;
        assert_eq!(payload, serde_json::json!({"future_field": 23}));
        assert!(knowledge.payload_json.contains("private-source"));
        Ok(())
    }

    #[test]
    fn recall_privacy_interruption_and_empty_results_across_pages() -> Result<()> {
        let session_id = SessionId(Uuid::new_v4());
        let event = |sequence_no, event_kind, payload: serde_json::Value| RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no,
            event_kind,
            payload_json: payload.to_string(),
            recorded_at: OffsetDateTime::UNIX_EPOCH,
        };
        let recall = |seq, task, output: &str| {
            event(
                seq,
                RuntimeEventKind::ToolCallCompleted,
                serde_json::json!({"task_id":task, "tool_call_id":"fixture", "tool_name":"memory.recall_on_demand",
                "outcome":"SUCCEEDED", "output_json":output}),
            )
        };
        let events = [
            recall(
                1,
                "a",
                r#"{"state":"ok","reason":"matched","entries":[{"excerpt":"private"}]}"#,
            ),
            event(
                2,
                RuntimeEventKind::AssistantTurnInterrupted,
                serde_json::json!({"task_id":"a","partial_text":"private"}),
            ),
            recall(
                3,
                "b",
                r#"{"state":"skipped","reason":"no_match","entries":[],"citations":[]}"#,
            ),
            event(
                4,
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::json!({"task_id":"b","assistant_text":"no results"}),
            ),
        ];
        let page = super::diagnostic_event_page(&events, 1, 3)?;
        assert_eq!(page.len(), 3);
        assert!(!page[0].payload_json.contains("private"));
        assert!(!page[1].payload_json.contains("no_match"));
        assert!(!page[2].payload_json.contains("no results"));
        assert!(page[2].payload_json.contains("[redacted]"));
        Ok(())
    }

    #[tokio::test]
    async fn list_sessions_uses_one_batch_call_per_runtime_projection() -> Result<()> {
        let mut database_path = std::env::temp_dir();
        database_path.push(format!(
            "zen-agent-session-list-batch-{}.sqlite3",
            Uuid::new_v4()
        ));
        let database_url = format!(
            "sqlite://{}",
            database_path.to_string_lossy().replace('\\', "/")
        );
        let store = SqliteRuntimeStateStore::connect(&database_url).await?;
        let now = OffsetDateTime::now_utc();
        for index in 0..2 {
            let session_id = SessionId(Uuid::new_v4());
            store
                .create_session(SessionRecord {
                    owner_id: zen_agent_domain::UserId::local_single_user(),
                    project_id: None,
                    repository_binding_id: None,
                    repository_binding_version: None,
                    base_sha: None,
                    head_branch: None,
                    session_id: session_id.clone(),
                    workspace_id: "default".to_owned(),
                    authorization_root: std::env::temp_dir(),
                    working_directory: std::env::temp_dir(),
                    lifecycle_state: SessionLifecycleState::Idle,
                    created_at: now,
                    updated_at: now,
                })
                .await?;
            store
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id,
                    sequence_no: 1,
                    event_kind: RuntimeEventKind::UserPromptSubmitted,
                    payload_json: format!(r#"{{"prompt_text":"prompt-{index}"}}"#),
                    recorded_at: now,
                })
                .await?;
        }

        let runtime_events =
            ProjectionReadSpyRuntimeEventStore::new(store.clone(), FullHistorySpyMode::Observing);
        let store = Arc::new(store);
        let service = SessionService::new(SessionServiceDeps {
            authorization_root: std::env::temp_dir(),
            sessions: store.clone(),
            runtime_events: Arc::new(runtime_events.clone()),
            context_projections: store.clone(),
            context_guard: store.clone(),
            tasks: store.clone(),
            approvals: Arc::new(zen_agent_adapters::SqliteLegacyApprovalHistory::from_store(
                &store,
            )),
            scoped_approvals: None,
            background_jobs: store.clone(),
            session_skills: Arc::new(SessionSkillStateService::new(store)),
            program_async_manager: None,
            shell_async_manager: Arc::new(
                crate::app::shell_async_manager::ShellAsyncRunManager::new(),
            ),
        });

        let listed = service.queries().list_sessions(10, None).await?;
        let reads = runtime_events.snapshot();

        assert_eq!(listed.items.len(), 2);
        assert_eq!(reads.batch_summary_reads, 1);
        assert_eq!(reads.first_event_reads, 1);
        assert_eq!(reads.summary_reads, 0);
        assert_eq!(reads.events_by_kind_reads, 0);
        Ok(())
    }

    #[tokio::test]
    async fn session_domain_eliminates_pure_read_pass_throughs_and_rejects_unknown_session(
    ) -> Result<()> {
        let app = crate::RuntimeTestBuilder::sqlite().build_app().await?;
        let missing = Uuid::new_v4().to_string();
        assert!(app.session().get_session(missing.clone()).await?.is_none());
        assert!(app.session().get_session_transcript(missing).await.is_err());
        assert!(app
            .session()
            .list_sessions(10, None)
            .await?
            .items
            .is_empty());

        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let accessors = std::fs::read_to_string(
            manifest_dir.join("src/app/composition/accessors_and_sessions.rs"),
        )
        .expect("read accessors_and_sessions.rs");
        for removed in [
            "async fn create_session_record(",
            "async fn get_session_record(",
            "async fn get_session(",
        ] {
            assert!(
                !accessors.contains(removed),
                "session pure pass-through must be removed from composition layer: {removed}"
            );
        }

        let delegates = std::fs::read_to_string(
            manifest_dir.join("src/app/runtime_architecture_session_delegates.rs"),
        )
        .expect("read runtime_architecture_session_delegates.rs");
        for removed in [
            "async fn get_session_transcript(",
            "async fn list_sessions(",
            "async fn list_runtime_events_after(",
            "async fn list_runtime_events_after_bounded(",
        ] {
            assert!(
                !delegates.contains(removed),
                "session read pass-through must be removed from session delegates: {removed}"
            );
        }
        Ok(())
    }
}
