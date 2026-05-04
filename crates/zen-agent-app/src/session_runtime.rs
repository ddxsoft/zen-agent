use anyhow::{anyhow, Result};
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, ChatCompletionRequest, RuntimeEventId, RuntimeEventKind,
    RuntimeEventRecord, SessionId, SessionInterruptedPayload, SessionLifecycleState, SessionRecord,
    SessionResumedPayload, UserPromptSubmittedPayload,
};
use zen_agent_ports::{ChatModelPort, RuntimeEventStorePort, SessionStorePort};

use crate::{
    build_bootstrap_workspace, prompt_assembly::assemble_turn_messages,
    transcript_projection::project_transcript,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRuntimeSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitPromptResult {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub assistant_text: String,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterruptSessionResult {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
}

pub type ResumeSessionResult = InterruptSessionResult;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTranscriptItemSnapshot {
    pub sequence_no: i64,
    pub role: String,
    pub text: String,
    pub source_event_type: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTranscriptSnapshot {
    pub session_id: String,
    pub items: Vec<SessionTranscriptItemSnapshot>,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeEventDeltaSnapshot {
    pub sequence_no: i64,
    pub event_kind: String,
    pub payload_json: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone)]
pub struct SessionRuntimeAppService<S, E, M> {
    session_store: S,
    runtime_event_store: E,
    chat_model: M,
}

impl<S, E, M> SessionRuntimeAppService<S, E, M> {
    pub fn new(session_store: S, runtime_event_store: E, chat_model: M) -> Self {
        Self {
            session_store,
            runtime_event_store,
            chat_model,
        }
    }
}

impl<S, E, M> SessionRuntimeAppService<S, E, M>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    M: ChatModelPort,
{
    pub async fn start_session(&self) -> Result<SessionRuntimeSnapshot> {
        let now = OffsetDateTime::now_utc();
        let session = SessionRecord {
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: build_bootstrap_workspace().0,
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        };

        let persisted = self.session_store.create_session(session).await?;
        let event = RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: persisted.session_id.clone(),
            sequence_no: 1,
            event_kind: RuntimeEventKind::SessionStarted,
            payload_json: json!({
                "session_id": persisted.session_id.0.to_string(),
            })
            .to_string(),
            recorded_at: now,
        };
        let event = self.runtime_event_store.append_event(event).await?;

        Ok(build_snapshot(&persisted, &[event]))
    }

    pub async fn get_session(&self, session_id: String) -> Result<Option<SessionRuntimeSnapshot>> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.session_store.get_session(&session_id).await? else {
            return Ok(None);
        };
        let events = self
            .runtime_event_store
            .list_session_events(&session_id)
            .await?;
        Ok(Some(build_snapshot(&session, &events)))
    }

    pub async fn submit_prompt(
        &self,
        session_id: String,
        prompt_text: String,
    ) -> Result<SubmitPromptResult> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.session_store.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Err(anyhow!("session interrupted"));
        }
        let prior_events = self
            .runtime_event_store
            .list_session_events(&session_id)
            .await?;

        let now = OffsetDateTime::now_utc();
        self.runtime_event_store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: prior_events.len() as i64 + 1,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: serde_json::to_string(&UserPromptSubmittedPayload {
                    prompt_text: prompt_text.clone(),
                })?,
                recorded_at: now,
            })
            .await?;

        let messages = assemble_turn_messages(&session.workspace_id, &prior_events, &prompt_text)?;
        let completion = self
            .chat_model
            .complete(ChatCompletionRequest { messages })
            .await?;

        let assistant_text = completion.assistant_message.content;
        let assistant_event = self
            .runtime_event_store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: prior_events.len() as i64 + 2,
                event_kind: RuntimeEventKind::AssistantTurnCompleted,
                payload_json: serde_json::to_string(&AssistantTurnCompletedPayload {
                    assistant_text: assistant_text.clone(),
                })?,
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;

        Ok(SubmitPromptResult {
            session_id: session.session_id.0.to_string(),
            lifecycle_state: session.lifecycle_state.as_str().to_owned(),
            workspace_id: session.workspace_id,
            assistant_text,
            runtime_event_count: prior_events.len() + 2,
            last_event_type: Some(assistant_event.event_kind.as_str().to_owned()),
        })
    }

    pub async fn interrupt_session(&self, session_id: String) -> Result<InterruptSessionResult> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(mut session) = self.session_store.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let mut events = self
            .runtime_event_store
            .list_session_events(&session_id)
            .await?;

        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Ok(build_interrupt_snapshot(&session, &events));
        }

        session.lifecycle_state = SessionLifecycleState::Interrupted;
        session.updated_at = OffsetDateTime::now_utc();
        let session = self.session_store.update_session(session).await?;
        let event = self
            .runtime_event_store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: events.len() as i64 + 1,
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

    pub async fn resume_session(&self, session_id: String) -> Result<ResumeSessionResult> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(mut session) = self.session_store.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let mut events = self
            .runtime_event_store
            .list_session_events(&session_id)
            .await?;

        if session.lifecycle_state == SessionLifecycleState::Idle {
            return Ok(build_interrupt_snapshot(&session, &events));
        }

        session.lifecycle_state = SessionLifecycleState::Idle;
        session.updated_at = OffsetDateTime::now_utc();
        let session = self.session_store.update_session(session).await?;
        let event = self
            .runtime_event_store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: events.len() as i64 + 1,
                event_kind: RuntimeEventKind::SessionResumed,
                payload_json: serde_json::to_string(&SessionResumedPayload {
                    resumed_from: SessionLifecycleState::Interrupted.as_str().to_owned(),
                })?,
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
        events.push(event);

        Ok(build_interrupt_snapshot(&session, &events))
    }

    pub async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> Result<SessionTranscriptSnapshot> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.session_store.get_session(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        let events = self
            .runtime_event_store
            .list_session_events(&session_id)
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
            runtime_event_count: events.len(),
            last_event_type: events
                .last()
                .map(|event| event.event_kind.as_str().to_owned()),
        })
    }

    pub async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let session = self.session_store.get_session(&session_id).await?;
        if session.is_none() {
            return Err(anyhow!("session not found"));
        }

        let events = self
            .runtime_event_store
            .list_session_events_after(&session_id, after_sequence_no)
            .await?;

        events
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

fn build_snapshot(
    session: &SessionRecord,
    events: &[RuntimeEventRecord],
) -> SessionRuntimeSnapshot {
    SessionRuntimeSnapshot {
        session_id: session.session_id.0.to_string(),
        lifecycle_state: session.lifecycle_state.as_str().to_owned(),
        workspace_id: session.workspace_id.clone(),
        runtime_event_count: events.len(),
        last_event_type: events
            .last()
            .map(|event| event.event_kind.as_str().to_owned()),
    }
}

fn build_interrupt_snapshot(
    session: &SessionRecord,
    events: &[RuntimeEventRecord],
) -> InterruptSessionResult {
    InterruptSessionResult {
        session_id: session.session_id.0.to_string(),
        lifecycle_state: session.lifecycle_state.as_str().to_owned(),
        workspace_id: session.workspace_id.clone(),
        runtime_event_count: events.len(),
        last_event_type: events
            .last()
            .map(|event| event.event_kind.as_str().to_owned()),
    }
}
