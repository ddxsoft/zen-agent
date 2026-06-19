use anyhow::anyhow;
use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_core::ContextCompressionPolicy;
use zen_agent_domain::{
    ChatCompletionRequest, ChatCompletionResult, CompactionCheckpointRecord, CompressionLayer,
    HookLifecycleEvent, ModelMessage, ModelToolCall, NormalizedProviderError,
    ReactiveRetryAttemptRecordedPayload, RuntimeEventKind, RuntimeEventRecord, SessionId,
    SessionLifecycleState, SessionRecord, TaskEventRecord, TaskLifecycleState, TaskRecord,
};
use zen_agent_ports::{ChatModelCapabilityMetadata, ChatModelStream};

use crate::{
    app::{
        contracts::PromptSubmitExecutor,
        core_types::{
            ApprovalResponseResolution, ApprovedToolContinuationInput, ExecuteToolCallInput,
            PreparedBackgroundPromptSubmit, PreparedInlinePromptSubmit, PreparedModelCallStart,
            PreparedModelCompletionAttempt, PreparedModelCompletionAttemptResult,
            PreparedModelCompletionContinuation, PreparedModelPromptContext,
            PreparedModelPromptSubmit, PreparedPromptGuardInput, PreparedPromptGuardOutcome,
            PreparedSubmitEvidenceInput, PreparedSubmitEvidenceOutcome,
            PreparedSubmitPromptContextInput, PreparedSubmitPromptContextOutcome,
            PreparedSubmitSessionInput, PreparedSubmitSessionOutcome,
            PreparedSubmitSkillContextInput, PreparedSubmitUserPromptInput, PromptExecutionMode,
            RegisteredToolCallAppOutcome, RegisteredToolExecutionOutcome,
            RegisteredToolExecutionResult, RuntimeTaskTransitionOutcome, TaskExecutionState,
            TaskTransitionInput, TaskTransitionRecommendation, ToolCallExecutionOutcome,
            ToolExecutionAppOutcome, ToolTaskTransitionIntent,
        },
        services::{
            model_assistant_completion::{
                FinalAssistantCompletionInput, ModelAssistantCompletionRuntimePort,
                ModelAssistantCompletionService,
            },
            model_call_start::{
                ModelCallStartInput, ModelCallStartRuntimePort, ModelCallStartService,
            },
            model_chat_request::{
                ModelChatRequestEventRecorderPort, ModelChatRequestInput,
                ModelChatRequestRuntimePort, ModelChatRequestService,
            },
            model_completion_retry::{
                ModelCompletionRetryInput, ModelCompletionRetryRuntimePort,
                ModelCompletionRetryService,
            },
            model_loop_context::{
                ModelLoopContextRuntimePort, ModelLoopContextService, ModelLoopContextSignalInput,
            },
            model_loop_control::{
                ModelLoopControlRuntimePort, ModelLoopControlService, ModelLoopExhaustedInput,
            },
            model_tool_call::{
                LegacyModelToolCallsOutcome, ModelToolCallOutcomeService,
                ModelToolCallsOutcomeInput,
            },
            model_turn_loop::{
                ModelTurnLoopInitialCompletion, ModelTurnLoopInput, ModelTurnLoopRuntimePort,
                ModelTurnLoopService,
            },
        },
    },
    session::{
        api::SubmitPromptResult,
        workflow::{
            compression::{prepare_reactive_retry_compaction, PreparedReactiveRetryCompaction},
            llm_compaction_integration::{
                apply_llm_compaction_summary, ApplyLlmCompactionInput, StubLlmCompactionSummarizer,
            },
            prompt_execution::PromptExecutionWorkflow,
            replay::{load_or_rebuild_session_prompt_context, SessionPromptContext},
            skill_attachment::SkillAttachmentResolution,
            submit_prompt::{PromptAssemblyTrace, PromptPressureInput},
        },
    },
    task::workflow::tool_calls::ParsedToolPrompt,
};

use super::RuntimeArchitecture;

#[async_trait]
impl ModelChatRequestEventRecorderPort for RuntimeArchitecture {
    async fn append_model_chat_runtime_event(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(session_id, next_sequence_no, event_kind, payload_json)
            .await?;
        Ok(())
    }
}

