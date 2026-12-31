//! Authorization at resume is independent of the grant that produced a tool
//! result. Never run the tool a second time to establish that grant.
use super::RuntimeArchitecture;
use crate::app::services::knowledge::PROMPT_KNOWLEDGE_TIMEOUT_MILLIS;
use crate::app::services::tool::{
    degraded_memory_recall_projection, degraded_skill_discovery_result,
    SkillReadReferenceToolArguments,
};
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

// A stalled registry or project grant must not keep a consumed approval open.
// Timeouts are not grants, even when a late result wins the same executor poll.
async fn check_knowledge_access<T>(
    turn: &TurnExecutionContext,
    check: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    use tokio::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_millis(PROMPT_KNOWLEDGE_TIMEOUT_MILLIS as u64);
    let result = tokio::select! {
        biased;
        _ = turn.cancelled() => return Err(anyhow!("turn.cancelled")),
        _ = tokio::time::sleep_until(deadline) => Err(anyhow!(DENIED)),
        result = check => result,
    };
    turn.checkpoint()?;
    ensure!(Instant::now() < deadline, DENIED);
    result.map_err(|_| anyhow!(DENIED))
}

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

/// Only server-generated placeholders are evidence-free. Check the entire
/// projection so that a stale body cannot hide behind a failure code.
fn empty_replay_result(name: &str, output: &Value) -> Result<bool> {
    if output["status"] == "skipped" {
        ensure!(
            output.as_object().is_some_and(|object| object.len() == 2)
                && matches!(
                    output["reason_code"].as_str(),
                    Some("approval.batch_skipped" | "interaction.batch_skipped")
                ),
            DENIED
        );
        return Ok(true);
    }
    if output["state"] != "degraded" {
        return Ok(false);
    }
    let canonical = match name {
        "memory.recall_on_demand" => {
            let reason = output["reason"].as_str().ok_or_else(|| anyhow!(DENIED))?;
            ensure!(
                matches!(
                    reason,
                    "validation_failed" | "team.retrieval.denied" | "service_unavailable"
                ),
                DENIED
            );
            serde_json::to_value(degraded_memory_recall_projection(reason))?
        }
        "skill.read_reference" => {
            let reason = output["reason_code"]
                .as_str()
                .ok_or_else(|| anyhow!(DENIED))?;
            ensure!(
                matches!(
                    reason,
                    "skill.reference_invalid_request"
                        | "skill.reference_not_allowed"
                        | "skill.reference_unavailable"
                        | "skill.reference_blocked"
                ),
                DENIED
            );
            serde_json::from_str(&degraded_skill_discovery_result(name, reason).output_json)?
        }
        _ => return Ok(false),
    };
    ensure!(*output == canonical, DENIED);
    Ok(true)
}

fn contains_fragment(text: &str, fragment: &str) -> bool {
    // Short language codes and identifiers are common parts of unrelated
    // words. They are meaningful as a standalone argument or token.
    if fragment.is_empty() {
        return false;
    }
    if fragment.len() <= 3 && fragment.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return text
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|word| word == fragment);
    }
    text.contains(fragment)
}

fn copies(value: &Value, matches: &impl Fn(&str) -> bool) -> bool {
    match value {
        Value::String(s) => matches(s),
        Value::Array(items) => items.iter().any(|item| copies(item, matches)),
        Value::Object(fields) => fields
            .iter()
            .any(|(key, item)| matches(key) || copies(item, matches)),
        _ => false,
    }
}

/// Inspect decoded data, not the JSON syntax or fixed tool/parameter names.
/// Nested object keys can still be data, for example environment names.
fn copies_arguments(args: &Value, matches: &impl Fn(&str) -> bool) -> bool {
    match args {
        Value::Object(fields) => fields.values().any(|value| copies(value, matches)),
        _ => copies(args, matches),
    }
}

