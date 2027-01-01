use anyhow::{anyhow, Result};
use async_trait::async_trait;
use futures::StreamExt;
use zen_agent_domain::{
    InteractionBatch, ModelMessage, ModelToolCall, SessionRecord, TaskRecord,
    UNKNOWN_OR_INVISIBLE_TOOL_RETRY_BUDGET,
};

pub const DEFAULT_READONLY_TOOL_CONCURRENCY: usize = 4;

/// Pure read-only registered tools safe to execute in bounded parallel batches without
/// mutating workspace state or colliding on write locks.
pub fn is_parallel_read_only_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "native.fs.read"
            | "native.fs.list"
            | "native.fs.glob"
            | "native.fs.grep"
            | "native.git.status"
            | "native.git.log"
            | "native.git.diff"
            | "native.git.show"
            | "native.history.search"
            | "native.history.read"
            | "knowledge.search"
            | "knowledge.fetch"
            | "native.web.search"
            | "native.web.fetch"
    )
}

/// Executes a batch of independent read-only tool futures with bounded
/// concurrency while preserving exact input order in the returned vector.
pub async fn run_bounded_readonly_batch<I, F, Fut, O>(
    items: I,
    max_concurrency: usize,
    exec: F,
) -> Vec<O>
where
    I: IntoIterator,
    F: FnMut(I::Item) -> Fut,
    Fut: std::future::Future<Output = O>,
{
    let concurrency = max_concurrency.clamp(1, 8);
    futures::stream::iter(items)
        .map(exec)
        .buffered(concurrency)
        .collect()
        .await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolCallBatch {
    ParallelReadOnly(Vec<ModelToolCall>),
    Sequential(ModelToolCall),
}

/// Partitions a model tool-call turn into contiguous read-only parallel batches
/// (size >= 2) and sequential single calls, preserving exact original order.
pub fn partition_tool_call_batches(tool_calls: Vec<ModelToolCall>) -> Vec<ToolCallBatch> {
    let mut batches = Vec::new();
    let mut pending_readonly = Vec::new();
    let flush_readonly = |pending: &mut Vec<ModelToolCall>, out: &mut Vec<ToolCallBatch>| {
        if pending.len() >= 2 {
            out.push(ToolCallBatch::ParallelReadOnly(std::mem::take(pending)));
        } else if let Some(single) = pending.pop() {
            out.push(ToolCallBatch::Sequential(single));
        }
    };
    for tc in tool_calls {
        if is_parallel_read_only_tool(&tc.tool_name) {
            pending_readonly.push(tc);
        } else {
            flush_readonly(&mut pending_readonly, &mut batches);
            batches.push(ToolCallBatch::Sequential(tc));
        }
    }
    flush_readonly(&mut pending_readonly, &mut batches);
    batches
}

tokio::task_local! {
    pub(crate) static PREFETCHED_READONLY_TOOL_RESULT: std::cell::RefCell<
        Option<(String, String, std::result::Result<zen_agent_ports::ToolExecutionResult, String>)>
    >;
}

pub(crate) fn has_prefetched_readonly_result(tool_name: &str, input_json: &str) -> bool {
    PREFETCHED_READONLY_TOOL_RESULT
        .try_with(|cell| {
            cell.borrow()
                .as_ref()
                .is_some_and(|(name, input, _)| name == tool_name && input == input_json)
        })
        .unwrap_or(false)
}

pub(crate) fn take_prefetched_readonly_result(
    tool_name: &str,
    input_json: &str,
) -> Option<anyhow::Result<zen_agent_ports::ToolExecutionResult>> {
    PREFETCHED_READONLY_TOOL_RESULT
        .try_with(|cell| {
            let mut slot = cell.borrow_mut();
            let matches = slot
                .as_ref()
                .is_some_and(|(name, input, _)| name == tool_name && input == input_json);
            if matches {
                slot.take()
                    .map(|(_, _, res)| res.map_err(|msg| anyhow!(msg)))
            } else {
                None
            }
        })
        .ok()
        .flatten()
}

use crate::{
    app::core_types::{
        PromptExecutionMode, RegisteredToolCallAppOutcome, RegisteredToolExecutionOutcome,
    },
    session::api::SubmitPromptResult,
    task::snapshot::ApprovalRequestSnapshot,
};
use zen_agent_domain::TaskEventRecord;

pub(crate) enum LegacyModelToolCallsOutcome {
    Continue { task: TaskRecord },
    Complete(SubmitPromptResult),
}

// Keep the public completion event readable by existing consumers. These
// private fields let a restarted turn enforce its original dispatch limits.
#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct ToolBatchCompletion {
    #[serde(flatten)]
    pub completion: zen_agent_domain::ModelCallCompletedPayload,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_resume: Option<ApprovalResumeCheckpoint>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct ApprovalResumeCheckpoint {
    pub remaining_model_steps: usize,
    pub unknown_or_invisible_reject_count: u32,
    pub route_id: String,
    pub profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_fingerprint: Option<String>,
    // None is an old dispatch that did not track automatic-source dependencies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copied_sources: Option<Vec<String>>,
}

pub(crate) struct ModelToolCallsOutcomeInput<'a> {
    pub turn_context: crate::session::cancellation::TurnExecutionContext,
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub prompt_mode: PromptExecutionMode,
    pub tool_calls: Vec<ModelToolCall>,
    pub reasoning_content: Option<String>,
    pub approval_source: zen_agent_domain::ApprovalSource,
    pub visible_tool_names: Option<Vec<String>>,
    pub provider_callable_tool_names: Option<Vec<String>>,
    pub unknown_or_invisible_reject_count: &'a mut u32,
    pub remaining_model_steps: usize,
}