#[async_trait]
impl ModelChatRequestRuntimePort for RuntimeArchitecture {
    fn model_supports_streaming(&self) -> bool {
        self.handles.chat_model.supports_streaming()
    }

    async fn complete_model_request(
        &self,
        request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        self.handles.chat_model.complete(request).await
    }

    async fn stream_model_request(
        &self,
        request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatModelStream> {
        self.handles.chat_model.stream(request).await
    }

    async fn record_stream_assistant_delta(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        delta: String,
        delta_index: u32,
    ) -> anyhow::Result<()> {
        ModelChatRequestService::record_stream_assistant_delta(
            self,
            session_id,
            task_id,
            next_sequence_no,
            delta,
            delta_index,
        )
        .await
    }

    async fn record_stream_assistant_thinking_delta(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        delta: String,
        delta_index: u32,
    ) -> anyhow::Result<()> {
        ModelChatRequestService::record_stream_assistant_thinking_delta(
            self,
            session_id,
            task_id,
            next_sequence_no,
            delta,
            delta_index,
        )
        .await
    }

    async fn record_stream_provider_usage(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        total_tokens: Option<u32>,
    ) -> anyhow::Result<()> {
        self.record_provider_usage_and_cost(
            session_id,
            task_id,
            next_sequence_no,
            metadata,
            input_tokens,
            output_tokens,
            total_tokens,
        )
        .await
    }
}

#[async_trait]
impl ModelCompletionRetryRuntimePort for RuntimeArchitecture {
    async fn execute_model_completion_request(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        ModelChatRequestService::execute_chat_model_request(
            self,
            ModelChatRequestInput {
                session_id: session.session_id.clone(),
                task_id: executing_task.task_id.0.to_string(),
                metadata: metadata.clone(),
                request,
            },
            next_sequence_no,
        )
        .await
    }

    async fn record_provider_error_classified(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        normalized: &NormalizedProviderError,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ProviderErrorClassified,
            serde_json::to_string(&PromptExecutionWorkflow::provider_error_classified_payload(
                executing_task.task_id.0.to_string(),
                metadata.provider.clone(),
                metadata.model.clone(),
                normalized,
            ))?,
        )
        .await?;
        Ok(())
    }

    async fn fail_model_completion_task(
        &self,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
    ) {
        if let Ok(updated) = self
            .transition_task_record(
                executing_task,
                TaskLifecycleState::Failed,
                "model completion failed",
            )
            .await
        {
            if let Ok(updated_events) = self
                .handles
                .task_events
                .list_task_events(&updated.task_id)
                .await
            {
                *task_events = updated_events;
            }
        }
    }

    async fn latest_reactive_retry_checkpoint(
        &self,
        session: &SessionRecord,
    ) -> Option<CompactionCheckpointRecord> {
        self.handles
            .context_projections
            .get_latest_compaction_checkpoint(&session.session_id)
            .await
            .ok()
            .flatten()
    }

    fn prepare_reactive_retry_compaction(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        normalized: &NormalizedProviderError,
        latest_checkpoint: Option<&CompactionCheckpointRecord>,
        messages: &[ModelMessage],
    ) -> anyhow::Result<PreparedReactiveRetryCompaction> {
        prepare_reactive_retry_compaction(
            session.session_id.clone(),
            &executing_task.task_id.0.to_string(),
            &normalized.message,
            latest_checkpoint,
            messages,
        )
    }