/// A later tool call is immutable. Never edit arguments that were approved
/// against a digest. Reject the exchange if it copies a now-denied result.
fn ensure_no_replay_copy<'a>(
    body: &str,
    later: impl Iterator<Item = &'a ModelMessage>,
) -> Result<()> {
    fn excerpts<'a>(value: &'a Value, result: &mut Vec<&'a str>) {
        match value {
            Value::Object(fields) => {
                for (key, field) in fields {
                    if key == "metadata" {
                        if let Some(fields) = field.as_object() {
                            result.extend(
                                fields
                                    .values()
                                    .filter_map(Value::as_str)
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty()),
                            );
                        }
                    }
                    if matches!(
                        key.as_str(),
                        "content"
                            | "excerpt"
                            | "title"
                            | "uri"
                            | "source_id"
                            | "document_id"
                            | "chunk_id"
                            | "relative_path"
                    ) {
                        if let Some(text) = field.as_str().map(str::trim).filter(|s| !s.is_empty())
                        {
                            result.push(text);
                        }
                    }
                    excerpts(field, result);
                }
            }
            Value::Array(items) => items.iter().for_each(|item| excerpts(item, result)),
            _ => {}
        }
    }

    let value: Value = serde_json::from_str(body).map_err(|_| anyhow!(DENIED))?;
    let mut denied = Vec::new();
    excerpts(&value, &mut denied);
    let contains_excerpt = |s: &str| denied.iter().any(|&text| contains_fragment(s, text));
    for message in later {
        let copied = match serde_json::from_str(&message.content) {
            Ok(payload) => copies_arguments(&payload, &contains_excerpt),
            Err(_) => contains_excerpt(&message.content),
        };
        ensure!(!copied, DENIED);
        for call in &message.tool_calls {
            let args = serde_json::from_str(&call.arguments_json).map_err(|_| anyhow!(DENIED))?;
            ensure!(
                !contains_excerpt(&call.tool_call_id)
                    && !copies_arguments(&args, &contains_excerpt),
                DENIED
            );
        }
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct RetrievalReceipt {
    selected_hit_count: usize,
    citation_count: usize,
    #[serde(default)]
    rendered_bytes: usize,
    #[serde(default)]
    replay_sources: Vec<String>,
}

impl RetrievalReceipt {
    fn sources(payload: &str) -> Result<Vec<String>> {
        let receipt: Self = serde_json::from_str(payload).map_err(|_| anyhow!(DENIED))?;
        ensure!(
            receipt.replay_sources.len() == receipt.selected_hit_count
                && (receipt.selected_hit_count > 0
                    || (receipt.rendered_bytes == 0 && receipt.citation_count == 0)),
            DENIED
        );
        Ok(receipt.replay_sources)
    }
}
impl RuntimeArchitecture {
    /// A new lookup on approval or answer can select different sources. Persist
    /// the receipts for this pass as well as for the initial prompt.
    pub(crate) async fn record_prompt_sources(
        &self,
        session: &SessionRecord,
        turn: &TurnExecutionContext,
        knowledge: &crate::app::services::knowledge::KnowledgePromptOutcome,
        next_sequence_no: &mut i64,
    ) -> Result<()> {
        let sources = &knowledge.projection.replay_sources;
        turn.bind_prompt_sources(sources);
        let Some(payload) = knowledge.to_runtime_payload() else {
            return Ok(());
        };
        let mut payload = serde_json::to_value(payload)?;
        if !sources.is_empty() {
            payload["replay_sources"] =
                serde_json::to_value(sources.iter().map(|s| &s.receipt).collect::<Vec<_>>())?;
        }
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::KnowledgeRetrievalCompleted,
            serde_json::to_string(&payload)?,
        )
        .await?;
        Ok(())
    }

    /// Only store opaque grant receipts, never a second copy of tool inputs.
    pub(crate) fn copied_prompt_sources(
        turn: &TurnExecutionContext,
        calls: &[ModelToolCall],
    ) -> Vec<String> {
        let bindings = turn.prompt_sources();
        if bindings.is_empty() {
            return Vec::new();
        }
        let mut dependencies = std::collections::BTreeSet::new();
        for call in calls {
            let parsed = serde_json::from_str::<Value>(&call.arguments_json);
            for binding in bindings.iter() {
                let matches = |value: &str| {
                    binding
                        .fragments
                        .iter()
                        .any(|text| contains_fragment(value, text))
                };
                if matches(&call.tool_call_id)
                    || parsed
                        .as_ref()
                        .map_or(true, |args| copies_arguments(args, &matches))
                {
                    dependencies.insert(binding.receipt.clone());
                }
            }
        }
        dependencies.into_iter().collect()
    }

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
        for index in self.denied_replay_results(session, turn, messages).await? {
            messages[index].content = DENIED_RESULT.to_owned();
        }
        Ok(())
    }

    /// Run before the side effect and again immediately before model replay.
    pub(crate) async fn denied_replay_results(
        &self,
        session: &SessionRecord,
        turn: &TurnExecutionContext,
        messages: &[ModelMessage],
    ) -> Result<Vec<usize>> {
        let mut denied = Vec::new();
        let mut batch: &[ModelToolCall] = &[];
        for (index, message) in messages.iter().enumerate() {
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
            let access = self
                .authorize_replay_result(
                    session,
                    turn,
                    name,
                    &call.arguments_json,
                    &message.content,
                )
                .await;
            // Revoked live results can be redacted. Cancellation stops the turn.
            turn.checkpoint()?;
            if access.is_err() {
                denied.push(index);
            }
        }
        // Do not test one denied output against another. Neither will be sent.
        // The original pairs are kept intact until all validation succeeds.
        for &index in &denied {
            let remaining = messages
                .iter()
                .enumerate()
                .skip(index + 1)
                .filter(|(i, _)| denied.binary_search(i).is_err())
                .map(|(_, message)| message);
            ensure_no_replay_copy(&messages[index].content, remaining)?;
        }
        Ok(denied)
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
        if empty_replay_result(name, &output)? {
            return Ok(());
        }
        let team = self.options.team_knowledge_store.as_deref();
        match name {
            "knowledge.search" => {
                let hits: Vec<KnowledgeHit> = serde_json::from_value(output["hits"].clone())?;
                ensure!(hits.len() <= 20, DENIED);
                check_knowledge_access(
                    turn,
                    self.knowledge_service()
                        .authorize_replayed_knowledge(session, team, &hits, None),
                )
                .await
            }
            "knowledge.fetch" => {
                let citation: KnowledgeCitation =
                    serde_json::from_value(output["citation"].clone())?;
                check_knowledge_access(
                    turn,
                    self.knowledge_service().authorize_replayed_knowledge(
                        session,
                        team,
                        &[],
                        Some(&citation.reference),
                    ),
                )
                .await
            }
            "memory.recall_on_demand" => {
                self.memory_service()
                    .authorize_replayed_memory(session, turn.actor(), arguments, &output)
                    .await
            }
            "skill.read_reference" => {
                ensure!(self.options.skill_discovery_tools_enabled, DENIED);
                let args: SkillReadReferenceToolArguments = serde_json::from_str(arguments)?;
                let current = self
                    .services
                    .extensions
                    .read_skill_reference_for_session(crate::ReadSkillReferenceRequest {
                        session_id: session.session_id.0.to_string(),
                        skill_name: args.skill_name,
                        relative_path: args.relative_path,
                        task_id: None,
                        tool_call_id: None,
                    })
                    .await?;
                // The read-only service checks the current attachment binding.
                // Bind the replay to the same path, digest and exact bytes too.
                ensure!(serde_json::to_value(current.result)? == output, DENIED);
                Ok(())
            }
            "native.history.search" | "native.history.read" => {
                ensure!(
                    turn.session_id() == session.session_id.0.to_string(),
                    DENIED
                );
                self.options
                    .history_deps
                    .as_ref()
                    .ok_or_else(|| anyhow!(DENIED))?
                    .authorize_replay(self.repos.core.sessions.clone(), turn, name, &output)
                    .await
            }
            _ => Err(anyhow!(DENIED)),
        }
    }

    /// An older assistant message or checkpoint may paraphrase earlier tool
    /// output. Without a fresh grant, replacing just the tool is insufficient.
    pub(crate) async fn revalidate_replay_history(
        &self,
        session: &SessionRecord,
        turn: &TurnExecutionContext,
        prior_through: i64,
    ) -> Result<()> {
        use crate::app::services::model_tool_call::ToolBatchCompletion;
        use RuntimeEventKind::{
            KnowledgeRetrievalCompleted, ModelCallCompleted, ToolCallCompleted,
        };
        // Bounded replay may omit diagnostic events. Freeze the cursor and
        // materialize only receipts and control events, in bounded pages.
        let store = &self.repos.core.runtime_events;
        let through = store
            .summarize_session_events(&session.session_id)
            .await?
            .last_sequence_no
            .unwrap_or(0);
        ensure!(through >= prior_through, DENIED);
        let mut allowed = None;
        let mut active = Vec::new();
        let mut after = None;
        while after.unwrap_or(0) < through {
            turn.checkpoint()?;
            let page = store
                .list_session_event_replay_metadata_page(&session.session_id, after, through, 256)
                .await?;
            let last = page.last().ok_or_else(|| anyhow!(DENIED))?.sequence_no;
            ensure!(last <= through && last > after.unwrap_or(0), DENIED);
            after = Some(last);
            let ids = page
                .into_iter()
                .filter(|item| match item.event_kind {
                    KnowledgeRetrievalCompleted => true,
                    ToolCallCompleted => item.sequence_no <= prior_through,
                    ModelCallCompleted => item.sequence_no > prior_through,
                    _ => false,
                })
                .map(|item| item.event_id)
                .collect::<Vec<_>>();
            if ids.is_empty() {
                continue;
            }
            let events = store
                .materialize_session_events_by_ids(&session.session_id, &ids)
                .await?;
            ensure!(events.iter().map(|e| &e.event_id).eq(&ids), DENIED);
            for event in &events {
                ensure!(event.session_id == session.session_id, DENIED);
                let receipts = match event.event_kind {
                    KnowledgeRetrievalCompleted => {
                        let sources = RetrievalReceipt::sources(&event.payload_json)?;
                        if event.sequence_no > prior_through {
                            active = sources;
                            continue;
                        }
                        sources
                    }
                    ModelCallCompleted => {
                        // Live tool arguments are bound to the original dispatch.
                        // Old batches need every source if copy evidence is absent.
                        let batch: ToolBatchCompletion = serde_json::from_str(&event.payload_json)
                            .map_err(|_| anyhow!(DENIED))?;
                        batch
                            .approval_resume
                            .and_then(|resume| resume.copied_sources)
                            .unwrap_or_else(|| active.clone())
                    }
                    _ => continue,
                };
                if receipts.is_empty() {
                    continue;
                }
                let grants = match &allowed {
                    Some(grants) => grants,
                    None => allowed.insert(
                        check_knowledge_access(
                            turn,
                            self.knowledge_service().authorized_prompt_sources(
                                session,
                                self.options.team_knowledge_store.as_deref(),
                            ),
                        )
                        .await?,
                    ),
                };
                ensure!(receipts.iter().all(|id| grants.contains(id)), DENIED);
            }
            self.authorize_history_results(session, turn, &events)
                .await?;
        }
        Ok(())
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
            let access = self
                .authorize_replay_result(
                    session,
                    turn,
                    &record.tool_name,
                    &record.input_json,
                    record
                        .output_json
                        .as_deref()
                        .ok_or_else(|| anyhow!(DENIED))?,
                )
                .await;
            turn.checkpoint()?;
            access.map_err(|_| anyhow!(DENIED))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn replay_cancellation_wins_over_late_or_pending_knowledge_approval() -> Result<()> {
        use crate::session::cancellation::{TurnCancellationRegistry, TurnKey};
        for pending in [true, false] {
            let registry = TurnCancellationRegistry::new(1);
            let turn = registry.register(
                TurnKey {
                    session_id: "session".into(),
                    turn_id: "turn".into(),
                },
                "task".into(),
            )?;
            let error = check_knowledge_access(&turn, async {
                turn.cancellation_token().cancel();
                if pending {
                    std::future::pending::<()>().await;
                }
                Ok(())
            })
            .await
            .unwrap_err();
            assert_eq!(error.to_string(), "turn.cancelled");
            let error = check_knowledge_access::<()>(&turn, async {
                panic!("cancelled turn must not poll the registry")
            })
            .await
            .unwrap_err();
            assert_eq!(error.to_string(), "turn.cancelled");
        }
        Ok(())
    }

    #[test]
    fn canonical_memory_failure_can_enter_replay_history() -> Result<()> {
        let empty = serde_json::to_value(degraded_memory_recall_projection("service_unavailable"))?;
        assert!(empty_replay_result("memory.recall_on_demand", &empty)?);
        Ok(())
    }

    #[test]
    fn copied_values_ignore_parameter_names_and_match_decoded_data() -> Result<()> {
        let matches =
            |text: &str| contains_fragment(text, "en") || contains_fragment(text, "content");
        assert!(!copies_arguments(
            &serde_json::json!({"content":"sentence"}),
            &matches
        ));
        assert!(copies_arguments(
            &serde_json::json!({"command":"echo en"}),
            &matches
        ));
        assert!(copies_arguments(
            &serde_json::from_str(r#"{"command":"echo cont\u0065nt"}"#)?,
            &matches
        ));
        Ok(())
    }

    #[test]
    fn empty_receipts_must_not_carry_extra_data() -> Result<()> {
        for reason in [
            "service_unavailable",
            "validation_failed",
            "team.retrieval.denied",
        ] {
            let empty = serde_json::to_value(degraded_memory_recall_projection(reason))?;
            for field in ["summary", "content", "entries"] {
                let mut forged = empty.clone();
                forged[field] = serde_json::json!("EXCERPT");
                assert!(empty_replay_result("memory.recall_on_demand", &forged).is_err());
            }
        }
        for reason in ["approval.batch_skipped", "interaction.batch_skipped"] {
            let forged =
                serde_json::json!({"status":"skipped","reason_code":reason,"content":"EXCERPT"});
            assert!(empty_replay_result("knowledge.search", &forged).is_err());
        }
        Ok(())
    }
}
