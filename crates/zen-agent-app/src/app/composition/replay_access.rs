//! Authorization at resume is independent of the grant that produced a tool
//! result. Never run the tool a second time to establish that grant.
use super::{RuntimeArchitecture, SessionPromptContext};
use crate::session::cancellation::TurnExecutionContext;
use anyhow::{anyhow, ensure, Result};
use serde_json::Value;
use zen_agent_domain::{
    KnowledgeCitation, KnowledgeHit, ModelMessage, ModelMessageRole, ModelToolCall,
    RuntimeEventKind, RuntimeEventRecord, SessionRecord, ToolCallCompletedPayload, ToolCallId,
    ToolCallLifecycleState,
};

const DENIED: &str = "replay.source_denied";
const DENIED_RESULT: &str = r#"{"status":"denied","reason_code":"replay.source_denied"}"#;

fn restricted(name: &str) -> bool {
    matches!(
        name,
        "knowledge.search"
            | "knowledge.fetch"
            | "memory.recall_on_demand"
            | "native.history.read"
            | "native.history.search"
            | "skill.read_reference"
    )
}

impl RuntimeArchitecture {
    /// The evidence index stores detached fragments of the same tool results.
    /// Restricted output can only be replayed via its verified, paired message.
    pub(super) async fn replay_evidence_allowed(
        &self,
        session: &SessionRecord,
        source: &zen_agent_domain::MemoryEvidenceProvenance,
    ) -> Result<bool> {
        let Some(raw_id) = &source.source_tool_call_id else {
            return Ok(source.source_kind
                != zen_agent_domain::MemoryEvidenceSourceKind::ToolOutputProjection);
        };
        let Ok(id) = uuid::Uuid::parse_str(raw_id).map(ToolCallId) else {
            return Ok(false);
        };
        let record = self.repos.core.tool_calls.get_tool_call(&id).await?;
        Ok(record.is_some_and(|tool| {
            tool.tool_call_id == id
                && tool.session_id == session.session_id
                && source.source_task_id.as_ref() == Some(&tool.task_id)
                && !restricted(&tool.tool_name)
        }))
    }

    pub(crate) async fn revalidate_replay_tool_results(
        &self,
        session: &SessionRecord,
        turn: &TurnExecutionContext,
        messages: &mut [ModelMessage],
    ) -> Result<()> {
        let mut batch: &[ModelToolCall] = &[];
        for message in messages {
            if message.role != ModelMessageRole::Tool {
                batch = &message.tool_calls;
                continue;
            }
            // A provider may omit tool_name and reuse IDs in an earlier batch.
            // Only the preceding assistant exchange identifies this result.
            let call = batch
                .iter()
                .find(|call| message.tool_call_id.as_deref() == Some(call.tool_call_id.as_str()));
            let name = call
                .map(|c| c.tool_name.as_str())
                .or(message.tool_name.as_deref());
            let Some(name) = name.filter(|name| restricted(name)) else {
                ensure!(
                    !message.tool_name.as_deref().is_some_and(restricted),
                    DENIED
                );
                continue;
            };
            let call = call.ok_or_else(|| anyhow!(DENIED))?;
            ensure!(
                message.tool_name.as_deref().is_none_or(|n| n == name),
                DENIED
            );
            if self
                .authorize_replay_result(
                    session,
                    turn,
                    name,
                    &call.arguments_json,
                    &message.content,
                )
                .await
                .is_err()
            {
                // Preserve the call, order and exactly one result. Do not expose
                // the old content, backend errors or the original tool arguments.
                message.content = DENIED_RESULT.to_owned();
            }
        }
        Ok(())
    }

