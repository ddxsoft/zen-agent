//! Tracking runs only after original policy admission; it cannot change results.
use super::{runtime::RetrievalRuntime, snapshots::RetrievalScope};
use crate::{knowledge::tracking::owner_from_parts, session::cancellation::TurnExecutionContext};
use time::OffsetDateTime;
use zen_agent_domain::*;
use zen_agent_ports::*;

pub(crate) fn tool_owner(
    context: &ToolExecutionContext,
    turn: Option<&TurnExecutionContext>,
) -> Option<RetrievalOwner> {
    let turn = turn?;
    if turn.checkpoint().is_err()
        || turn.session_id() != context.session_id
        || turn.task_id() != context.task_id
    {
        return None;
    }
    owner_from_parts(
        turn.actor()
            .map(ActorContext::user_id)
            .unwrap_or_else(UserId::local_single_user),
        turn.project_id(),
        &context.workspace_id,
        &context.session_id,
        &context.task_id,
        turn.turn_id(),
        &context.authorization_root,
    )
    .ok()
}
impl RetrievalRuntime {
    pub(crate) async fn track_knowledge_outcome(
        &self,
        context: &ToolExecutionContext,
        turn: Option<&TurnExecutionContext>,
        tool: &str,
        policy: &str,
        name: &str,
        input: &str,
        search_id: Option<&str>,
        result: &mut ToolExecutionResult,
    ) {
        let Some(tracker) = self.knowledge_use_tracker.as_ref().filter(|t| t.enabled()) else {
            return;
        };
        let Some(owner) = tool_owner(context, turn) else {
            return;
        };
        let Ok(mut output) = serde_json::from_str::<serde_json::Value>(&result.output_json) else {
            return;
        };
        if name == "knowledge.search" {
            let Some(id) = search_id else {
                return;
            };
            output["search_id"] = serde_json::json!(id);
            result.output_json = output.to_string();
            let reason = if result.is_failed() {
                output["reason_code"]
                    .as_str()
                    .unwrap_or("knowledge.backend.failed")
            } else if output["state"] == "zero_match" {
                "knowledge.search.zero_match"
            } else if output["state"] == "degraded" {
                "knowledge.search.degraded"
            } else {
                "knowledge.search.ready"
            };
            let reason = if validate_knowledge_feedback_reason(reason).is_ok() {
                reason
            } else {
                "knowledge.backend.failed"
            };
            let count = output["hits"].as_array().map_or(0, |h| h.len()) as u32;
            if tracker
                .search_with_id(&owner, id, policy, tool, count, Some(reason))
                .await
                .is_err()
            {
                return;
            }
            if result.is_failed() {
                return;
            }
            let Ok(scope) = RetrievalScope::from_context(context) else {
                return;
            };
            for hit in output["hits"].as_array().into_iter().flatten() {
                if let Some(handle) = hit["reference_id"].as_str() {
                    if let Ok(reference) =
                        self.references
                            .resolve(&scope, handle, OffsetDateTime::now_utc())
                    {
                        let _ = tracker.bind_reference(
                            &owner,
                            id,
                            handle,
                            &reference,
                            policy,
                            OffsetDateTime::now_utc(),
                        );
                    }
                }
            }
        } else if name == "knowledge.fetch" {
            let Ok(input) = serde_json::from_str::<serde_json::Value>(input) else {
                return;
            };
            let Some(handle) = input["reference_id"].as_str() else {
                return;
            };
            let Some((search, reference)) = tracker.search_for_reference(&owner, handle) else {
                return;
            };
            let reason = output["reason_code"]
                .as_str()
                .filter(|s| validate_knowledge_feedback_reason(s).is_ok())
                .unwrap_or("knowledge.fetch_failed");
            let _ = tracker
                .fetched(
                    &owner,
                    &search,
                    &reference,
                    tool,
                    !result.is_failed(),
                    result.is_failed().then_some(reason),
                )
                .await;
        }
    }
    pub(crate) fn track_knowledge_delivery(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        name: &str,
        input: &str,
        provider_tool: &str,
        output: &str,
    ) {
        if name != "knowledge.fetch" {
            return;
        }
        let Some(tracker) = self.knowledge_use_tracker.as_ref().filter(|t| t.enabled()) else {
            return;
        };
        let Ok(owner) = owner_from_parts(
            session.owner_id,
            session.project_id,
            &session.workspace_id,
            &session.session_id.0.to_string(),
            &task.task_id.0.to_string(),
            &task.turn_id,
            &session.authorization_root,
        ) else {
            return;
        };
        let Ok(input) = serde_json::from_str::<serde_json::Value>(input) else {
            return;
        };
        let Some(id) = input["reference_id"].as_str() else {
            return;
        };
        let Some((_, reference)) = tracker.search_for_reference(&owner, id) else {
            return;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(output) else {
            return;
        };
        if value["content"].as_str().is_none_or(str::is_empty)
            || serde_json::from_value::<KnowledgeReference>(value["citation"]["reference"].clone())
                .ok()
                .as_ref()
                != Some(&reference)
        {
            return;
        }
        let _ = tracker.delivered(&owner, id, provider_tool, output);
    }
}