    async fn apply_reactive_retry_compaction(
        &self,
        session: &SessionRecord,
        prepared_retry: &mut PreparedReactiveRetryCompaction,
    ) -> anyhow::Result<()> {
        if !self.options.llm_compaction_policy.enabled {
            return Ok(());
        }
        let deterministic_summary = prepared_retry
            .retry_messages
            .first()
            .and_then(|message| {
                message
                    .content
                    .split("REACTIVE RETRY COMPACTION")
                    .nth(1)
                    .map(|suffix| format!("REACTIVE RETRY COMPACTION{suffix}"))
            })
            .unwrap_or_else(|| "REACTIVE RETRY COMPACTION".to_owned());
        let source_sequence_start = prepared_retry.checkpoint.evidence.source_sequence_start;
        let source_sequence_end = prepared_retry.checkpoint.evidence.source_sequence_end;
        let request = crate::session::workflow::compression::CompactionSummarizerRequest {
            layer: CompressionLayer::ReactiveRetryCompaction,
            source_sequence_start,
            source_sequence_end,
            source_summaries: vec![deterministic_summary.clone()],
            retention_policy: "retain_checkpoint_context_for_single_retry".to_owned(),
            dropped_policy: "drop_redundant_prompt_context_for_retry".to_owned(),
            max_input_units: self.options.llm_compaction_policy.max_input_units,
            max_output_units: self.options.llm_compaction_policy.max_output_units,
            provider_label: Some(self.handles.chat_model.provider_label()),
            model_label: Some(self.handles.chat_model.model_label()),
        };
        let summarizer = StubLlmCompactionSummarizer::new(format!(
            "LLM COMPACTION CHECKPOINT\n- layer=reactive_retry_compaction\n- source_range={}..{}\n- source=stub",
            source_sequence_start, source_sequence_end
        ));
        let output = apply_llm_compaction_summary(
            &*self.handles.context_projections,
            &summarizer,
            ApplyLlmCompactionInput {
                session_id: session.session_id.clone(),
                decision_layer: CompressionLayer::ReactiveRetryCompaction,
                checkpoint_id: Some(prepared_retry.checkpoint.evidence.checkpoint_id.clone()),
                deterministic_summary_text: deterministic_summary.clone(),
                summarizer_request: request,
                policy: &self.options.llm_compaction_policy,
                breaker_policy: &self.options.llm_compaction_breaker_policy,
                provider_label: Some(self.handles.chat_model.provider_label()),
                model_label: Some(self.handles.chat_model.model_label()),
                now: time::OffsetDateTime::now_utc(),
            },
        )
        .await?;
        prepared_retry.replace_summary_text(&deterministic_summary, &output.summary_text);
        Ok(())
    }

    async fn store_reactive_retry_checkpoint(
        &self,
        prepared_retry: &PreparedReactiveRetryCompaction,
    ) {
        let _ = self
            .handles
            .context_projections
            .insert_compaction_checkpoint(prepared_retry.checkpoint.clone())
            .await;
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::CompactionCheckpoint)
            .await;
    }

    async fn record_reactive_retry_attempt(
        &self,
        session: &SessionRecord,
        next_sequence_no: &mut i64,
        payload: ReactiveRetryAttemptRecordedPayload,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ReactiveRetryAttemptRecorded,
            serde_json::to_string(&payload)?,
        )
        .await?;
        Ok(())
    }

    async fn record_retry_model_call_started(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ModelCallStarted,
            serde_json::to_string(&PromptExecutionWorkflow::model_call_started_payload(
                executing_task.task_id.0.to_string(),
                metadata,
            ))?,
        )
        .await?;
        Ok(())
    }
}

