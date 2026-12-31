use anyhow::{anyhow, ensure, Result};
use zen_agent_domain::{
    ApprovalRequiredPayload, InteractionModelRoute, ModelCallCompletedPayload,
    ModelCallStartedPayload, ModelMessage, ModelMessageRole, ModelToolCall, RuntimeEventKind,
    RuntimeEventRecord, SessionRecord, TaskRecord, ToolCallRequestedPayload,
    UserPromptSubmittedPayload, UNKNOWN_OR_INVISIBLE_TOOL_RETRY_BUDGET,
};
use zen_agent_ports::{ChatModelPort, RuntimeEventStorePort};

use crate::{
    app::{
        core_types::ApprovalResponseResolution,
        services::model_tool_call::{ApprovalResumeCheckpoint, ToolBatchCompletion},
    },
    session::{
        cancellation::TurnExecutionContext,
        workflow::tool_history::{tool_input_digest, valid_tool_call_id, ToolHistory},
    },
};

const BAD_BATCH: &str = "approval.batch_mismatch";
const BAD_ROUTE: &str = "approval.model_route_unavailable";

#[derive(Clone)]
pub(crate) struct ApprovedModelRoute {
    pub identity: InteractionModelRoute,
    pub fallback_index: Option<usize>,
    pub fingerprint: Option<String>,
}

// Restrict only the continuation being dispatched, including subsequent tool
// rounds. Other sessions can resolve their own model routes concurrently.
tokio::task_local! {
    pub(crate) static APPROVED_MODEL_ROUTE: ApprovedModelRoute;
}

pub(crate) struct ApprovedTurn {
    pub prompt_sequence: i64,
    pub route: ApprovedModelRoute,
    pub remaining_model_steps: usize,
    pub unknown_or_invisible_reject_count: u32,
    messages: Vec<ModelMessage>,
    approved: ModelToolCall,
}

/// Only verified, complete tool exchanges cross into a freshly assembled prompt.
pub(crate) struct ResumedExchanges {
    pub prompt_sequence: i64,
    pub route: ApprovedModelRoute,
    pub remaining_model_steps: usize,
    pub unknown_or_invisible_reject_count: u32,
    pub messages: Vec<ModelMessage>,
}

fn validate_claim(
    turn: &TurnExecutionContext,
    session: &SessionRecord,
    task: &TaskRecord,
) -> Result<()> {
    ensure!(
        turn.session_id() == session.session_id.0.to_string()
            && turn.turn_id() == task.turn_id
            && turn.task_id() == task.task_id.0.to_string()
            && task.session_id == session.session_id
            && task.workspace_id == session.workspace_id,
        "approval.correlation.mismatch"
    );
    if let Some(claim) = turn.interaction_claim() {
        let binding = &claim.interaction.binding;
        ensure!(
            binding.owner_id == session.owner_id
                && binding.session_id == session.session_id
                && binding.task_id == task.task_id
                && binding.turn_id == task.turn_id
                && binding.workspace_id == session.workspace_id
                && claim.checkpoint.project_id == session.project_id,
            "interaction.task_binding_conflict"
        );
        claim
            .checkpoint
            .batch(claim.interaction.kind, &binding.tool_call_id)?;
    }
    Ok(())
}