pub(crate) struct ModelToolCallsExecutionInput<'a> {
    pub turn_context: crate::session::cancellation::TurnExecutionContext,
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub tool_calls: Vec<ModelToolCall>,
    pub reasoning_content: Option<String>,
    pub approval_source: zen_agent_domain::ApprovalSource,
    pub visible_tool_names: Option<Vec<String>>,
    pub provider_callable_tool_names: Option<Vec<String>>,
    pub unknown_or_invisible_reject_count: &'a mut u32,
    pub remaining_model_steps: usize,
}

pub(crate) enum ModelToolCallsFailFastDecision {
    Ready,
    FailTask { reason: &'static str },
}

pub(crate) struct ModelToolCallOutcomeOrchestrator;

#[async_trait]
pub(crate) trait ModelToolCallRuntimePort: Sync {
    async fn record_approval_batch_skips(
        &self,
        task: &TaskRecord,
        skipped: &[ModelToolCall],
    ) -> Result<()>;

    async fn handle_interaction_batch(
        &self,
        turn: &crate::session::cancellation::TurnExecutionContext,
        session: &SessionRecord,
        task: &TaskRecord,
        batch: &InteractionBatch,
        messages: &[ModelMessage],
        next_sequence_no: i64,
        approval_source: zen_agent_domain::ApprovalSource,
        remaining_model_steps: usize,
        unknown_or_invisible_reject_count: u32,
    ) -> Result<std::result::Result<SubmitPromptResult, ModelMessage>>;