#[async_trait]
impl ModelAssistantCompletionRuntimePort for RuntimeArchitecture {
    async fn persist_final_assistant_turn(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        assistant_text: String,
        completion_reason: &'static str,
        write_assistant_delta: Option<bool>,
    ) -> anyhow::Result<ToolExecutionAppOutcome> {
        let previous_state = executing_task.lifecycle_state.as_str().to_owned();
        let write_assistant_delta =
            write_assistant_delta.unwrap_or_else(|| !self.handles.chat_model.supports_streaming());
        if write_assistant_delta {
            self.append_runtime_event(
                &session.session_id,
                next_sequence_no,
                RuntimeEventKind::AssistantDelta,
                serde_json::to_string(&PromptExecutionWorkflow::assistant_delta_payload(
                    executing_task.task_id.0.to_string(),
                    assistant_text.clone(),
                    0,
                    true,
                ))?,
            )
            .await?;
        }
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ModelCallCompleted,
            serde_json::to_string(&PromptExecutionWorkflow::model_call_completed_payload(
                executing_task.task_id.0.to_string(),
                "SUCCEEDED",
                assistant_text.len(),
            ))?,
        )
        .await?;
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::to_string(&PromptExecutionWorkflow::assistant_turn_completed_payload(
                assistant_text.clone(),
            ))?,
        )
        .await?;
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::AssistantTurnCompleted)
            .await;
        let completed_task = self
            .transition_task_record_with_runtime_effects(
                executing_task,
                TaskLifecycleState::Completed,
                completion_reason,
                task_events,
            )
            .await?;
        self.append_task_state_changed_event(
            &session.session_id,
            next_sequence_no,
            &completed_task.task_id,
            &previous_state,
            completed_task.lifecycle_state.as_str(),
            completion_reason,
        )
        .await?;
        self.fire_task_outcome_watch_triggers(
            &completed_task.task_id,
            &completed_task.lifecycle_state,
            time::OffsetDateTime::now_utc(),
        )
        .await?;
        Ok(ToolExecutionAppOutcome {
            task: completed_task,
            assistant_text,
            runtime_event_count: (*next_sequence_no - 1) as usize,
            last_event_type: RuntimeEventKind::TaskStateChanged.as_str().to_owned(),
        })
    }
}
#[async_trait]
impl ModelTurnLoopRuntimePort for RuntimeArchitecture {
    async fn emit_repeated_model_loop_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        messages: &[ModelMessage],
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        ModelLoopContextService::emit_repeated_model_loop_context_signal(
            self,
            ModelLoopContextSignalInput {
                session: session.clone(),
                executing_task: executing_task.clone(),
                messages: messages.to_vec(),
            },
            next_sequence_no,
        )
        .await
    }

    async fn prepare_model_call_start(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        prompt_mode: crate::app::core_types::PromptExecutionMode,
    ) -> anyhow::Result<(ChatModelCapabilityMetadata, Vec<zen_agent_domain::ToolSpec>)> {
        let outcome = ModelCallStartService::prepare_model_call_start(
            self,
            ModelCallStartInput {
                session: session.clone(),
                executing_task: executing_task.clone(),
                prompt_mode,
            },
            task_events,
            next_sequence_no,
        )
        .await?;
        Ok((outcome.metadata, outcome.tools))
    }

    async fn execute_model_completion_with_reactive_retry(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        messages: &[ModelMessage],
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        tools: Vec<zen_agent_domain::ToolSpec>,
    ) -> anyhow::Result<ChatCompletionResult> {
        ModelCompletionRetryService::execute_model_completion_with_reactive_retry(
            self,
            ModelCompletionRetryInput {
                session: session.clone(),
                executing_task: executing_task.clone(),
                messages: messages.to_vec(),
                metadata: metadata.clone(),
                tools,
            },
            task_events,
            next_sequence_no,
        )
        .await
    }

    async fn complete_final_assistant_model_turn(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        assistant_text: String,
    ) -> anyhow::Result<SubmitPromptResult> {
        ModelAssistantCompletionService::complete_final_assistant_model_turn(
            self,
            FinalAssistantCompletionInput::model_assistant(
                session.clone(),
                executing_task,
                assistant_text,
            ),
            task_events,
            next_sequence_no,
        )
        .await
    }

    async fn handle_model_tool_calls_outcome(
        &self,
        input: ModelToolCallsOutcomeInput,
        task_events: &mut Vec<TaskEventRecord>,
        messages: &mut Vec<ModelMessage>,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<LegacyModelToolCallsOutcome> {
        ModelToolCallOutcomeService::handle_model_tool_calls_outcome(
            self,
            input,
            task_events,
            messages,
            next_sequence_no,
        )
        .await
    }

    async fn fail_exhausted_model_tool_loop(
        &self,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> anyhow::Result<SubmitPromptResult> {
        ModelLoopControlService::fail_exhausted_model_tool_loop(
            self,
            ModelLoopExhaustedInput { executing_task },
            task_events,
        )
        .await?;
        unreachable!("model loop exhaustion service always returns an error")
    }
}
#[async_trait]
impl ModelCallStartRuntimePort for RuntimeArchitecture {
    fn model_call_capabilities(&self) -> (ChatModelCapabilityMetadata, bool) {
        (
            self.handles.chat_model.capability_metadata(),
            self.handles.chat_model.supports_tools(),
        )
    }

    async fn record_model_call_started(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        metadata: &ChatModelCapabilityMetadata,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ModelCallStarted,
            serde_json::to_string(&PromptExecutionWorkflow::model_call_started_payload(
                executing_task.task_id.0.to_string(),
                metadata,
            ))?,
        )
        .await?;
        Ok(())
    }

    async fn resolve_model_call_visible_tools(
        &self,
        prompt_mode: crate::app::core_types::PromptExecutionMode,
    ) -> anyhow::Result<crate::task::workflow::visible_tools::VisibleToolResolution> {
        self.resolve_visible_tools_for_prompt_mode(prompt_mode)
            .await
    }

    async fn fail_unsupported_model_call_tools(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        normalized: &NormalizedProviderError,
        metadata: &ChatModelCapabilityMetadata,
    ) -> anyhow::Result<()> {
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ProviderErrorClassified,
            serde_json::to_string(&PromptExecutionWorkflow::provider_error_classified_payload(
                executing_task.task_id.0.to_string(),
                metadata.provider.clone(),
                metadata.model.clone(),
                normalized,
            ))?,
        )
        .await?;

        if let Ok(updated) = self
            .transition_task_record(
                executing_task,
                TaskLifecycleState::Failed,
                &normalized.message,
            )
            .await
        {
            if let Ok(updated_events) = self
                .handles
                .task_events
                .list_task_events(&updated.task_id)
                .await
            {
                *task_events = updated_events;
            }
        }
        Ok(())
    }
}

