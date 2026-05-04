use anyhow::Result;
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId, SessionLifecycleState,
    SessionRecord,
};
use zen_agent_ports::{RuntimeEventStorePort, SessionStorePort};

use crate::build_bootstrap_workspace;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRuntimeSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SessionRuntimeAppService<S, E> {
    session_store: S,
    runtime_event_store: E,
}

impl<S, E> SessionRuntimeAppService<S, E> {
    pub fn new(session_store: S, runtime_event_store: E) -> Self {
        Self {
            session_store,
            runtime_event_store,
        }
    }
}

impl<S, E> SessionRuntimeAppService<S, E>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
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
