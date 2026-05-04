use anyhow::{anyhow, Result};
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, ChatCompletionRequest, RuntimeEventId, RuntimeEventKind,
    RuntimeEventRecord, SessionId, SessionLifecycleState, SessionRecord,
    UserPromptSubmittedPayload,
};
use zen_agent_ports::{ChatModelPort, RuntimeEventStorePort, SessionStorePort};

use crate::{build_bootstrap_workspace, prompt_assembly::assemble_turn_messages};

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