#[async_trait]
impl ModelLoopContextRuntimePort for RuntimeArchitecture {
    async fn load_model_loop_events(
        &self,
        session: &SessionRecord,
    ) -> anyhow::Result<Vec<RuntimeEventRecord>> {
        self.handles
            .runtime_events
            .list_session_events(&session.session_id)
            .await
    }

    fn model_loop_pressure_input(&self, events: &[RuntimeEventRecord]) -> PromptPressureInput {
        self.prompt_pressure_input(events)
    }

    async fn emit_model_loop_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        trace: &PromptAssemblyTrace,
    ) -> anyhow::Result<()> {
        self.emit_context_signal(
            &session.session_id,
            next_sequence_no,
            &executing_task.task_id,
            trace,
        )
        .await
    }
}

#[async_trait]
impl PromptSubmitExecutor for RuntimeArchitecture {
    async fn prepare_submit_session(
        &self,
        input: PreparedSubmitSessionInput,
    ) -> anyhow::Result<PreparedSubmitSessionOutcome> {
        let PreparedSubmitSessionInput { session_id } = input;
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.get_session_record(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Err(anyhow!("session interrupted"));
        }
        Ok(PreparedSubmitSessionOutcome { session })
    }

    async fn resolve_submit_skill_attachments(
        &self,
        session: &SessionRecord,
        skill_names: &[String],
    ) -> anyhow::Result<SkillAttachmentResolution> {
        self.resolve_skill_attachments(&session.workspace_id, skill_names)
            .await
    }

    async fn load_submit_prompt_context(
        &self,
        input: PreparedSubmitPromptContextInput,
    ) -> anyhow::Result<PreparedSubmitPromptContextOutcome> {
        let PreparedSubmitPromptContextInput { session } = input;
        let mut prompt_context = load_or_rebuild_session_prompt_context(
            &session.session_id,
            &session.workspace_id,
            &*self.handles.runtime_events,
            &*self.handles.context_projections,
            &ContextCompressionPolicy::for_p4_m2(),
        )
        .await?;
        self.apply_optional_llm_compaction_to_prompt_context(&session, &mut prompt_context)
            .await?;
        Ok(PreparedSubmitPromptContextOutcome { prompt_context })
    }

    async fn create_submit_prompt_task(
        &self,
        session: &SessionRecord,
        prompt_text: String,
    ) -> anyhow::Result<TaskRecord> {
        self.create_prompt_task(session, prompt_text).await
    }

