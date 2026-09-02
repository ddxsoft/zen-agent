use anyhow::Result;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionResult, ModelMessage, SessionRecord, TaskEventRecord,
    TaskRecord, ToolNameProjectionSnapshot, ToolSpec,
};
use zen_agent_ports::ChatModelCapabilityMetadata;

use crate::{
    app::{
        core_types::PromptExecutionMode,
        services::{
            model_assistant_completion::{
                FinalAssistantCompletionInput, ModelAssistantCompletionRuntimePort,
                ModelAssistantCompletionService,
            },
            model_call_start::{
                ModelCallStartInput, ModelCallStartRuntimePort, ModelCallStartService,
            },
            model_completion_retry::{
                AcceptedModelAttempt, ModelCompletionReliabilityService, ModelCompletionRetryInput,
                ModelCompletionRetryRuntimePort,
            },
            model_loop_context::{
                ModelLoopContextRuntimePort, ModelLoopContextService, ModelLoopContextSignalInput,
            },
            model_loop_control::{
                ModelLoopControlRuntimePort, ModelLoopControlService, ModelLoopExhaustedInput,
            },
            model_tool_call::{
                LegacyModelToolCallsOutcome, ModelToolCallOutcomeService, ModelToolCallRuntimePort,
                ModelToolCallsOutcomeInput,
            },
        },
    },
    session::{
        api::SubmitPromptResult,
        cancellation::TurnExecutionContext,
        context_planning::{
            candidate::{refresh_seed_for_messages, ContextPlanningSeed},
            estimator::CharFallbackContextUnitEstimator,
        },
    },
};

pub(crate) struct ModelTurnLoopInput {
    pub turn_context: TurnExecutionContext,
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
    pub next_sequence_no: i64,
    pub prompt_mode: PromptExecutionMode,
    pub initial_completion: Option<ModelTurnLoopInitialCompletion>,
    pub approval_source: zen_agent_domain::ApprovalSource,
    pub max_model_tool_turns: usize,
    pub context_planning_seed: ContextPlanningSeed,
    pub context_evidence_base: Option<zen_agent_domain::ContextControlEvidenceV2>,
}

#[allow(dead_code)]
pub(crate) enum ModelTurnLoopInitialCompletion {
    ModelCall {
        metadata: ChatModelCapabilityMetadata,
        tools: Vec<ToolSpec>,
    },
    Completion {
        completion: ChatCompletionResult,
        request_tools: Vec<ToolSpec>,
        tool_name_projection: ToolNameProjectionSnapshot,
    },
}

pub(crate) trait ModelTurnLoopRuntimePort:
    ModelLoopContextRuntimePort
    + ModelCallStartRuntimePort
    + ModelCompletionRetryRuntimePort
    + ModelAssistantCompletionRuntimePort
    + ModelToolCallRuntimePort
    + ModelLoopControlRuntimePort
    + Sync
{
}

pub(crate) struct ModelTurnLoopService;