    async fn fail_model_tool_calls_task(
        &self,
        turn_context: &crate::session::cancellation::TurnExecutionContext,
        executing_task: TaskRecord,
        reason: &'static str,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<()>;

    async fn record_model_tool_calls_completed(
        &self,
        input: &ModelToolCallsOutcomeInput<'_>,
        next_sequence_no: &mut i64,
    ) -> Result<()>;

    async fn execute_model_requested_tool_call(
        &self,
        session: SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        tool_call: ModelToolCall,
        next_sequence_no: i64,
        approval_source: zen_agent_domain::ApprovalSource,
        visible_tool_names: Option<Vec<String>>,
        provider_callable_tool_names: Option<Vec<String>>,
    ) -> Result<RegisteredToolCallAppOutcome>;

    async fn execute_spawn_batch(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        calls: Vec<ModelToolCall>,
        visible_names: &[String],
    ) -> Result<Vec<ModelMessage>>;

    async fn prefetch_readonly_tool_calls(
        &self,
        _turn_context: &crate::session::cancellation::TurnExecutionContext,
        _session: &SessionRecord,
        _executing_task: &TaskRecord,
        _tool_calls: &[ModelToolCall],
        _visible_tool_names: Option<&[String]>,
    ) -> Vec<Option<std::result::Result<zen_agent_ports::ToolExecutionResult, String>>> {
        vec![None; _tool_calls.len()]
    }
}

pub(crate) struct ModelToolCallOutcomeService;

impl ModelToolCallOutcomeService {
    pub(crate) async fn handle_model_tool_calls_outcome<R>(
        runtime: &R,
        input: ModelToolCallsOutcomeInput<'_>,
        task_events: &mut Vec<TaskEventRecord>,
        messages: &mut Vec<ModelMessage>,
        next_sequence_no: &mut i64,
    ) -> Result<LegacyModelToolCallsOutcome>
    where
        R: ModelToolCallRuntimePort + ?Sized,
    {
        Self::fail_fast_model_tool_calls_outcome(runtime, &input, task_events, next_sequence_no)
            .await?;
        let ModelToolCallsOutcomeInput {
            turn_context,
            session,
            executing_task,
            prompt_mode: _,
            tool_calls,
            reasoning_content,
            approval_source,
            visible_tool_names,
            provider_callable_tool_names,
            unknown_or_invisible_reject_count,
            remaining_model_steps,
        } = input;
        Self::execute_model_tool_calls_until_blocked(
            runtime,
            ModelToolCallsExecutionInput {
                turn_context,
                session,
                executing_task,
                tool_calls,
                reasoning_content,
                approval_source,
                visible_tool_names,
                provider_callable_tool_names,
                unknown_or_invisible_reject_count,
                remaining_model_steps,
            },
            task_events,
            messages,
            next_sequence_no,
        )
        .await
    }