    async fn evaluate_prepared_submit_guard(
        &self,
        input: PreparedPromptGuardInput,
    ) -> anyhow::Result<PreparedPromptGuardOutcome> {
        let PreparedPromptGuardInput {
            session,
            prompt_text,
            planned_task,
            mut next_sequence_no,
            source_kind,
        } = input;
        let mut task_events = self.list_task_event_records(&planned_task.task_id).await?;
        let guard_verdict = self
            .evaluate_prompt_guard_for_task(
                &session,
                &planned_task.task_id,
                &prompt_text,
                source_kind,
                &mut next_sequence_no,
            )
            .await?;
        if guard_verdict.outcome != zen_agent_domain::PromptGuardVerdictOutcome::Allow {
            let reason = match guard_verdict.outcome {
                zen_agent_domain::PromptGuardVerdictOutcome::Review => {
                    format!("prompt guard review required: {}", guard_verdict.detail)
                }
                zen_agent_domain::PromptGuardVerdictOutcome::Block => {
                    format!("prompt guard blocked: {}", guard_verdict.detail)
                }
                zen_agent_domain::PromptGuardVerdictOutcome::Allow => unreachable!(),
            };
            let _ = self
                .transition_task_and_record_runtime_event(
                    &session.session_id,
                    planned_task,
                    TaskLifecycleState::Failed,
                    &reason,
                    &mut task_events,
                    &mut next_sequence_no,
                )
                .await;
            return Err(anyhow!(reason));
        }
        Ok(PreparedPromptGuardOutcome {
            planned_task,
            next_sequence_no,
        })
    }

    async fn record_submit_user_prompt(
        &self,
        input: PreparedSubmitUserPromptInput,
    ) -> anyhow::Result<i64> {
        let PreparedSubmitUserPromptInput {
            session,
            prompt_text,
            mut next_sequence_no,
        } = input;
        self.record_submit_user_prompt(
            &session,
            &prompt_text,
            &mut next_sequence_no,
            time::OffsetDateTime::now_utc(),
        )
        .await?;
        Ok(next_sequence_no)
    }

    async fn record_submit_evidence(
        &self,
        input: PreparedSubmitEvidenceInput,
    ) -> anyhow::Result<PreparedSubmitEvidenceOutcome> {
        let PreparedSubmitEvidenceInput {
            session,
            planned_task,
            gateway_ingress,
            channel_evidence,
            mut next_sequence_no,
        } = input;
        let channel_evidence_snapshot = self
            .record_submit_evidence(
                &session,
                &planned_task,
                gateway_ingress.as_ref(),
                channel_evidence.as_ref(),
                &mut next_sequence_no,
                time::OffsetDateTime::now_utc(),
            )
            .await?;
        Ok(PreparedSubmitEvidenceOutcome {
            channel_evidence_snapshot,
            next_sequence_no,
        })
    }

    async fn record_submit_skill_context(
        &self,
        input: PreparedSubmitSkillContextInput,
    ) -> anyhow::Result<i64> {
        let PreparedSubmitSkillContextInput {
            session,
            planned_task,
            skill_resolution,
            mut next_sequence_no,
        } = input;
        self.record_submit_skill_context(
            &session,
            &planned_task,
            &skill_resolution,
            &mut next_sequence_no,
        )
        .await?;
        Ok(next_sequence_no)
    }

    async fn prepare_inline_submit_task(
        &self,
        input: TaskTransitionInput,
    ) -> anyhow::Result<TaskExecutionState> {
        let task = self
            .transition_task_record(input.task, input.next, &input.reason)
            .await?;
        Ok(TaskExecutionState { task })
    }

    async fn register_background_prompt(
        &self,
        input: PreparedBackgroundPromptSubmit,
    ) -> anyhow::Result<SubmitPromptResult> {
        RuntimeArchitecture::register_background_prompt(
            self,
            input.session,
            input.planned_task,
            input.job_type,
            input.payload_json,
            input.next_sequence_no,
        )
        .await
    }

