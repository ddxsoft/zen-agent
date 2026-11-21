use std::{future::Future, path::PathBuf, sync::Arc};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ContextGuardState, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId,
    SessionInterruptedPayload, SessionLifecycleState, SessionRecord, SessionResumedPayload,
    SessionSkillStateRestoredPayload, UserPromptSubmittedPayload,
};
use zen_agent_ports::{
    BackgroundJobStorePort, ContextGuardStorePort, ContextProjectionStorePort,
    LegacyApprovalHistoryReader, RuntimeEventStorePort, SessionListQuery,
    SessionSkillStateStorePort, SessionStorePort, TaskStorePort,
};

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
    memory::workflow::retrieval::CapturedMessagesPort,
    session::{
        api::{InterruptSessionResult, ResumeSessionResult, StartSessionInput},
        list_title::format_session_list_title,
        snapshot::{
            build_session_snapshot, build_session_snapshot_from_summary, RuntimeEventDeltaSnapshot,
            SessionListItemSnapshot, SessionListSnapshot, SessionRuntimeSnapshot,
            SessionTranscriptItemSnapshot, SessionTranscriptSnapshot,
        },
        workflow::{replay::project_transcript, resume_interrupt::build_interrupt_snapshot},
    },
};

#[derive(Clone)]
pub(crate) struct SessionServiceDeps {
    pub authorization_root: PathBuf,
    pub sessions: Arc<dyn SessionStorePort>,
    pub runtime_events: Arc<dyn RuntimeEventStorePort>,
    pub context_projections: Arc<dyn ContextProjectionStorePort>,
    pub context_guard: Arc<dyn ContextGuardStorePort>,
    pub tasks: Arc<dyn TaskStorePort>,
    pub approvals: Arc<dyn LegacyApprovalHistoryReader>,
    pub scoped_approvals: Option<Arc<ScopedApprovalHandoff>>,
    pub background_jobs: Arc<dyn BackgroundJobStorePort>,
    pub session_skill_states: Arc<dyn SessionSkillStateStorePort>,
}

#[derive(Clone)]
pub(crate) struct SessionService {
    deps: SessionServiceDeps,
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
    pub(crate) fn with_team_identity_store(
        mut self,
        store: Option<zen_agent_ports::TeamWorkspaceStoreBundle>,
    ) -> Self {
        self.team_store = store;
        self
    }

    pub(crate) fn new(deps: SessionServiceDeps) -> Self {
        Self {
            deps,
            team_store: None,
            session_workspace: None,
        }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "session"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.sessions,
            &self.deps.runtime_events,
            &self.deps.context_projections,
            &self.deps.context_guard,
            &self.deps.tasks,
            &self.deps.approvals,
            &self.deps.background_jobs,
            &self.deps.session_skill_states,
        );
        7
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