    async fn execute_model_tool_calls_until_blocked<R>(
        runtime: &R,
        input: ModelToolCallsExecutionInput<'_>,
        task_events: &mut Vec<TaskEventRecord>,
        messages: &mut Vec<ModelMessage>,
        next_sequence_no: &mut i64,
    ) -> Result<LegacyModelToolCallsOutcome>
    where
        R: ModelToolCallRuntimePort + ?Sized,
    {
        let ModelToolCallsExecutionInput {
            turn_context,
            session,
            mut executing_task,
            tool_calls,
            reasoning_content,
            approval_source,
            visible_tool_names,
            provider_callable_tool_names,
            unknown_or_invisible_reject_count,
            remaining_model_steps,
        } = input;
        // The declared tools and incoming names are both canonical here. Select
        // the interactive call before either the serial or read-only paths run.
        let interaction_batch = InteractionBatch::select(&tool_calls, |call| {
            matches!(call.tool_name.as_str(), "ask_user_question" | "plan.submit")
                && visible_tool_names
                    .as_ref()
                    .is_some_and(|tools| tools.contains(&call.tool_name))
        })?;
        messages.push(ModelMessage::assistant_tool_calls_with_reasoning(
            tool_calls.clone(),
            reasoning_content,
        ));
        if let Some(batch) = interaction_batch {
            return match runtime
                .handle_interaction_batch(
                    &turn_context,
                    &session,
                    &executing_task,
                    &batch,
                    messages,
                    *next_sequence_no,
                    approval_source,
                    remaining_model_steps,
                    *unknown_or_invisible_reject_count,
                )
                .await?
            {
                Ok(result) => Ok(LegacyModelToolCallsOutcome::Complete(result)),
                Err(message) => {
                    messages.extend(batch.complete(message)?);
                    Ok(LegacyModelToolCallsOutcome::Continue {
                        task: executing_task,
                    })
                }
            };
        }
        let mut batches = partition_tool_call_batches(tool_calls)
            .into_iter()
            .peekable();
        while let Some(batch) = batches.next() {
            let (batch_calls, prefetched) = match batch {
                // Only adjacent spawns can share a review window. A read, write,
                // wait or cancellation between them must observe normal ordering.
                ToolCallBatch::Sequential(first) if first.tool_name == "native.agent.spawn" => {
                    let mut calls = vec![first];
                    while let Some(ToolCallBatch::Sequential(call)) = batches.next_if(|batch| {
                        matches!(batch, ToolCallBatch::Sequential(next) if next.tool_name == "native.agent.spawn")
                    }) {
                        calls.push(call);
                    }
                    messages.extend(
                        runtime
                            .execute_spawn_batch(
                                &session,
                                &executing_task,
                                calls,
                                visible_tool_names.as_deref().unwrap_or_default(),
                            )
                            .await?,
                    );
                    continue;
                }
                ToolCallBatch::ParallelReadOnly(calls) => {
                    let results = runtime
                        .prefetch_readonly_tool_calls(
                            &turn_context,
                            &session,
                            &executing_task,
                            &calls,
                            visible_tool_names.as_deref(),
                        )
                        .await;
                    (calls, results)
                }
                ToolCallBatch::Sequential(single) => (vec![single], vec![None]),
            };
            for (tool_call, maybe_res) in batch_calls.into_iter().zip(prefetched.into_iter()) {
                let provider_call_id = tool_call.tool_call_id.clone();
                let prefetched_entry = maybe_res.map(|res| {
                    (
                        tool_call.tool_name.clone(),
                        tool_call.arguments_json.clone(),
                        res,
                    )
                });
                let call_fut = runtime.execute_model_requested_tool_call(
                    session.clone(),
                    executing_task.clone(),
                    task_events,
                    tool_call,
                    *next_sequence_no,
                    approval_source,
                    visible_tool_names.clone(),
                    provider_callable_tool_names.clone(),
                );
                let outcome = match prefetched_entry {
                    Some(entry) => {
                        PREFETCHED_READONLY_TOOL_RESULT
                            .scope(std::cell::RefCell::new(Some(entry)), call_fut)
                            .await?
                    }
                    None => call_fut.await?,
                };
                match outcome {
                    RegisteredToolCallAppOutcome::Executed(outcome) => {
                        if outcome.is_unknown_or_invisible_reject {
                            *unknown_or_invisible_reject_count += 1;
                            if *unknown_or_invisible_reject_count
                                > UNKNOWN_OR_INVISIBLE_TOOL_RETRY_BUDGET
                            {
                                const REASON: &str =
                                    "unknown_or_invisible_tool: not a visible tool (retry budget exceeded)";
                                if !turn_context.try_claim_terminal(
                                    crate::session::cancellation::TurnTerminalOutcome::Failed,
                                ) {
                                    return Err(anyhow!("turn.terminal_lost"));
                                }
                                runtime
                                    .fail_model_tool_calls_task(
                                        &turn_context,
                                        executing_task,
                                        REASON,
                                        task_events,
                                    )
                                    .await
                                    .inspect_err(|_| turn_context.quarantine())?;
                                return Err(anyhow!(REASON));
                            }
                        }
                        ModelToolCallOutcomeOrchestrator::apply_executed_model_tool_call_outcome(
                            &mut executing_task,
                            messages,
                            next_sequence_no,
                            outcome,
                        );
                    }
                    RegisteredToolCallAppOutcome::WaitingApproval(approval) => {
                        // Keep only the live exchanges. Sources, historical messages and
                        // permissions must be resolved again by the continuation.
                        let active = messages
                            .iter()
                            .rposition(|message| {
                                message.role == zen_agent_domain::ModelMessageRole::User
                            })
                            .ok_or_else(|| anyhow!("approval.batch_mismatch"))?;
                        let live = &messages[active + 1..];
                        let calls = &live
                            .iter()
                            .rev()
                            .find(|m| !m.tool_calls.is_empty())
                            .ok_or_else(|| anyhow!("approval.batch_mismatch"))?
                            .tool_calls;
                        let pending = calls
                            .iter()
                            .position(|call| call.tool_call_id == provider_call_id)
                            .ok_or_else(|| anyhow!("approval.batch_mismatch"))?;
                        runtime
                            .record_approval_batch_skips(&executing_task, &calls[pending + 1..])
                            .await?;
                        turn_context.save_interaction_approval_replay(
                            crate::session::cancellation::InteractionApprovalReplay {
                                messages: live.to_vec(),
                                tool_call_id: provider_call_id,
                                remaining_model_steps,
                                unknown_or_invisible_reject_count:
                                    *unknown_or_invisible_reject_count,
                            },
                        );
                        let turn_id = executing_task.turn_id.clone();
                        return Ok(ModelToolCallOutcomeOrchestrator::complete_waiting_approval(
                            &session,
                            *next_sequence_no,
                            approval,
                            turn_id,
                        ));
                    }
                }
            }
        }
        Ok(LegacyModelToolCallsOutcome::Continue {
            task: executing_task,
        })
    }