impl ModelTurnLoopService {
    pub(crate) async fn execute_model_turn_loop<R>(
        runtime: &R,
        input: ModelTurnLoopInput,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<SubmitPromptResult>
    where
        R: ModelTurnLoopRuntimePort + ?Sized,
    {
        let ModelTurnLoopInput {
            turn_context,
            session,
            mut executing_task,
            mut messages,
            mut next_sequence_no,
            prompt_mode,
            mut initial_completion,
            approval_source,
            max_model_tool_turns,
            mut context_planning_seed,
            context_evidence_base,
        } = input;
        let mut unknown_or_invisible_reject_count = 0u32;
        let mut reduction_request_tools = Vec::new();
        let max_model_tool_turns = max_model_tool_turns.max(1);

        for turn_index in 0..max_model_tool_turns {
            turn_context.checkpoint()?;
            if turn_index > 0 {
                let applied_reduction =
                    ModelLoopContextService::emit_repeated_model_loop_context_signal(
                        runtime,
                        ModelLoopContextSignalInput {
                            session: session.clone(),
                            executing_task: executing_task.clone(),
                            messages: messages.clone(),
                            request_tools: reduction_request_tools.clone(),
                        },
                        &mut next_sequence_no,
                    )
                    .await?;
                messages = applied_reduction.messages;
            }
            context_planning_seed = refresh_seed_for_messages(
                &context_planning_seed,
                &messages,
                &CharFallbackContextUnitEstimator,
            );

            let (completion, request_tools, tool_name_projection) = if turn_index == 0 {
                match initial_completion.take() {
                    Some(ModelTurnLoopInitialCompletion::Completion {
                        completion,
                        request_tools,
                        tool_name_projection,
                    }) => (completion, request_tools, tool_name_projection),
                    Some(ModelTurnLoopInitialCompletion::ModelCall { metadata, tools }) => {
                        let accepted = Self::execute_model_completion_with_reactive_retry(
                            runtime,
                            &turn_context,
                            &session,
                            &executing_task,
                            &messages,
                            task_events,
                            &mut next_sequence_no,
                            metadata,
                            tools,
                            &context_planning_seed,
                            &context_evidence_base,
                        )
                        .await?;
                        (
                            accepted.completion,
                            accepted.request_tools,
                            accepted.tool_name_projection,
                        )
                    }
                    None => {
                        let accepted = Self::prepare_and_execute_model_completion(
                            runtime,
                            &turn_context,
                            &session,
                            &executing_task,
                            &messages,
                            task_events,
                            &mut next_sequence_no,
                            prompt_mode,
                            &context_planning_seed,
                            &context_evidence_base,
                        )
                        .await?;
                        (
                            accepted.completion,
                            accepted.request_tools,
                            accepted.tool_name_projection,
                        )
                    }
                }
            } else {
                let accepted = Self::prepare_and_execute_model_completion(
                    runtime,
                    &turn_context,
                    &session,
                    &executing_task,
                    &messages,
                    task_events,
                    &mut next_sequence_no,
                    prompt_mode,
                    &context_planning_seed,
                    &context_evidence_base,
                )
                .await?;
                (
                    accepted.completion,
                    accepted.request_tools,
                    accepted.tool_name_projection,
                )
            };
            let visible_tool_names = Some(
                request_tools
                    .iter()
                    .map(|tool| tool.name.clone())
                    .collect::<Vec<_>>(),
            );
            let provider_callable_tool_names = Some(tool_name_projection.callable_wire_names());
            reduction_request_tools = request_tools.clone();

            match completion.outcome {
                ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
                    turn_context.checkpoint()?;
                    return ModelAssistantCompletionService::complete_final_assistant_model_turn(
                        runtime,
                        FinalAssistantCompletionInput::model_assistant(
                            turn_context,
                            session.clone(),
                            executing_task,
                            assistant_message.content,
                        ),
                        task_events,
                        &mut next_sequence_no,
                    )
                    .await;
                }
                ChatCompletionOutcome::ToolCalls { tool_calls } => {
                    turn_context.checkpoint()?;
                    match ModelToolCallOutcomeService::handle_model_tool_calls_outcome(
                        runtime,
                        ModelToolCallsOutcomeInput {
                            turn_context: turn_context.clone(),
                            session: session.clone(),
                            executing_task,
                            prompt_mode,
                            tool_calls,
                            approval_source,
                            visible_tool_names,
                            provider_callable_tool_names,
                            unknown_or_invisible_reject_count:
                                &mut unknown_or_invisible_reject_count,
                        },
                        task_events,
                        &mut messages,
                        &mut next_sequence_no,
                    )
                    .await?
                    {
                        LegacyModelToolCallsOutcome::Continue { task } => {
                            executing_task = task;
                        }
                        LegacyModelToolCallsOutcome::Complete(result) => return Ok(result),
                    }
                }
            }
        }

        ModelLoopControlService::fail_exhausted_model_tool_loop(
            runtime,
            ModelLoopExhaustedInput {
                turn_context,
                executing_task,
                max_model_tool_turns,
            },
            task_events,
        )
        .await?;
        unreachable!("model loop exhaustion service always returns an error")
    }

    async fn prepare_and_execute_model_completion<R>(
        runtime: &R,
        turn_context: &TurnExecutionContext,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        messages: &[ModelMessage],
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        prompt_mode: PromptExecutionMode,
        context_planning_seed: &ContextPlanningSeed,
        context_evidence_base: &Option<zen_agent_domain::ContextControlEvidenceV2>,
    ) -> Result<AcceptedModelAttempt>
    where
        R: ModelTurnLoopRuntimePort + ?Sized,
    {
        let outcome = ModelCallStartService::prepare_model_call_start(
            runtime,
            ModelCallStartInput {
                session: session.clone(),
                executing_task: executing_task.clone(),
                prompt_mode,
            },
            task_events,
            next_sequence_no,
        )
        .await?;
        Self::execute_model_completion_with_reactive_retry(
            runtime,
            turn_context,
            session,
            executing_task,
            messages,
            task_events,
            next_sequence_no,
            outcome.metadata,
            outcome.tools,
            context_planning_seed,
            context_evidence_base,
        )
        .await
    }

    async fn execute_model_completion_with_reactive_retry<R>(
        runtime: &R,
        turn_context: &TurnExecutionContext,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        messages: &[ModelMessage],
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        metadata: ChatModelCapabilityMetadata,
        tools: Vec<ToolSpec>,
        context_planning_seed: &ContextPlanningSeed,
        context_evidence_base: &Option<zen_agent_domain::ContextControlEvidenceV2>,
    ) -> Result<AcceptedModelAttempt>
    where
        R: ModelTurnLoopRuntimePort + ?Sized,
    {
        ModelCompletionReliabilityService::execute(
            runtime,
            ModelCompletionRetryInput {
                turn_context: turn_context.clone(),
                session: session.clone(),
                executing_task: executing_task.clone(),
                messages: messages.to_vec(),
                metadata,
                tools,
                context_planning_seed: context_planning_seed.clone(),
                context_evidence_base: context_evidence_base.clone(),
            },
            task_events,
            next_sequence_no,
        )
        .await
    }
}