    async fn execute_tool_prompt(
        &self,
        input: PreparedInlinePromptSubmit,
        tool_prompt: ParsedToolPrompt,
    ) -> anyhow::Result<SubmitPromptResult> {
        let task_events = self
            .list_task_event_records(&input.executing_task.task_id)
            .await?;
        RuntimeArchitecture::execute_tool_prompt(
            self,
            input.session,
            input.next_sequence_no,
            input.executing_task,
            task_events,
            tool_prompt,
        )
        .await
    }

    async fn reject_retired_tool_alias(
        &self,
        input: PreparedInlinePromptSubmit,
    ) -> anyhow::Result<SubmitPromptResult> {
        let _ = self
            .prepare_inline_submit_task(TaskTransitionInput {
                task: input.executing_task,
                next: TaskLifecycleState::Failed,
                reason: "retired tool alias".to_owned(),
            })
            .await;
        Err(anyhow!(
            "tool alias `echo` retired in p5-m4; use `tool:native.echo {{\"text\":\"...\"}}` or `tool:legacy.echo ...`"
        ))
    }

    async fn request_prompt_approval(
        &self,
        input: PreparedInlinePromptSubmit,
        requested_action: String,
    ) -> anyhow::Result<SubmitPromptResult> {
        let task_events = self
            .list_task_event_records(&input.executing_task.task_id)
            .await?;
        self.create_prompt_approval_request(
            input.session,
            input.next_sequence_no,
            input.prompt_text,
            input.executing_task,
            task_events,
            requested_action,
        )
        .await
    }

    async fn prepare_model_prompt(
        &self,
        input: PreparedInlinePromptSubmit,
    ) -> anyhow::Result<PreparedModelPromptContext> {
        let pressure_input = self.prompt_pressure_input(&input.prompt_context.replay_events);
        let prompt_context_snapshot = self
            .build_prompt_context_snapshot_from_loaded_context(
                &input.session,
                input.prompt_context.clone(),
                &input.prompt_text,
                &input.skill_resolution,
                input.channel_evidence_snapshot.clone(),
                pressure_input,
            )
            .await?;
        let crate::session::context_service::PromptContextSnapshot {
            messages,
            prompt_trace,
            ..
        } = prompt_context_snapshot;
        Ok(PreparedModelPromptContext {
            inline: input,
            messages,
            prompt_trace,
        })
    }

    async fn emit_model_context_signal(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        self.emit_context_signal(
            &input.inline.session.session_id,
            next_sequence_no,
            &input.inline.executing_task.task_id,
            &input.prompt_trace,
        )
        .await
    }

    async fn append_inline_execution_started(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        self.append_task_state_changed_event(
            &input.inline.session.session_id,
            next_sequence_no,
            &input.inline.executing_task.task_id,
            TaskLifecycleState::Planned.as_str(),
            input.inline.executing_task.lifecycle_state.as_str(),
            "starting inline execution",
        )
        .await?;
        Ok(())
    }

    async fn prepare_model_call_start(
        &self,
        input: PreparedModelPromptSubmit,
    ) -> anyhow::Result<PreparedModelCallStart> {
        Ok(PreparedModelCallStart {
            input,
            metadata: self.handles.chat_model.capability_metadata(),
            model_supports_tools: self.handles.chat_model.supports_tools(),
        })
    }

    async fn record_model_call_started(
        &self,
        input: &PreparedModelCallStart,
        mut next_sequence_no: i64,
    ) -> anyhow::Result<i64> {
        self.append_runtime_event(
            &input.input.session.session_id,
            &mut next_sequence_no,
            RuntimeEventKind::ModelCallStarted,
            serde_json::to_string(&PromptExecutionWorkflow::model_call_started_payload(
                input.input.executing_task.task_id.0.to_string(),
                &input.metadata,
            ))?,
        )
        .await?;
        Ok(next_sequence_no)
    }

    async fn resolve_visible_tools(
        &self,
        mode: PromptExecutionMode,
    ) -> anyhow::Result<crate::task::workflow::visible_tools::VisibleToolResolution> {
        self.resolve_visible_tools_for_prompt_mode(mode).await
    }

    async fn execute_tool_call(
        &self,
        input: ExecuteToolCallInput,
    ) -> anyhow::Result<ToolCallExecutionOutcome> {
        self.execute_tool_runtime_call(input).await
    }