fn resolve_route(
    model: &dyn ChatModelPort,
    turn: &TurnExecutionContext,
    started: &ModelCallStartedPayload,
    checkpoint: Option<&ApprovalResumeCheckpoint>,
) -> Result<ApprovedModelRoute> {
    let live = turn.interaction_model_binding();
    let saved = turn
        .interaction_claim()
        .map(|claim| &claim.checkpoint.route);
    // Older persisted events identify the provider, model and fallback status,
    // but not a fallback index. Refuse an ambiguous match on restart.
    let mut eligible = std::iter::once(model.primary_route())
        .chain(model.fallback_routes())
        .enumerate()
        .filter(|(index, route)| {
            route.supports_tools
                && (*index > 0) == started.is_fallback
                && route.provider == started.provider
                && route.model == started.model
                && checkpoint.is_none_or(|bound| bound.route_id == route.route_id)
                && live.as_ref().is_none_or(|(bound, _)| {
                    bound.route_id == route.route_id
                        && bound.provider == route.provider
                        && bound.model == route.model
                })
                && saved.is_none_or(|bound| {
                    bound.matches(&route.route_id, &route.provider, &route.model)
                })
        });
    let (index, route) = eligible.next().ok_or_else(|| anyhow!(BAD_ROUTE))?;
    ensure!(eligible.next().is_none(), BAD_ROUTE);
    let fallback_index = index.checked_sub(1);
    let fingerprint = checkpoint.and_then(|saved| saved.route_fingerprint.as_ref());
    // A legacy label-only checkpoint cannot establish which endpoint was used
    // by a switchable provider. Fixed models with no fingerprint remain valid.
    let current = model
        .delegated_route_fingerprint(fallback_index)
        .map_err(|_| anyhow!(BAD_ROUTE))?;
    ensure!(
        current.as_ref() == fingerprint
            && live
                .as_ref()
                .is_none_or(|(_, actual)| actual.as_ref() == fingerprint),
        BAD_ROUTE
    );
    Ok(ApprovedModelRoute {
        identity: InteractionModelRoute {
            route_id: route.route_id,
            provider: route.provider,
            model: route.model,
            profile_id: zen_agent_ports::current_model_route_scope()
                .and_then(|scope| scope.profile_id),
        },
        fallback_index,
        fingerprint: fingerprint.cloned(),
    })
}

pub(crate) struct TurnJournal {
    prompt_sequence: i64,
    batches: Vec<ModelCallCompletedPayload>,
    started: ModelCallStartedPayload,
    checkpoint: Option<ApprovalResumeCheckpoint>,
}

impl TurnJournal {
    // Approval is not permission to load the transcript. Only materialize
    // current-turn control records until the route and step budget are valid.
    pub async fn load(
        store: &dyn RuntimeEventStorePort,
        session: &SessionRecord,
        resolution: &ApprovalResponseResolution,
        tool: &ModelToolCall,
    ) -> Result<Self> {
        Self::read(store, session, &resolution.task, Some((resolution, tool))).await
    }

