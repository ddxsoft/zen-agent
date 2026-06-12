use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionResult, ModelMessage, SessionRecord, TaskEventRecord,
    TaskRecord, ToolSpec,
};
use zen_agent_ports::ChatModelCapabilityMetadata;

use crate::{
    app::{
        core_types::PromptExecutionMode,
        services::{
            model_loop_control::MAX_MODEL_TOOL_TURNS,
            model_tool_call::{LegacyModelToolCallsOutcome, ModelToolCallsOutcomeInput},
        },
    },
    session::api::SubmitPromptResult,
};

pub(crate) struct ModelTurnLoopInput {
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
    pub next_sequence_no: i64,
    pub prompt_mode: PromptExecutionMode,
    pub initial_completion: Option<ModelTurnLoopInitialCompletion>,
}

#[allow(dead_code)]
pub(crate) enum ModelTurnLoopInitialCompletion {
    ModelCall {
        metadata: ChatModelCapabilityMetadata,
        tools: Vec<ToolSpec>,
    },
    Completion(ChatCompletionResult),
}

#[async_trait(?Send)]
pub(crate) trait ModelTurnLoopRuntimePort {
    async fn emit_repeated_model_loop_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        messages: &[ModelMessage],
        next_sequence_no: &mut i64,
    ) -> Result<()>;

    async fn prepare_model_call_start(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        prompt_mode: PromptExecutionMode,
    ) -> Result<(ChatModelCapabilityMetadata, Vec<ToolSpec>)>;

    async fn execute_model_completion_with_reactive_retry(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        messages: &[ModelMessage],
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        tools: Vec<ToolSpec>,
    ) -> Result<ChatCompletionResult>;

    async fn complete_final_assistant_model_turn(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        assistant_text: String,
    ) -> Result<SubmitPromptResult>;

    async fn handle_model_tool_calls_outcome(
        &self,
        input: ModelToolCallsOutcomeInput,
        task_events: &mut Vec<TaskEventRecord>,
        messages: &mut Vec<ModelMessage>,
        next_sequence_no: &mut i64,
    ) -> Result<LegacyModelToolCallsOutcome>;

    async fn fail_exhausted_model_tool_loop(
        &self,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<SubmitPromptResult>;
}

pub(crate) struct ModelTurnLoopService;

impl ModelTurnLoopService {
    pub(crate) async fn execute_model_turn_loop<R>(
        runtime: &R,
        input: ModelTurnLoopInput,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<SubmitPromptResult>
    where
        R: ModelTurnLoopRuntimePort,
    {
        let ModelTurnLoopInput {
            session,
            mut executing_task,
            mut messages,
            mut next_sequence_no,
            prompt_mode,
            mut initial_completion,
        } = input;

        for turn_index in 0..MAX_MODEL_TOOL_TURNS {
            if turn_index > 0 {
                runtime
                    .emit_repeated_model_loop_context_signal(
                        &session,
                        &executing_task,
                        &messages,
                        &mut next_sequence_no,
                    )
                    .await?;
            }

            let completion = if turn_index == 0 {
                match initial_completion.take() {
                    Some(ModelTurnLoopInitialCompletion::Completion(completion)) => completion,
                    Some(ModelTurnLoopInitialCompletion::ModelCall { metadata, tools }) => {
                        runtime
                            .execute_model_completion_with_reactive_retry(
                                &session,
                                &executing_task,
                                task_events,
                                &messages,
                                &mut next_sequence_no,
                                &metadata,
                                tools,
                            )
                            .await?
                    }
                    None => {
                        let (metadata, tools) = runtime
                            .prepare_model_call_start(
                                &session,
                                &executing_task,
                                task_events,
                                &mut next_sequence_no,
                                prompt_mode,
                            )
                            .await?;
                        runtime
                            .execute_model_completion_with_reactive_retry(
                                &session,
                                &executing_task,
                                task_events,
                                &messages,
                                &mut next_sequence_no,
                                &metadata,
                                tools,
                            )
                            .await?
                    }
                }
            } else {
                let (metadata, tools) = runtime
                    .prepare_model_call_start(
                        &session,
                        &executing_task,
                        task_events,
                        &mut next_sequence_no,
                        prompt_mode,
                    )
                    .await?;
                runtime
                    .execute_model_completion_with_reactive_retry(
                        &session,
                        &executing_task,
                        task_events,
                        &messages,
                        &mut next_sequence_no,
                        &metadata,
                        tools,
                    )
                    .await?
            };

            match completion.outcome {
                ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
                    return runtime
                        .complete_final_assistant_model_turn(
                            &session,
                            executing_task,
                            task_events,
                            &mut next_sequence_no,
                            assistant_message.content,
                        )
                        .await;
                }
                ChatCompletionOutcome::ToolCalls { tool_calls } => {
                    match runtime
                        .handle_model_tool_calls_outcome(
                            ModelToolCallsOutcomeInput {
                                session: session.clone(),
                                executing_task,
                                prompt_mode,
                                tool_calls,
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

        runtime
            .fail_exhausted_model_tool_loop(executing_task, task_events)
            .await
    }
}