    async fn execute_approved_tool_call(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> anyhow::Result<RegisteredToolExecutionResult> {
        self.execute_approved_tool_runtime_call(input).await
    }

    async fn observe_terminal_task(&self, task: &TaskRecord) -> anyhow::Result<()> {
        self.project_terminal_experience_for_task(task).await
    }

    async fn apply_recommended_tool_transition(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        recommendation: TaskTransitionRecommendation,
        next_sequence_no: i64,
    ) -> anyhow::Result<RuntimeTaskTransitionOutcome> {
        self.apply_recommended_task_transition(session_id, task, recommendation, next_sequence_no)
            .await
    }

    async fn apply_tool_transition_intent(
        &self,
        intent: ToolTaskTransitionIntent,
    ) -> anyhow::Result<TaskExecutionState> {
        self.apply_tool_transition_intent(intent).await
    }

    async fn handle_unsupported_model_tools(
        &self,
        input: PreparedModelCallStart,
        mut next_sequence_no: i64,
    ) -> anyhow::Result<SubmitPromptResult> {
        let provider = input.metadata.provider.clone();
        let model = input.metadata.model.clone();
        let normalized = zen_agent_domain::NormalizedProviderError::unsupported_capability(
            format!("tool calls unsupported for active model {provider}/{model}"),
        );
        self.append_runtime_event(
            &input.input.session.session_id,
            &mut next_sequence_no,
            RuntimeEventKind::ProviderErrorClassified,
            serde_json::to_string(&PromptExecutionWorkflow::provider_error_classified_payload(
                input.input.executing_task.task_id.0.to_string(),
                provider,
                model,
                &normalized,
            ))?,
        )
        .await?;
        let mut task_events = self
            .list_task_event_records(&input.input.executing_task.task_id)
            .await?;
        let _ = self
            .transition_task_record_with_runtime_effects(
                input.input.executing_task,
                TaskLifecycleState::Failed,
                &normalized.message,
                &mut task_events,
            )
            .await;
        Err(normalized.into())
    }

    async fn execute_model_completion_with_reactive_retry(
        &self,
        input: PreparedModelCompletionAttempt,
    ) -> anyhow::Result<PreparedModelCompletionAttemptResult> {
        let mut task_events = self
            .list_task_event_records(&input.executing_task.task_id)
            .await?;
        let mut next_sequence_no = input.next_sequence_no;
        let completion = ModelCompletionRetryService::execute_model_completion_with_reactive_retry(
            self,
            ModelCompletionRetryInput {
                session: input.session,
                executing_task: input.executing_task,
                messages: input.messages,
                metadata: input.metadata,
                tools: input.tools,
            },
            &mut task_events,
            &mut next_sequence_no,
        )
        .await?;
        Ok(PreparedModelCompletionAttemptResult {
            completion,
            next_sequence_no,
        })
    }

    async fn continue_model_completion_after_attempt(
        &self,
        input: PreparedModelCompletionContinuation,
    ) -> anyhow::Result<SubmitPromptResult> {
        let mut task_events = self
            .list_task_event_records(&input.executing_task.task_id)
            .await?;
        ModelTurnLoopService::execute_model_turn_loop(
            self,
            ModelTurnLoopInput {
                session: input.session,
                executing_task: input.executing_task,
                messages: input.messages,
                next_sequence_no: input.next_sequence_no,
                prompt_mode: input.prompt_mode,
                initial_completion: Some(ModelTurnLoopInitialCompletion::Completion(
                    input.initial_completion,
                )),
            },
            &mut task_events,
        )
        .await
    }
}

#[async_trait]
impl ModelLoopControlRuntimePort for RuntimeArchitecture {
    async fn fail_model_loop_task(
        &self,
        executing_task: TaskRecord,
        reason: &'static str,
        task_events: &mut Vec<TaskEventRecord>,
    ) {
        if let Ok(updated) = self
            .transition_task_record(executing_task, TaskLifecycleState::Failed, reason)
            .await
        {
            if let Ok(updated_events) = self
                .handles
                .task_events
                .list_task_events(&updated.task_id)
                .await
            {
                *task_events = updated_events;
            }
        }
    }
}