    async fn authorize_replay_result(
        &self,
        session: &SessionRecord,
        turn: &TurnExecutionContext,
        name: &str,
        arguments: &str,
        result: &str,
    ) -> Result<()> {
        let output: Value = serde_json::from_str(result)?;
        let team = self.options.team_knowledge_store.as_deref();
        match name {
            "knowledge.search" => {
                let hits: Vec<KnowledgeHit> = serde_json::from_value(output["hits"].clone())?;
                ensure!(hits.len() <= 20, DENIED);
                self.knowledge_service()
                    .authorize_replayed_knowledge(session, team, &hits, None)
                    .await
            }
            "knowledge.fetch" => {
                let citation: KnowledgeCitation =
                    serde_json::from_value(output["citation"].clone())?;
                self.knowledge_service()
                    .authorize_replayed_knowledge(session, team, &[], Some(&citation.reference))
                    .await
            }
            "memory.recall_on_demand" => {
                if output["state"] == "degraded"
                    && matches!(
                        output["reason"].as_str(),
                        Some("validation_failed" | "team.retrieval.denied")
                    )
                    && output.get("entries").is_none()
                    && output["citations"].as_array().is_some_and(Vec::is_empty)
                {
                    return Ok(());
                }
                self.memory_service()
                    .authorize_replayed_memory(session, turn.actor(), arguments, &output)
                    .await
            }
            // Turn-local handles and skill attachments cannot be inferred from a saved excerpt.
            _ => Err(anyhow!(DENIED)),
        }
    }

    /// An older assistant message or checkpoint may paraphrase earlier tool
    /// output. Without a fresh grant, replacing just the tool is insufficient.
    pub(crate) async fn revalidate_replay_history(
        &self,
        session: &SessionRecord,
        turn: &TurnExecutionContext,
        context: &SessionPromptContext,
    ) -> Result<()> {
        if let Some(through) = context.through_sequence_no {
            let store = &self.repos.core.runtime_events;
            let mut after = None;
            while after.is_none_or(|cursor| cursor < through) {
                let page = store
                    .list_session_event_replay_metadata_page(
                        &session.session_id,
                        after,
                        through,
                        256,
                    )
                    .await?;
                let last = page.last().ok_or_else(|| anyhow!(DENIED))?.sequence_no;
                ensure!(last <= through && last > after.unwrap_or(0), DENIED);
                after = Some(last);
                let ids = page
                    .into_iter()
                    .filter(|item| item.event_kind == RuntimeEventKind::ToolCallCompleted)
                    .map(|item| item.event_id)
                    .collect::<Vec<_>>();
                if !ids.is_empty() {
                    let events = store
                        .materialize_session_events_by_ids(&session.session_id, &ids)
                        .await?;
                    ensure!(events.len() == ids.len(), DENIED);
                    self.authorize_history_results(session, turn, &events)
                        .await?;
                }
            }
        }
        self.authorize_history_results(session, turn, &context.replay_events)
            .await
    }

    async fn authorize_history_results(
        &self,
        session: &SessionRecord,
        turn: &TurnExecutionContext,
        events: &[RuntimeEventRecord],
    ) -> Result<()> {
        for event in events
            .iter()
            .filter(|e| e.event_kind == RuntimeEventKind::ToolCallCompleted)
        {
            let payload: ToolCallCompletedPayload =
                serde_json::from_str(&event.payload_json).map_err(|_| anyhow!(DENIED))?;
            if !restricted(&payload.tool_name) || payload.outcome != "SUCCEEDED" {
                continue;
            }
            // Knowledge receipts are redacted. Re-establish provenance from the
            // original server-side record, never from a model-supplied argument.
            let id = ToolCallId(
                uuid::Uuid::parse_str(&payload.tool_call_id).map_err(|_| anyhow!(DENIED))?,
            );
            let record = self
                .repos
                .core
                .tool_calls
                .get_tool_call(&id)
                .await?
                .ok_or_else(|| anyhow!(DENIED))?;
            ensure!(
                record.session_id == session.session_id
                    && event.session_id == session.session_id
                    && record.task_id.0.to_string() == payload.task_id
                    && record.tool_call_id == id
                    && record.tool_name == payload.tool_name
                    && record.lifecycle_state == ToolCallLifecycleState::Succeeded,
                DENIED
            );
            self.authorize_replay_result(
                session,
                turn,
                &record.tool_name,
                &record.input_json,
                record
                    .output_json
                    .as_deref()
                    .ok_or_else(|| anyhow!(DENIED))?,
            )
            .await
            .map_err(|_| anyhow!(DENIED))?;
        }
        Ok(())
    }
}