    async fn read(
        store: &dyn RuntimeEventStorePort,
        session: &SessionRecord,
        task: &TaskRecord,
        approval: Option<(&ApprovalResponseResolution, &ModelToolCall)>,
    ) -> Result<Self> {
        let task_id = task.task_id.0.to_string();
        let id = &session.session_id;
        let latest = store
            .get_latest_submitted_skill_turn(id)
            .await?
            .filter(|turn| turn.turn_id == task.turn_id)
            .ok_or_else(|| anyhow!(BAD_BATCH))?;
        let mut cursor = latest.prompt_sequence_no;
        let mut events = Vec::new();
        while cursor < latest.through_sequence_no {
            let page = store
                .list_session_event_replay_metadata_page(
                    id,
                    Some(cursor),
                    latest.through_sequence_no,
                    256,
                )
                .await?;
            ensure!(!page.is_empty(), BAD_BATCH);
            let mut ids = Vec::new();
            for event in page {
                ensure!(
                    event.sequence_no > cursor && event.sequence_no <= latest.through_sequence_no,
                    BAD_BATCH
                );
                cursor = event.sequence_no;
                match event.event_kind {
                    RuntimeEventKind::ModelCallStarted
                    | RuntimeEventKind::ModelCallCompleted
                    | RuntimeEventKind::ToolCallRequested
                    | RuntimeEventKind::ToolCallStarted
                    | RuntimeEventKind::ApprovalRequired => ids.push(event.event_id),
                    RuntimeEventKind::AssistantTurnCompleted
                    | RuntimeEventKind::AssistantTurnFailed
                    | RuntimeEventKind::AssistantTurnInterrupted
                    | RuntimeEventKind::TurnCancelled
                    | RuntimeEventKind::UserPromptSubmitted => anyhow::bail!("turn.terminal_lost"),
                    _ => {}
                }
            }
            let records = store.materialize_session_events_by_ids(id, &ids).await?;
            ensure!(
                records.iter().map(|event| &event.event_id).eq(&ids),
                BAD_BATCH
            );
            events.extend(records);
        }
        let mut started = None;
        let mut completed_call = false;
        let mut checkpoint = None;
        let mut batches = Vec::new();
        let mut requested = None;
        let mut required = false;
        for event in &events {
            ensure!(event.session_id == session.session_id, BAD_BATCH);
            match event.event_kind {
                RuntimeEventKind::ModelCallStarted => {
                    let call: ModelCallStartedPayload = decode(event)?;
                    ensure!(call.task_id == task_id && !required, BAD_BATCH);
                    started = Some(call);
                    completed_call = false;
                }
                RuntimeEventKind::ModelCallCompleted => {
                    let batch: ToolBatchCompletion = decode(event)?;
                    let completed = batch.completion;
                    checkpoint = batch.approval_resume;
                    ensure!(
                        completed.task_id == task_id
                            && started.is_some()
                            && !completed_call
                            && completed.outcome == "TOOL_CALLS"
                            && !completed.tool_input_digests.is_empty()
                            && !required,
                        BAD_BATCH
                    );
                    batches.push(completed);
                    completed_call = true;
                }
                RuntimeEventKind::ToolCallRequested => {
                    let Some((resolution, tool)) = approval else {
                        continue;
                    };
                    let call: ToolCallRequestedPayload = decode(event)?;
                    ensure!(
                        completed_call
                            && !required
                            && call.task_id == task_id
                            && call.turn_id == task.turn_id,
                        BAD_BATCH
                    );
                    if call.tool_call_id == resolution.tool_call_id {
                        ensure!(
                            requested.is_none()
                                && !required
                                && call.tool_name == tool.tool_name
                                && call
                                    .provider_tool_call_id
                                    .as_ref()
                                    .unwrap_or(&call.tool_call_id)
                                    == &tool.tool_call_id,
                            BAD_BATCH
                        );
                        requested = Some(call);
                    }
                }
                RuntimeEventKind::ApprovalRequired => {
                    let Some((resolution, _)) = approval else {
                        continue;
                    };
                    let approval: ApprovalRequiredPayload = decode(event)?;
                    if approval.approval_request_id == resolution.approval_request_id {
                        ensure!(
                            requested.is_some()
                                && !required
                                && approval.task_id == task_id
                                && approval.session_id == session.session_id.0.to_string()
                                && approval.turn_id == task.turn_id
                                && approval.tool_call_id == resolution.tool_call_id,
                            "approval.correlation.mismatch"
                        );
                        required = true;
                    } else {
                        ensure!(!required, BAD_BATCH);
                    }
                }
                RuntimeEventKind::ToolCallStarted if required => {
                    anyhow::bail!("approval.request.conflict")
                }
                _ => {}
            }
        }
        ensure!(required == approval.is_some() && completed_call, BAD_BATCH);
        Ok(Self {
            prompt_sequence: latest.prompt_sequence_no,
            batches,
            started: started.ok_or_else(|| anyhow!(BAD_ROUTE))?,
            checkpoint,
        })
    }

    pub fn route_scope(
        &self,
        turn: &TurnExecutionContext,
        session: &SessionRecord,
    ) -> Result<zen_agent_ports::ModelRouteScope> {
        let claim = turn
            .interaction_claim()
            .map(|claim| &claim.checkpoint.route);
        let profile = match &self.checkpoint {
            Some(saved) => {
                ensure!(
                    claim.is_none_or(|bound| bound.profile_id == saved.profile_id),
                    BAD_ROUTE
                );
                saved.profile_id.clone()
            }
            None => claim.and_then(|bound| bound.profile_id.clone()),
        };
        Ok(route_scope(session, profile))
    }

