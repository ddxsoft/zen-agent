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
    pub unknown_or_invisible_reject_count: u32,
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

#[async_trait::async_trait]
pub(crate) trait ModelTurnLoopRuntimePort:
    ModelLoopContextRuntimePort
    + ModelCallStartRuntimePort
    + ModelCompletionRetryRuntimePort
    + ModelAssistantCompletionRuntimePort
    + ModelToolCallRuntimePort
    + ModelLoopControlRuntimePort
    + Sync
{
    async fn verify_research_report(
        &self,
        _session: &SessionRecord,
        _task: &TaskRecord,
        _turn: &TurnExecutionContext,
        _draft: &str,
    ) -> Option<std::result::Result<String, zen_agent_domain::RetrievalError>> {
        None
    }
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
            mut unknown_or_invisible_reject_count,
            mut context_planning_seed,
            context_evidence_base,
        } = input;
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
                    if let Some(mut verified) = runtime.verify_research_report(
                        &session, &executing_task, &turn_context, &assistant_message.content,
                    ).await {
                        if verified.as_ref().is_err_and(|error| error.reason_code() == "research.citation_invalid")
                            && turn_index + 1 < max_model_tool_turns
                        {
                            messages.push(ModelMessage::user(
                                "Submit the research report as JSON with claims, conflicts, and gaps. Cite only visible evidence identifiers and exact UTF-8 byte ranges. Move unsupported facts to gaps.",
                            ));
                            let seed = refresh_seed_for_messages(
                                &context_planning_seed, &messages, &CharFallbackContextUnitEstimator,
                            );
                            if let Ok(repaired) = Self::prepare_and_execute_model_completion(
                                runtime, &turn_context, &session, &executing_task, &messages,
                                task_events, &mut next_sequence_no, PromptExecutionMode::DraftOnlyNoTools,
                                &seed, &context_evidence_base,
                            ).await {
                                if let ChatCompletionOutcome::FinalAssistantMessage { assistant_message } = repaired.completion.outcome {
                                    verified = runtime.verify_research_report(
                                        &session, &executing_task, &turn_context, &assistant_message.content,
                                    ).await.unwrap_or_else(|| Err(zen_agent_domain::RetrievalError::new("research.state_unavailable")));
                                }
                            }
                        }
                        turn_context.checkpoint()?;
                        let assistant_text = match verified {
                            Ok(report) => report,
                            Err(error) => {
                                let reason = match error.reason_code() {
                                    "research.citation_invalid" => "research.citation_invalid",
                                    "research.source_out_of_scope" => "research.source_out_of_scope",
                                    "research.deadline" => "research.deadline",
                                    _ => "research.state_unavailable",
                                };
                                anyhow::ensure!(
                                    turn_context.try_claim_terminal(crate::session::cancellation::TurnTerminalOutcome::Failed),
                                    "turn.terminal_lost"
                                );
                                if let Err(persist_error) = ModelLoopControlService::fail_model_loop_task(
                                    runtime, &turn_context, executing_task, reason, task_events,
                                ).await {
                                    turn_context.quarantine();
                                    return Err(persist_error);
                                }
                                return Err(error.into());
                            }
                        };
                        return ModelAssistantCompletionService::complete_final_assistant_model_turn(
                            runtime,
                            FinalAssistantCompletionInput::verified_research(
                                turn_context, session, executing_task, assistant_text,
                            ),
                            task_events,
                            &mut next_sequence_no,
                        ).await;
                    }
                    let assistant_text = if is_unfinished_final_answer(&assistant_message.content) {
                        messages.push(assistant_message);
                        messages.push(ModelMessage::user(
                            "Your previous response ended with an intention to write the answer. Finish the user-facing answer now. State the actual result directly, in the user's language. Do not include planning or call tools again.",
                        ));
                        context_planning_seed = refresh_seed_for_messages(
                            &context_planning_seed,
                            &messages,
                            &CharFallbackContextUnitEstimator,
                        );
                        let repaired = Self::prepare_and_execute_model_completion(
                            runtime,
                            &turn_context,
                            &session,
                            &executing_task,
                            &messages,
                            task_events,
                            &mut next_sequence_no,
                            PromptExecutionMode::DraftOnlyNoTools,
                            &context_planning_seed,
                            &context_evidence_base,
                        )
                        .await?;
                        turn_context.checkpoint()?;
                        match repaired.completion.outcome {
                            ChatCompletionOutcome::FinalAssistantMessage { assistant_message }
                                if !is_unfinished_final_answer(&assistant_message.content) =>
                            {
                                assistant_message.content
                            }
                            _ => {
                                ModelLoopControlService::fail_incomplete_final_answer(
                                    runtime,
                                    &turn_context,
                                    executing_task,
                                    task_events,
                                )
                                .await?;
                                unreachable!("incomplete final failure returns an error");
                            }
                        }
                    } else {
                        assistant_message.content
                    };
                    return ModelAssistantCompletionService::complete_final_assistant_model_turn(
                        runtime,
                        FinalAssistantCompletionInput::model_assistant(
                            turn_context,
                            session.clone(),
                            executing_task,
                            assistant_text,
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
                            remaining_model_steps: max_model_tool_turns - turn_index - 1,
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
                turn_context: turn_context.clone(),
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

fn is_unfinished_final_answer(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return true;
    }
    let last_sentence = trimmed
        .trim_end_matches(['.', '!', '?', '。', '！', '？', '…'])
        .rsplit(['.', '!', '?', '。', '！', '？', '\n'])
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_lowercase();
    let has_colon = last_sentence.contains(':') || last_sentence.contains('：');
    let ends_with_colon = last_sentence.ends_with(':') || last_sentence.ends_with('：');
    if (has_colon && !ends_with_colon) || last_sentence.chars().count() > 120 {
        return false;
    }
    [
        "let me write",
        "let me explain",
        "let me summarize",
        "let me provide",
        "i should now write",
        "i need to write",
        "now i can write",
        "i'll write",
        "i'll explain",
        "i'll summarize",
        "i will write",
        "i will explain",
        "我来解释",
        "我来总结",
        "我来写",
        "让我解释",
        "让我总结",
        "接下来我会解释",
        "下面我会说明",
    ]
    .iter()
    .any(|prefix| last_sentence.starts_with(prefix))
}

#[cfg(test)]
mod final_answer_tests {
    use super::is_unfinished_final_answer;

    #[test]
    fn unfinished_intentions_in_both_languages_need_repair() {
        assert!(is_unfinished_final_answer(
            "The command completed. Let me write a clear explanation."
        ));
        assert!(is_unfinished_final_answer("I'll explain..."));
        assert!(is_unfinished_final_answer("命令已经运行。我来解释一下……"));
        assert!(is_unfinished_final_answer("I'll explain:"));
        assert!(is_unfinished_final_answer("我来解释："));
        assert!(!is_unfinished_final_answer("答案是 27。"));
        assert!(!is_unfinished_final_answer(
            "I'll explain: the answer is 27."
        ));
    }
}
