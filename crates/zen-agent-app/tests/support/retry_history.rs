use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{RuntimeTestBuilder, ZenAgentApp};
use zen_agent_domain::{
    AssistantTurnCompletedPayload, FrontierRuntimeMode, RuntimeEventId, RuntimeEventKind,
    RuntimeEventRecord, SessionId, UserPromptSubmittedPayload,
};
use zen_agent_ports::{ChatModelPort, RuntimeEventStorePort};

/// One closed turn leaves enough optional history to shrink a real request.
/// Seed the journal directly so every provider call belongs to the tested turn.
pub async fn start<M>(model: M) -> Result<(ZenAgentApp, String)>
where
    M: ChatModelPort + Clone + 'static,
{
    let (app, id, _) = start_with_database(model).await?;
    Ok((app, id))
}

pub async fn start_with_database<M>(model: M) -> Result<(ZenAgentApp, String, String)>
where
    M: ChatModelPort + Clone + 'static,
{
    let runtime = RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_with_chat_model(model)
        .await?;
    let started = runtime.app.session().start_session().await?;
    let store = SqliteRuntimeStateStore::connect(&runtime.database_url).await?;
    let session_id = SessionId(Uuid::parse_str(&started.session_id)?);
    let turn_id = Uuid::new_v4().to_string();
    let pair = [
        (
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::to_string(&UserPromptSubmittedPayload {
                turn_id: turn_id.clone(),
                prompt_text: "How was the weather last week?".into(),
            })?,
        ),
        (
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::to_string(&AssistantTurnCompletedPayload {
                task_id: Uuid::new_v4().to_string(),
                turn_id,
                assistant_text: "Rain in the afternoon. ".repeat(240),
            })?,
        ),
    ];
    let mut sequence_no = store
        .summarize_session_events(&session_id)
        .await?
        .last_sequence_no
        .unwrap_or_default();
    for (event_kind, payload_json) in pair {
        sequence_no += 1;
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no,
                event_kind,
                payload_json,
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
    }
    Ok((runtime.app, started.session_id, runtime.database_url))
}