    pub async fn validate_prompt(
        &self,
        store: &dyn RuntimeEventStorePort,
        task: &TaskRecord,
    ) -> Result<()> {
        let events = store
            .list_session_events_after_bounded(
                &task.session_id,
                self.prompt_sequence.saturating_sub(1),
                1,
            )
            .await?;
        let event = events.first().ok_or_else(|| anyhow!(BAD_BATCH))?;
        ensure!(
            event.session_id == task.session_id
                && event.event_kind == RuntimeEventKind::UserPromptSubmitted
                && event.sequence_no == self.prompt_sequence,
            BAD_BATCH
        );
        let submitted: UserPromptSubmittedPayload = decode(event)?;
        ensure!(
            submitted.turn_id == task.turn_id && submitted.prompt_text == task.input_text,
            BAD_BATCH
        );
        Ok(())
    }
}

fn decode<T: serde::de::DeserializeOwned>(event: &RuntimeEventRecord) -> Result<T> {
    serde_json::from_str(&event.payload_json).map_err(|_| anyhow!(BAD_BATCH))
}

fn digest(call: &ModelToolCall) -> String {
    tool_input_digest(&call.tool_call_id, &call.tool_name, &call.arguments_json)
}

fn skipped(call: &ModelToolCall) -> ModelMessage {
    ModelMessage::tool(
        &call.tool_call_id,
        Some(call.tool_name.clone()),
        r#"{"status":"skipped","reason_code":"approval.batch_skipped"}"#,
    )
}

impl TurnJournal {
    // Completion events carry only input digests. Rebuild original order from
    // those digests, never from the order in which tools finished. A missing
    // or locally rewritten input is not safe to invent on restart.
    pub fn restore(
        &self,
        events: &[RuntimeEventRecord],
        mut history: ToolHistory,
        records: Vec<zen_agent_domain::ToolCallRecord>,
        plan: &mut ApprovedTurn,
        task: &TaskRecord,
    ) -> Result<()> {
        let approved = &plan.approved;
        let mut available = std::collections::HashMap::new();
        let mut messages = Vec::new();
        for event in events {
            history.append_batch(event.sequence_no, &mut messages);
            if messages.is_empty() {
                continue;
            }
            let mut batch = messages.drain(..);
            let assistant = batch.next().ok_or_else(|| anyhow!(BAD_BATCH))?;
            for (call, result) in assistant.tool_calls.into_iter().zip(batch) {
                ensure!(
                    available
                        .insert(digest(&call), (call, Some(result)))
                        .is_none(),
                    BAD_BATCH
                );
            }
        }
        for record in records {
            if record.lifecycle_state != zen_agent_domain::ToolCallLifecycleState::Denied {
                continue;
            }
            let Some(output) = record
                .output_json
                .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
            else {
                continue;
            };
            if output["reason_code"] != "approval.batch_skipped" || output["status"] != "skipped" {
                continue;
            }
            ensure!(
                record.task_id == task.task_id && record.session_id == task.session_id,
                BAD_BATCH
            );
            let call = ModelToolCall {
                tool_call_id: output["provider_tool_call_id"]
                    .as_str()
                    .ok_or_else(|| anyhow!(BAD_BATCH))?
                    .to_owned(),
                tool_name: record.tool_name,
                arguments_json: record.input_json,
            };
            ensure!(
                available.insert(digest(&call), (call, None)).is_none(),
                BAD_BATCH
            );
        }
        ensure!(
            available
                .insert(digest(approved), (approved.clone(), None))
                .is_none(),
            BAD_BATCH
        );
        for batch in &self.batches {
            let mut calls = Vec::new();
            let mut results = Vec::new();
            let mut pending = false;
            for key in &batch.tool_input_digests {
                let (call, result) = available.remove(key).ok_or_else(|| anyhow!(BAD_BATCH))?;
                if call.tool_call_id == approved.tool_call_id {
                    pending = true;
                } else if pending {
                    ensure!(result.is_none(), BAD_BATCH);
                } else {
                    results.push(result.unwrap_or_else(|| skipped(&call)));
                }
                calls.push(call);
            }
            messages.push(ModelMessage::assistant_tool_calls(calls));
            messages.extend(results);
        }
        ensure!(available.is_empty(), BAD_BATCH);
        plan.messages = messages;
        Ok(())
    }