    async fn fail_fast_model_tool_calls_outcome<R>(
        runtime: &R,
        input: &ModelToolCallsOutcomeInput<'_>,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
    ) -> Result<()>
    where
        R: ModelToolCallRuntimePort + ?Sized,
    {
        match ModelToolCallOutcomeOrchestrator::evaluate_tool_calls_fail_fast(
            input.prompt_mode,
            &input.tool_calls,
        ) {
            ModelToolCallsFailFastDecision::Ready => {}
            ModelToolCallsFailFastDecision::FailTask { reason } => {
                let turn_context = &input.turn_context;
                if !turn_context
                    .try_claim_terminal(crate::session::cancellation::TurnTerminalOutcome::Failed)
                {
                    return Err(anyhow!("turn.terminal_lost"));
                }
                runtime
                    .fail_model_tool_calls_task(
                        turn_context,
                        input.executing_task.clone(),
                        reason,
                        task_events,
                    )
                    .await
                    .inspect_err(|_| turn_context.quarantine())?;
                return Err(anyhow!(reason));
            }
        }
        runtime
            .record_model_tool_calls_completed(input, next_sequence_no)
            .await
    }
}

impl ModelToolCallOutcomeOrchestrator {
    pub(crate) fn evaluate_tool_calls_fail_fast(
        prompt_mode: PromptExecutionMode,
        tool_calls: &[ModelToolCall],
    ) -> ModelToolCallsFailFastDecision {
        if prompt_mode == PromptExecutionMode::DraftOnlyNoTools {
            return ModelToolCallsFailFastDecision::FailTask {
                reason: "draft resume does not allow model tool calls",
            };
        }
        if tool_calls.is_empty() {
            return ModelToolCallsFailFastDecision::FailTask {
                reason: "model returned empty tool call list",
            };
        }
        // Reject the entire batch before either the serial or parallel dispatcher
        // can execute an operation whose result cannot be paired unambiguously.
        let mut seen = std::collections::HashSet::with_capacity(tool_calls.len());
        if tool_calls.iter().any(|call| {
            !crate::session::workflow::tool_history::valid_tool_call_id(&call.tool_call_id)
                || !seen.insert(call.tool_call_id.as_str())
        }) {
            return ModelToolCallsFailFastDecision::FailTask {
                reason: "model returned invalid or duplicate tool call ids",
            };
        }
        ModelToolCallsFailFastDecision::Ready
    }

    pub(crate) fn apply_executed_model_tool_call_outcome(
        executing_task: &mut TaskRecord,
        messages: &mut Vec<ModelMessage>,
        next_sequence_no: &mut i64,
        outcome: RegisteredToolExecutionOutcome,
    ) {
        *next_sequence_no = outcome.next_sequence_no;
        *executing_task = outcome.task;
        messages.push(outcome.tool_result_message);
    }

    pub(crate) fn complete_waiting_approval(
        session: &SessionRecord,
        next_sequence_no: i64,
        approval: ApprovalRequestSnapshot,
        turn_id: String,
    ) -> LegacyModelToolCallsOutcome {
        LegacyModelToolCallsOutcome::Complete(SubmitPromptResult {
            session_id: session.session_id.0.to_string(),
            turn_id,
            lifecycle_state: session.lifecycle_state.as_str().to_owned(),
            workspace_id: session.workspace_id.clone(),
            assistant_text: String::new(),
            runtime_event_count: (next_sequence_no + 1) as usize,
            last_event_type: Some("ApprovalRequired".to_owned()),
            task_id: approval.task_id,
            task_lifecycle_state: "WAITING_APPROVAL".to_owned(),
            approval_request_id: Some(approval.approval_request_id),
            approval_request_state: Some(approval.approval_state),
            background_job_id: None,
            background_job_state: None,
        })
    }
}