    pub(crate) async fn bind_ingress(
        &self,
        session_id: &SessionId,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> Result<crate::session::api::TrustedIngressContext> {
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

    pub(crate) async fn get_session(
        &self,
        session_id: String,
    ) -> Result<Option<SessionRuntimeSnapshot>> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.deps.sessions.get_session(&session_id).await? else {
            return Ok(None);
        };
        let summary = self
            .deps
            .runtime_events
            .summarize_session_events(&session_id)
            .await?;
        let latest_task = self
            .deps
            .tasks
            .get_latest_task_for_session(&session_id)
            .await?;
        let latest_approval = self
            .deps
            .approvals
            .get_latest_approval_for_session(&session_id)
            .await?;
        let latest_background_job = self
            .deps
            .background_jobs
            .get_latest_background_job_for_session(&session_id)
            .await?;
        let mut snapshot = build_session_snapshot_from_summary(
            &session,
            &summary,
            latest_task.as_ref(),
            latest_approval.as_ref(),
            latest_background_job.as_ref(),
        );
        if let (Some(task), Some(scoped)) =
            (latest_task.as_ref(), self.deps.scoped_approvals.as_ref())
        {
            if let Some(approval) = scoped.latest_projection_for_task(&task.task_id).await? {
                snapshot.latest_approval_request_id = Some(approval.approval_request_id);
                snapshot.latest_approval_request_state = Some(approval.approval_state);
            }
        }
        Ok(Some(snapshot))
    }

    pub(crate) async fn interrupt_session(
        &self,
        session_id: String,
    ) -> Result<InterruptSessionResult> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(mut session) = self.deps.sessions.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let mut events = self
            .deps
            .runtime_events
            .list_session_events(&session_id)
            .await?;
        if session.lifecycle_state == SessionLifecycleState::Interrupted {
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
        Ok(build_interrupt_snapshot(&session, &events))
    }

    pub(crate) async fn resume_session(&self, session_id: String) -> Result<ResumeSessionResult> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(mut session) = self.deps.sessions.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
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
            .session_skill_states
            .get_session_skill_state(&session.session_id)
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
        let Some(session) = self.deps.sessions.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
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

    pub(crate) async fn list_sessions(
        &self,
        limit: usize,
        status_filter: Option<String>,
    ) -> Result<SessionListSnapshot> {
        let status_filter = status_filter
            .filter(|value| !value.trim().is_empty())
            .map(|value| parse_session_lifecycle_filter(&value))
            .transpose()?;
        let sessions = self
            .deps
            .sessions
            .list_sessions(SessionListQuery {
                limit,
                status_filter,
            })
            .await?;
        let session_ids = sessions
            .iter()
            .map(|session| session.session_id.clone())
            .collect::<Vec<_>>();
        let summaries = self
            .deps
            .runtime_events
            .summarize_sessions(&session_ids)
            .await?;
        let first_prompts = self
            .deps
            .runtime_events
            .first_session_events_by_kind(
                &session_ids,
                RuntimeEventKind::UserPromptSubmitted.as_str(),
            )
            .await?;
        let mut items = Vec::with_capacity(sessions.len());
        for session in sessions {
            let summary = summaries
                .get(&session.session_id)
                .cloned()
                .unwrap_or_default();
            let last_activity_at = summary
                .last_recorded_at
                .unwrap_or(session.updated_at)
                .format(&time::format_description::well_known::Rfc3339)?;
            let last_event_type = summary.last_event_kind.clone();
            let first_prompt = first_prompts
                .get(&session.session_id)
                .and_then(|event| {
                    serde_json::from_str::<UserPromptSubmittedPayload>(&event.payload_json).ok()
                })
                .map(|payload| payload.prompt_text);
            items.push(SessionListItemSnapshot {
                session_id: session.session_id.0.to_string(),
                lifecycle_state: session.lifecycle_state.as_str().to_owned(),
                workspace_id: session.workspace_id,
                authorization_root: session.authorization_root,
                working_directory: session.working_directory,
                runtime_event_count: summary.event_count,
                title_summary: format_session_list_title(
                    &session.session_id.0.to_string(),
                    first_prompt.as_deref(),
                ),
                last_event_type,
                last_activity_at,
            });
        }
        Ok(SessionListSnapshot { items })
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
        if self.deps.sessions.get_session(&session_id).await?.is_none() {
            return Err(anyhow!("session not found"));
        }
        self.deps
            .runtime_events
            .list_session_events_after_bounded(&session_id, after_sequence_no, limit.clamp(1, 512))
            .await?
            .into_iter()
            .map(|event| {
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

fn parse_session_lifecycle_filter(value: &str) -> Result<SessionLifecycleState> {
    match value.trim().to_ascii_uppercase().as_str() {
        "IDLE" => Ok(SessionLifecycleState::Idle),
        "INTERRUPTED" => Ok(SessionLifecycleState::Interrupted),
        other => Err(anyhow!("unsupported session status_filter: {other}")),
    }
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
        let session = self
            .get_session(session_id.to_owned())
            .await?
            .ok_or_else(|| anyhow!("session not found"))?;
        let session_record = self
            .deps
            .sessions
            .get_session(&session_id_value)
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
        let runtime_events = self
            .list_runtime_events_after_bounded(session_id.to_owned(), after_sequence_no, limit)
            .await?;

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
    use crate::app::test_support::{FullHistorySpyMode, ProjectionReadSpyRuntimeEventStore};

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
        let service = SessionService {
            team_store: None,
            session_workspace: None,
            deps: SessionServiceDeps {
                authorization_root: std::env::temp_dir(),
                sessions: Arc::new(store.clone()),
                runtime_events: Arc::new(runtime_events.clone()),
                context_projections: Arc::new(store.clone()),
                context_guard: Arc::new(store.clone()),
                tasks: Arc::new(store.clone()),
                approvals: Arc::new(zen_agent_adapters::SqliteLegacyApprovalHistory::from_store(
                    &store,
                )),
                scoped_approvals: None,
                background_jobs: Arc::new(store.clone()),
                session_skill_states: Arc::new(store),
            },
        };

        let listed = service.list_sessions(10, None).await?;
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
        assert!(app.session().list_sessions(10, None).await?.items.is_empty());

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
        let coordinator =
            std::fs::read_to_string(manifest_dir.join("src/app/coordinator.rs"))
                .expect("read coordinator.rs");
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
            assert!(
                !coordinator.contains(removed),
                "session read pass-through must be removed from coordinator: {removed}"
            );
        }
        Ok(())
    }
}