    pub fn preflight(
        &self,
        model: &dyn ChatModelPort,
        turn: &TurnExecutionContext,
        task: &TaskRecord,
        session: &SessionRecord,
        max_steps: usize,
        approved: ModelToolCall,
    ) -> Result<ApprovedTurn> {
        validate_claim(turn, session, task)?;
        let route = resolve_route(model, turn, &self.started, self.checkpoint.as_ref())?;
        let saved = turn.take_interaction_approval_replay();
        ensure!(
            turn.interaction_claim().is_none() || saved.is_some(),
            BAD_BATCH
        );
        let (mut remaining, mut rejected) = self.step_limits(max_steps);
        let mut messages = Vec::new();
        if let Some(saved) = saved {
            ensure!(saved.tool_call_id == approved.tool_call_id, BAD_BATCH);
            remaining = remaining.min(saved.remaining_model_steps);
            rejected = rejected.max(saved.unknown_or_invisible_reject_count);
            messages = saved.messages;
        }
        ensure!(remaining > 0, "approval.model_steps_exhausted");
        Ok(ApprovedTurn {
            prompt_sequence: self.prompt_sequence,
            route,
            remaining_model_steps: remaining,
            unknown_or_invisible_reject_count: rejected,
            messages,
            approved,
        })
    }

    pub fn verify(&self, plan: &mut ApprovedTurn) -> Result<()> {
        plan.unknown_or_invisible_reject_count = self.verify_messages(
            &plan.messages,
            Some(&plan.approved),
            plan.unknown_or_invisible_reject_count,
        )?;
        Ok(())
    }

    fn step_limits(&self, max_steps: usize) -> (usize, u32) {
        let remaining = max_steps.saturating_sub(self.batches.len());
        match &self.checkpoint {
            Some(saved) => (
                remaining.min(saved.remaining_model_steps),
                saved.unknown_or_invisible_reject_count,
            ),
            None => (remaining, 0),
        }
    }

    pub async fn resume_interaction(
        store: &dyn RuntimeEventStorePort,
        model: &dyn ChatModelPort,
        session: &SessionRecord,
        task: &TaskRecord,
        turn: &TurnExecutionContext,
        result: ModelMessage,
        max_steps: usize,
    ) -> Result<ResumedExchanges> {
        validate_claim(turn, session, task)?;
        let claim = turn.interaction_claim().ok_or_else(|| anyhow!(BAD_BATCH))?;
        let saved = &claim.checkpoint;
        let journal = Self::read(store, session, task, None).await?;
        journal.validate_prompt(store, task).await?;
        journal.route_scope(turn, session)?;
        let route = resolve_route(model, turn, &journal.started, journal.checkpoint.as_ref())?;
        let (remaining, rejected) = journal.step_limits(max_steps);
        let remaining_model_steps = remaining.min(saved.remaining_model_steps);
        ensure!(
            remaining_model_steps > 0,
            "interaction.model_steps_exhausted"
        );
        let prompt = saved
            .messages
            .iter()
            .rposition(|message| message.role == ModelMessageRole::User)
            .ok_or_else(|| anyhow!(BAD_BATCH))?;
        ensure!(saved.messages[prompt].content == task.input_text, BAD_BATCH);
        let mut messages = saved.messages[prompt + 1..].to_vec();
        let batch = saved.batch(
            claim.interaction.kind,
            &claim.interaction.binding.tool_call_id,
        )?;
        messages.extend(batch.complete(result)?);
        let unknown_or_invisible_reject_count = journal.verify_messages(
            &messages,
            None,
            rejected.max(saved.unknown_or_invisible_reject_count),
        )?;
        Ok(ResumedExchanges {
            prompt_sequence: journal.prompt_sequence,
            route,
            remaining_model_steps,
            unknown_or_invisible_reject_count,
            messages,
        })
    }

    fn verify_messages(
        &self,
        exchanges: &[ModelMessage],
        pending: Option<&ModelToolCall>,
        prior_rejects: u32,
    ) -> Result<u32> {
        let mut messages = exchanges.iter().peekable();
        let mut seen = std::collections::HashSet::new();
        let mut rejects = 0;
        for (index, batch) in self.batches.iter().enumerate() {
            let assistant = messages.next().ok_or_else(|| anyhow!(BAD_BATCH))?;
            let calls = &assistant.tool_calls;
            ensure!(
                assistant.role == ModelMessageRole::Assistant
                    && assistant.content.is_empty()
                    && calls
                        .iter()
                        .map(digest)
                        .eq(batch.tool_input_digests.iter().cloned())
                    && calls
                        .iter()
                        .all(|call| valid_tool_call_id(&call.tool_call_id)
                            && seen.insert(&call.tool_call_id)),
                BAD_BATCH
            );
            let completed = if let Some(call_to_approve) =
                pending.filter(|_| index + 1 == self.batches.len())
            {
                calls
                    .iter()
                    .position(|call| {
                        call.tool_call_id == call_to_approve.tool_call_id
                            && call.tool_name == call_to_approve.tool_name
                    })
                    .ok_or_else(|| anyhow!(BAD_BATCH))?
            } else {
                calls.len()
            };
            let mut expected = calls[..completed]
                .iter()
                .map(|call| (call.tool_call_id.as_str(), call.tool_name.as_str()))
                .collect::<std::collections::HashMap<_, _>>();
            while let Some(result) = messages.next_if(|m| m.role == ModelMessageRole::Tool) {
                let id = result
                    .tool_call_id
                    .as_deref()
                    .ok_or_else(|| anyhow!(BAD_BATCH))?;
                let name = expected.remove(id).ok_or_else(|| anyhow!(BAD_BATCH))?;
                ensure!(
                    result
                        .tool_name
                        .as_deref()
                        .is_none_or(|actual| actual == name)
                        && result.tool_calls.is_empty(),
                    BAD_BATCH
                );
                if serde_json::from_str::<serde_json::Value>(&result.content)
                    .is_ok_and(|output| output["error"] == "unknown_or_invisible_tool")
                {
                    rejects += 1;
                }
            }
            ensure!(expected.is_empty(), BAD_BATCH);
        }
        ensure!(messages.next().is_none(), BAD_BATCH);
        let total = prior_rejects.max(rejects);
        ensure!(total <= UNKNOWN_OR_INVISIBLE_TOOL_RETRY_BUDGET, BAD_BATCH);
        Ok(total)
    }
}

fn route_scope(
    session: &SessionRecord,
    profile_id: Option<String>,
) -> zen_agent_ports::ModelRouteScope {
    zen_agent_ports::ModelRouteScope {
        session_id: Some(session.session_id.0.to_string()),
        project_id: session.project_id.map(|project| project.0.to_string()),
        profile_id,
    }
}

impl ApprovedTurn {
    pub fn route_scope(&self, session: &SessionRecord) -> zen_agent_ports::ModelRouteScope {
        route_scope(session, self.route.identity.profile_id.clone())
    }

    pub fn messages(&self) -> &[ModelMessage] {
        &self.messages
    }

    pub fn needs_restore(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn complete(self, result: ModelMessage) -> Result<ResumedExchanges> {
        ensure!(
            result.role == ModelMessageRole::Tool
                && result.tool_call_id.as_ref() == Some(&self.approved.tool_call_id)
                && result.tool_name.as_ref() == Some(&self.approved.tool_name),
            BAD_BATCH
        );
        let mut messages = self.messages;
        let batch = messages
            .iter()
            .rposition(|m| m.role == ModelMessageRole::Assistant)
            .ok_or_else(|| anyhow!(BAD_BATCH))?;
        let mut results = messages.split_off(batch + 1);
        results.push(result);
        let ordered = messages[batch]
            .tool_calls
            .iter()
            .map(|call| {
                results
                    .iter()
                    .position(|result| result.tool_call_id.as_ref() == Some(&call.tool_call_id))
                    .map(|index| results.swap_remove(index))
                    .unwrap_or_else(|| skipped(call))
            })
            .collect::<Vec<_>>();
        ensure!(results.is_empty(), BAD_BATCH);
        messages.extend(ordered);
        Ok(ResumedExchanges {
            prompt_sequence: self.prompt_sequence,
            route: self.route,
            remaining_model_steps: self.remaining_model_steps,
            unknown_or_invisible_reject_count: self.unknown_or_invisible_reject_count,
            messages,
        })
    }
}
