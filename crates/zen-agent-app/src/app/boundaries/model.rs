use anyhow::{anyhow, Context};
use async_trait::async_trait;
use std::sync::Arc;
use uuid::Uuid;
use zen_agent_core::ContextCompressionPolicy;
use zen_agent_domain::{
    AssistantTurnFailedPayload, ChannelPromptEvidenceRecordedPayload, ChatCompletionRequest,
    CompressionLayer, HookLifecycleEvent, ReductionInvocation,
    ReductionOutcome, RuntimeEventKind, RuntimeEventRecord, SessionId, SessionLifecycleState,
    SessionRecord, TaskEventRecord, TaskId, TaskLifecycleState, TaskRecord,
    CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY,
};
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelCapabilityMetadata, ChatModelStream,
    ContextProjectionStorePort, ModelAttemptContext, RuntimeEventStorePort,
};

use crate::{
    app::{
        contracts::PromptSubmitExecutor,
        core_types::{
            ApprovedToolContinuationInput, ExecuteToolCallInput, PreparedBackgroundPromptSubmit,
            PreparedInlinePromptSubmit, PreparedModelCompletionAttempt,
            PreparedModelCompletionAttemptResult, PreparedModelCompletionContinuation,
            PreparedModelPromptContext, PreparedPromptGuardInput, PreparedPromptGuardOutcome,
            PreparedPromptSubmit, PreparedSubmitEvidenceInput, PreparedSubmitEvidenceOutcome,
            PreparedSubmitPromptContextInput, PreparedSubmitPromptContextOutcome,
            PreparedSubmitSessionInput, PreparedSubmitSessionOutcome,
            PreparedSubmitSkillContextInput, PreparedSubmitUserPromptInput,
            RegisteredToolExecutionResult, RuntimeTaskTransitionOutcome, TaskExecutionState,
            TaskTransitionInput, TaskTransitionRecommendation, ToolCallExecutionOutcome,
            ToolExecutionAppOutcome, ToolTaskTransitionIntent,
        },
        services::{
            model_assistant_completion::ModelAssistantCompletionRuntimePort,
            model_call_start::ModelCallStartRuntimePort,
            model_chat_request::{
                ModelChatRequestEventRecorderPort, ModelChatRequestInput,
                ModelChatRequestRuntimePort, ModelChatRequestService, PendingDispatchEvidence,
                PendingSkillDecision,
            },
            model_completion_retry::{
                ModelCompletionReliabilityService, ModelCompletionRetryInput,
                ModelCompletionRetryRuntimePort,
            },
            model_loop_context::ModelLoopContextRuntimePort,
            model_loop_control::{ModelLoopControlRuntimePort, MAX_MODEL_TOOL_TURNS},
            model_turn_loop::{
                ModelTurnLoopInitialCompletion, ModelTurnLoopInput, ModelTurnLoopRuntimePort,
                ModelTurnLoopService,
            },
        },
    },
    channel::workflow::stream::{ChannelStreamSupervisorOutcome, ChannelStreamSupervisorSession},
    session::{
        api::SubmitPromptResult,
        context_planning::preparation::PreparedProviderAttempt,
        reduction::guard::{apply_context_exhausted_trace, evaluate_context_guard},
        workflow::{
            llm_compaction_integration::{
                apply_llm_compaction_summary, ApplyLlmCompactionInput, LlmCompactionSummarizer,
                OwnedChatModelLlmCompactionSummarizer,
            },
            skill_attachment::SkillAttachmentResolution,
            submit_prompt::{PromptAssemblyTrace, PromptPressureInput},
        },
    },
    task::workflow::tool_calls::ParsedToolPrompt,
};

use super::RuntimeArchitecture;

pub async fn load_model_loop_events_from_store_for_test(
    runtime_events: &dyn RuntimeEventStorePort,
    session: &SessionRecord,
) -> anyhow::Result<Vec<RuntimeEventRecord>> {
    runtime_events
        .list_session_events(&session.session_id)
        .await
}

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
        self.adapters.chat_model.supports_streaming()
    }

    async fn record_dispatch_evidence(
        &self,
        decision: PendingDispatchEvidence<'_>,
        attempt: &ModelAttemptContext,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        let PendingDispatchEvidence {
            session,
            task,
            turn,
            skills,
            rebuilt,
            recorded,
        } = decision;
        turn.checkpoint()?;
        let model = &self.adapters.chat_model;
        // Admission can wait for quota or a rebuilt client. A resumed turn
        // must still have its approved profile and execution rights here.
        if crate::app::services::approved_tool_continuation::APPROVED_MODEL_ROUTE
            .try_with(|_| ())
            .is_ok()
        {
            self.repos
                .core
                .sessions
                .authorize_execution(task, turn.actor())
                .await?;
            model.validate_resume_route().await?;
            turn.checkpoint()?;
        }
        let route = match attempt.fallback_route_index {
            Some(index) => model.fallback_routes().get(index).cloned(),
            None => Some(model.primary_route()),
        };
        anyhow::ensure!(
            route.as_ref() == Some(&attempt.route)
                && model.delegated_route_fingerprint(attempt.fallback_route_index)?
                    == attempt.approved_route_fingerprint,
            "subagent.model_route_unavailable"
        );
        if let Some(payload) = rebuilt {
            ModelCompletionReliabilityService::record_provider_client_rebuilt(
                self,
                session,
                next_sequence_no,
                payload,
            )
            .await?;
        }
        if let Some(PendingSkillDecision { resolution, slots }) = skills {
            self.record_submit_skill_context(
                session,
                task,
                resolution,
                next_sequence_no,
                Some(slots),
            )
            .await?;
        }
        turn.checkpoint()?;
        *recorded = true;
        Ok(())
    }

    async fn complete_model_request(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        dispatch: zen_agent_ports::ModelDispatch<'_>,
    ) -> anyhow::Result<ChatCompletionWithUsage> {
        let model = &self.adapters.chat_model;
        if dispatch.max_output_tokens.is_some() {
            anyhow::ensure!(
                model.supports_bounded_attempts() && model.primary_route() == attempt.route,
                "subagent.model_route_unavailable"
            );
        }
        model
            .complete_attempt_with_dispatch(request, attempt, dispatch)
            .await
    }

    async fn stream_model_request(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
        dispatch: zen_agent_ports::ModelDispatch<'_>,
    ) -> anyhow::Result<ChatModelStream> {
        self.adapters
            .chat_model
            .stream_attempt_with_dispatch(request, attempt, dispatch)
            .await
    }

    async fn record_stream_assistant_delta(
        &self,
        session_id: &SessionId,
        task_id: &str,
        turn_id: &str,
        next_sequence_no: &mut i64,
        delta: String,
        delta_index: u32,
    ) -> anyhow::Result<()> {
        ModelChatRequestService::record_stream_assistant_delta(
            self,
            session_id,
            task_id,
            turn_id,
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
        attempt: &zen_agent_ports::ModelAttemptContext,
        calibration_estimate: &zen_agent_domain::ProviderUsageEstimateEvidence,
        input_tokens: Option<u32>,
        output_tokens: Option<u32>,
        total_tokens: Option<u32>,
    ) -> anyhow::Result<()> {
        self.record_provider_usage_and_cost(
            session_id,
            task_id,
            next_sequence_no,
            metadata,
            attempt,
            calibration_estimate,
            input_tokens,
            output_tokens,
            total_tokens,
        )
        .await
    }

    async fn begin_channel_stream_supervisor(
        &self,
        session_id: &SessionId,
        task_id: &str,
    ) -> anyhow::Result<Option<ChannelStreamSupervisorSession>> {
        let config = self.options.channel_streaming.clone();
        if !config.enabled {
            return Ok(None);
        }
        let events = self
            .repos
            .core
            .runtime_events
            .list_session_events(session_id)
            .await?;
        let Some(evidence) =
            crate::task::diagnostics::latest_channel_prompt_evidence(&events, Some(task_id))
        else {
            return Ok(None);
        };
        let payload = channel_prompt_evidence_payload_from_diagnostic(evidence);
        self.services
            .channel
            .begin_channel_stream_supervisor(
                TaskId(Uuid::parse_str(task_id)?),
                session_id.clone(),
                payload,
                config,
            )
            .await
    }

    async fn finalize_channel_stream_supervisor(
        &self,
        supervisor: ChannelStreamSupervisorSession,
        final_text: String,
    ) -> anyhow::Result<ChannelStreamSupervisorOutcome> {
        self.services
            .channel
            .finalize_channel_stream_supervisor(supervisor, final_text)
            .await
    }

    async fn abandon_channel_stream_supervisor(
        &self,
        supervisor: ChannelStreamSupervisorSession,
    ) -> anyhow::Result<ChannelStreamSupervisorOutcome> {
        self.services
            .channel
            .abandon_channel_stream_supervisor(supervisor)
            .await
    }
}

#[async_trait]
impl ModelCompletionRetryRuntimePort for RuntimeArchitecture {
    fn attempt_projection_store(&self) -> &dyn ContextProjectionStorePort {
        self.context_projection_store()
    }

    async fn prepare_research_model_step(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        turn: &crate::session::cancellation::TurnExecutionContext,
        tools: &mut Vec<zen_agent_domain::ToolSpec>,
    ) -> anyhow::Result<Option<&'static str>> {
        use crate::retrieval::research_run::{
            allowed_tool, run_key_for_turn, ResearchRun, PARALLEL_PARENT_PROMPT,
            PARALLEL_RESUME_PROMPT,
        };

        let store = self
            .options
            .retrieval_state
            .as_ref()
            .and_then(|state| state.run_store.as_ref());
        if let Some(run) =
            ResearchRun::load(store, run_key_for_turn(session, task, Some(turn))).await?
        {
            let maximum = if run.usage.root_task_id.is_some() {
                zen_agent_domain::ResearchBudget::PARENT.model_steps as usize
            } else {
                zen_agent_ports::RESEARCH_MAX_MODEL_STEPS as usize
            };
            let runtime_maximum = self
                .options
                .max_model_tool_turns
                .unwrap_or(MAX_MODEL_TOOL_TURNS)
                .max(1);
            let maximum = maximum.min(runtime_maximum);
            anyhow::ensure!(
                (run.usage.model_steps_used as usize) < maximum,
                "research.round_limit"
            );
            let step = run
                .store
                .advance_research_model_step(&run.key, time::OffsetDateTime::now_utc())
                .await?;
            if step as usize >= maximum {
                tools.clear();
            } else {
                tools.retain(|tool| {
                    allowed_tool(&tool.name)
                        || (run.usage.root_task_id.is_some()
                            && matches!(
                                tool.name.as_str(),
                                "native.agent.spawn"
                                    | "native.agent.list"
                                    | "native.agent.wait"
                                    | "native.agent.result"
                                    | "native.agent.cancel"
                            ))
                });
                if run.usage.root_task_id.is_some() {
                    for tool in tools
                        .iter_mut()
                        .filter(|tool| tool.name == "native.agent.spawn")
                    {
                        use zen_agent_domain::SubagentPreset;
                        tool.description =
                            "Propose a bounded public web research child. Requires user approval."
                                .into();
                        tool.input_schema = zen_agent_domain::ToolInputSchema::from_json_schema(
                            serde_json::json!({
                               "type":"object","additionalProperties":false,
                               "properties":{"title":{"type":"string","maxLength":SubagentPreset::MAX_TITLE_CHARS},
                                 "task":{"type":"string","maxLength":SubagentPreset::MAX_TASK_CHARS},
                                 "context":{"type":"string","maxLength":SubagentPreset::MAX_CONTEXT_CHARS},
                                 "preset":{"type":"string","enum":["web_research"]},
                                 "include_domains":{"type":"array","maxItems":20,"items":{"type":"string"}},
                                 "exclude_domains":{"type":"array","maxItems":20,"items":{"type":"string"}}},
                               "required":["title","task","preset"]
                            }),
                        )?;
                    }
                }
            }
            if run.usage.root_task_id.is_some() {
                return Ok(Some(if run.key.resume_lease.is_some() {
                    PARALLEL_RESUME_PROMPT
                } else {
                    PARALLEL_PARENT_PROMPT
                }));
            }
        }
        Ok(None)
    }

    fn model_cancellation_safety(&self) -> zen_agent_ports::ExecutionCancellationSafety {
        self.adapters.chat_model.cancellation_safety()
    }

    fn model_tool_name_policy(
        &self,
        fallback: Option<usize>,
    ) -> zen_agent_domain::EffectiveToolNamePolicy {
        match fallback {
            Some(index) => self.adapters.chat_model.fallback_tool_name_policy(index),
            None => self.adapters.chat_model.tool_name_policy(),
        }
    }

    fn model_output_limit(
        &self,
        fallback: Option<usize>,
        parallel: bool,
    ) -> anyhow::Result<Option<u32>> {
        if !parallel {
            return self.chat_model().effective_output_limit(fallback, None);
        }
        anyhow::ensure!(fallback.is_none(), "subagent.model_route_unavailable");
        let limit = self.parallel_parent_limit()?;
        Ok(Some(u32::try_from(
            limit.output_tokens / u64::from(limit.model_steps),
        )?))
    }

    fn model_reliability_policy(&self) -> zen_agent_domain::ModelReliabilityPolicy {
        self.adapters.chat_model.reliability_policy()
    }

    fn delegated_route_fingerprint(
        &self,
        fallback: Option<usize>,
    ) -> anyhow::Result<Option<String>> {
        self.chat_model().delegated_route_fingerprint(fallback)
    }

    fn model_primary_route(&self) -> zen_agent_ports::ModelRouteDescriptor {
        self.adapters.chat_model.primary_route()
    }

    fn model_fallback_routes(&self) -> Vec<zen_agent_ports::ModelRouteDescriptor> {
        self.adapters.chat_model.fallback_routes()
    }

    fn attempt_budget_digest(&self) -> String {
        crate::session::workflow::context_pressure::digest_context_budget_policy(
            &self.options.context_budget_policy,
        )
    }

    fn calibration_rollout_mode(&self) -> zen_agent_domain::CalibrationRolloutMode {
        self.options.calibration_rollout_policy.configured_mode
    }

    async fn resolve_attempt_calibration(
        &self,
        workspace_id: &str,
        route: &zen_agent_ports::ModelRouteDescriptor,
        estimator_revision: u16,
    ) -> crate::ResolvedAttemptCalibration {
        let policy = zen_agent_domain::CalibrationPolicyV1::v0192_m3_selected();
        let key = zen_agent_domain::CalibrationKey {
            provider_id: route.provider.clone(),
            model_id: route.model.clone(),
            estimator_revision,
        };
        let bucket = match self
            .service_ports
            .calibration
            .get_calibration_state(&key, policy.policy_revision)
            .await
        {
            Err(_) => crate::CalibrationBucketStatus::ReadFailed,
            Ok(None) => crate::CalibrationBucketStatus::Missing,
            Ok(Some(state)) if state.key != key => crate::CalibrationBucketStatus::ReadFailed,
            Ok(Some(state)) if state.policy_revision != policy.policy_revision => {
                crate::CalibrationBucketStatus::PolicyRevisionMismatch
            }
            Ok(Some(state)) if state.sample_count < policy.active_sample_floor => {
                crate::CalibrationBucketStatus::UnderSampleFloor {
                    sample_count: state.sample_count,
                    required: policy.active_sample_floor,
                }
            }
            Ok(Some(state)) => crate::CalibrationBucketStatus::Active {
                effective_ratio_millis: state.ewma_ratio_millis.clamp(
                    policy.effective_ratio_min_millis,
                    policy.effective_ratio_max_millis,
                ),
            },
        };
        crate::resolve_calibration_runtime(
            &self.options.calibration_rollout_policy,
            workspace_id,
            &key,
            bucket,
        )
    }

    async fn execute_model_completion_request(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        pending_dispatch: PendingDispatchEvidence<'_>,
        metadata: &ChatModelCapabilityMetadata,
        prepared: &PreparedProviderAttempt,
        attempt: &ModelAttemptContext,
    ) -> anyhow::Result<crate::app::services::model_chat_request::ModelChatCompletion> {
        use crate::retrieval::{
            research_evidence::collect_visible_evidence,
            research_run::{
                run_key_for_turn, ResearchRun, PARALLEL_PARENT_PROMPT, PARALLEL_RESUME_PROMPT,
            },
        };
        let request = &prepared.request;
        let run_store = self
            .options
            .retrieval_state
            .as_ref()
            .and_then(|state| state.run_store.as_ref());
        let turn = pending_dispatch.turn;
        let research = ResearchRun::load(
            run_store,
            run_key_for_turn(session, executing_task, Some(turn)),
        )
        .await?;
        let buffer_assistant_output = research.is_some();
        let mut owned_attempt = attempt.clone();
        let mut bounded_output_tokens = None;
        let mut authorize_bounded_dispatch: Option<
            zen_agent_ports::ModelDispatchAuthorization<'_>,
        > = None;
        if buffer_assistant_output {
            turn.checkpoint()?;
            turn.set_research_visible_evidence(collect_visible_evidence(request))?;
        }
        if let Some(run) = research
            .as_ref()
            .filter(|run| run.usage.root_task_id.is_some())
        {
            self.ensure_parallel_research_qualified()?;
            let prompt = if run.key.resume_lease.is_some() {
                PARALLEL_RESUME_PROMPT
            } else {
                PARALLEL_PARENT_PROMPT
            };
            // The retry service has already measured this exact prompt.
            anyhow::ensure!(
                request.messages.first().is_some_and(|message| message.role
                    == zen_agent_domain::ModelMessageRole::System
                    && message.content == prompt),
                "research.state_unavailable"
            );
            anyhow::ensure!(
                self.adapters.chat_model.supports_bounded_attempts()
                    && self.adapters.chat_model.primary_route() == attempt.route,
                "subagent.model_route_unavailable"
            );
            let bytes = serde_json::to_vec(&(&request.messages, &request.tools))?.len();
            let framing = 32 * (request.messages.len() + request.tools.len() + 1);
            anyhow::ensure!(
                attempt
                    .route
                    .max_context_units
                    .is_some_and(|limit| bytes.saturating_add(framing) <= limit as usize),
                "subagent.model_input_limit"
            );
            let input = u64::try_from(bytes.saturating_add(framing))?;
            let cap = prepared
                .output_limit()
                .context("team.tokens.invalid_output_cap")?;
            bounded_output_tokens = Some(cap);
            let fingerprint = self.chat_model().research_route_fingerprint()?;
            if attempt.approved_route_fingerprint.is_some() {
                anyhow::ensure!(
                    attempt.approved_route_fingerprint == fingerprint,
                    "subagent.model_route_unavailable"
                );
            }
            owned_attempt.approved_route_fingerprint = fingerprint.clone();
            authorize_bounded_dispatch = Some(Box::pin(async move {
                self.tool_service()
                    .authorize_execution_context(session, executing_task, Some(turn))
                    .await?;
                let scope = self
                    .parallel_scope_for_route(&attempt.route, fingerprint.as_deref())
                    .await?;
                turn.checkpoint()?;
                let model = self.chat_model();
                anyhow::ensure!(
                    attempt.fallback_route_index.is_none()
                        && model.primary_route() == attempt.route
                        && model.research_route_fingerprint()? == fingerprint,
                    "subagent.model_route_unavailable"
                );
                run.store
                    .commit_parent_research_attempt(
                        &run.key,
                        &attempt.identity.attempt_id,
                        time::OffsetDateTime::now_utc(),
                        self.subagent_policy_revision(),
                        &scope,
                        zen_agent_domain::SubagentResourceLimit {
                            model_steps: 1,
                            input_tokens: input,
                            output_tokens: u64::from(cap),
                        },
                    )
                    .await?
                    .ok_or_else(|| anyhow!("research.state_unavailable"))?;
                turn.checkpoint()
            }));
        }
        let tracked = self
            .options
            .knowledge_use_tracker
            .as_ref()
            .filter(|t| t.enabled())
            .and_then(|tracker| {
                let owner = crate::knowledge::tracking::owner_from_parts(
                    session.owner_id,
                    session.project_id,
                    &session.workspace_id,
                    &session.session_id.0.to_string(),
                    &executing_task.task_id.0.to_string(),
                    &executing_task.turn_id,
                    &session.authorization_root,
                )
                .ok()?;
                let ids = tracker.references_in_request(&owner, request);
                Some((tracker.clone(), owner, ids))
            });
        owned_attempt.token_owner = Some(session.owner_id);
        owned_attempt.token_task_id = Some(executing_task.task_id.clone());
        let result = ModelChatRequestService::execute_chat_model_request(
            self,
            ModelChatRequestInput {
                session_id: session.session_id.clone(),
                task_id: executing_task.task_id.0.to_string(),
                turn_id: executing_task.turn_id.clone(),
                metadata: metadata.clone(),
                prepared,
                attempt: owned_attempt,
                buffer_assistant_output,
                bounded_output_tokens,
                authorize_bounded_dispatch,
                pending_dispatch,
            },
            next_sequence_no,
        )
        .await;
        if result.is_ok()
            && self
                .turn_cancellations
                .context(&session.session_id.0.to_string(), &executing_task.turn_id)
                .ok()
                .flatten()
                .is_some_and(|t| t.checkpoint().is_ok())
        {
            if let Some((tracker, owner, ids)) = tracked {
                let _ = tracker
                    .consumed_receipts(&owner, &attempt.identity.attempt_id, &ids)
                    .await;
            }
        }
        result
    }

    async fn record_budget_blocked_skills(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        resolution: &SkillAttachmentResolution,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        self.record_submit_skill_context(session, task, resolution, next_sequence_no, Some(&[]))
            .await
    }

    async fn sleep_model_retry(
        &self,
        turn_context: &crate::session::cancellation::TurnExecutionContext,
        delay: std::time::Duration,
    ) -> anyhow::Result<()> {
        tokio::select! {
            biased;
            _ = turn_context.cancelled() => Err(anyhow!("turn.cancelled")),
            _ = tokio::time::sleep(delay) => Ok(()),
        }
    }

    async fn append_completion_retry_runtime_event(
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

    async fn transition_task_failed(
        &self,
        executing_task: TaskRecord,
        reason: &str,
    ) -> anyhow::Result<Option<TaskRecord>> {
        self.transition_task_record(executing_task, TaskLifecycleState::Failed, reason)
            .await
            .map(Some)
    }

    async fn reload_task_events(&self, task_id: &TaskId) -> anyhow::Result<Vec<TaskEventRecord>> {
        self.repos.core.task_events.list_task_events(task_id).await
    }

    fn persist_completion_retry_terminal(
        &self,
        turn_context: &crate::session::cancellation::TurnExecutionContext,
        last_sequence_no: u64,
    ) -> anyhow::Result<()> {
        turn_context.persist_terminal(last_sequence_no)
    }

    fn quarantine_completion_retry_turn(
        &self,
        turn_context: &crate::session::cancellation::TurnExecutionContext,
    ) {
        turn_context.quarantine();
    }

    async fn authorize_reactive_retry(
        &self,
        input: &ModelCompletionRetryInput,
        attempt: &ModelAttemptContext,
    ) -> anyhow::Result<()> {
        let turn = &input.turn_context;
        turn.checkpoint()?;
        self.tool_service()
            .authorize_execution_context(&input.session, &input.executing_task, Some(turn))
            .await?;
        turn.checkpoint()?;
        let route = match attempt.fallback_route_index {
            Some(index) => self.model_fallback_routes().get(index).cloned(),
            None => Some(self.model_primary_route()),
        };
        anyhow::ensure!(
            route.as_ref() == Some(&attempt.route)
                && self.delegated_route_fingerprint(attempt.fallback_route_index)?
                    == attempt.approved_route_fingerprint,
            "context.retry_route_unavailable"
        );
        Ok(())
    }

    fn reactive_retry_llm_compaction_policy(&self) -> &zen_agent_domain::LlmCompactionPolicy {
        &self.options.llm_compaction_policy
    }

    async fn run_reactive_retry_llm_compaction_summary(
        &self,
        input: &ModelCompletionRetryInput,
        attempt: &ModelAttemptContext,
        request: crate::session::workflow::compression::CompactionSummarizerRequest,
    ) -> anyhow::Result<Option<String>> {
        let model = &self.adapters.chat_model;
        let policy = &self.options.llm_compaction_policy;
        let breaker_policy = &self.options.llm_compaction_breaker_policy;
        if attempt.fallback_route_index.is_some()
            || attempt.route.max_context_units.is_none()
            || attempt.request_timeout.is_zero()
            || !model.supports_bounded_attempts()
            || model.cancellation_safety()
                != zen_agent_ports::ExecutionCancellationSafety::Cooperative
            || breaker_policy.max_attempt_cost_micros.is_some()
            || !self
                .allows_auxiliary_model_calls(&input.session, &input.executing_task)
                .await?
        {
            // No price quote is available for enforcing a monetary cap.
            return Ok(None);
        }
        let session = &input.session;
        let owned =
            OwnedChatModelLlmCompactionSummarizer::for_owner(model.clone(), session.owner_id);
        let summarizer = owned.bind_retry(
            attempt,
            &input.executing_task.task_id,
            &input.turn_context,
            policy.timeout_ms,
            Box::pin(async {
                anyhow::ensure!(
                    self.allows_auxiliary_model_calls(session, &input.executing_task)
                        .await?,
                    "context.auxiliary_unavailable"
                );
                self.authorize_reactive_retry(input, attempt).await
            }),
        );
        let output = apply_llm_compaction_summary(
            &*self.repos.memory_and_context.context_projections,
            &summarizer,
            ApplyLlmCompactionInput {
                session_id: session.session_id.clone(),
                decision_layer: CompressionLayer::ReactiveRetryCompaction,
                checkpoint_id: None,
                deterministic_summary_text: "optional replay omitted".to_owned(),
                summarizer_request: request,
                policy,
                breaker_policy,
                provider_label: Some(attempt.route.provider.clone()),
                model_label: Some(attempt.route.model.clone()),
                now: time::OffsetDateTime::now_utc(),
            },
        )
        .await?;
        Ok(
            (output.mode == zen_agent_domain::LlmCompactionMode::LlmAssisted)
                .then_some(output.summary_text),
        )
    }
}

#[async_trait]
impl ModelAssistantCompletionRuntimePort for RuntimeArchitecture {
    async fn persist_research_resume_completion(
        &self,
        session: &SessionRecord,
        mut task: TaskRecord,
        turn: &crate::session::cancellation::TurnExecutionContext,
        assistant_text: String,
        next: &mut i64,
    ) -> anyhow::Result<ToolExecutionAppOutcome> {
        let key = crate::retrieval::research_run::run_key_for_turn(session, &task, Some(turn));
        self.tool_service()
            .authorize_execution_context(session, &task, Some(turn))
            .await?;
        self.check_research_resume(&key).await?;
        turn.checkpoint()?;
        let now = time::OffsetDateTime::now_utc();
        let sequence = self
            .options()
            .subagent_runs
            .as_ref()
            .context("subagent.disabled")?
            .publish_research_resume(&key, &assistant_text, now)
            .await?;
        *next = sequence.saturating_add(1);
        task.lifecycle_state = TaskLifecycleState::Completed;
        task.updated_at = now;
        Ok(ToolExecutionAppOutcome {
            task,
            assistant_text,
            runtime_event_count: sequence.try_into().unwrap_or_default(),
            last_event_type: RuntimeEventKind::AssistantTurnCompleted.as_str().to_owned(),
        })
    }

    async fn append_final_assistant_event(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        next: &mut i64,
        kind: RuntimeEventKind,
        payload: String,
        assistant_text: &str,
    ) -> anyhow::Result<()> {
        let record = self
            .append_runtime_event(&session.session_id, next, kind, payload)
            .await?;
        if let Some(tracker) = self
            .options
            .knowledge_use_tracker
            .as_ref()
            .filter(|t| t.enabled())
        {
            if let Ok(owner) = crate::knowledge::tracking::owner_from_parts(
                session.owner_id,
                session.project_id,
                &session.workspace_id,
                &session.session_id.0.to_string(),
                &task.task_id.0.to_string(),
                &task.turn_id,
                &session.authorization_root,
            ) {
                let _ = tracker
                    .cited_in_answer(&owner, &record.event_id.0.to_string(), assistant_text)
                    .await;
            }
        }
        Ok(())
    }
    fn persist_foreground_terminal(
        &self,
        context: &crate::session::cancellation::TurnExecutionContext,
        last_sequence_no: u64,
    ) -> anyhow::Result<()> {
        self.turn_cancellations
            .persist_terminal(context, last_sequence_no)
    }

    fn quarantine_foreground_turn(
        &self,
        context: &crate::session::cancellation::TurnExecutionContext,
    ) {
        self.turn_cancellations.quarantine(context);
    }

    fn model_supports_streaming(&self) -> bool {
        self.adapters.chat_model.supports_streaming()
    }

    async fn append_assistant_completion_runtime_event(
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

    async fn observe_assistant_turn_completed_hook(&self) {
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::AssistantTurnCompleted)
            .await;
    }

    async fn transition_task_completed_with_runtime_effects(
        &self,
        executing_task: TaskRecord,
        completion_reason: &str,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> anyhow::Result<TaskRecord> {
        self.transition_task_record_with_runtime_effects(
            executing_task,
            TaskLifecycleState::Completed,
            completion_reason,
            task_events,
        )
        .await
    }

    async fn maybe_queue_channel_delivery_on_task_completion(
        &self,
        completed_task: &TaskRecord,
        assistant_text: &str,
    ) {
        if completed_task.lifecycle_state != TaskLifecycleState::Completed {
            return;
        }
        let Ok(events) = self
            .repos
            .core
            .runtime_events
            .list_session_events(&completed_task.session_id)
            .await
        else {
            return;
        };
        let Some(evidence) = crate::task::diagnostics::latest_channel_prompt_evidence(
            &events,
            Some(&completed_task.task_id.0.to_string()),
        ) else {
            return;
        };
        let payload = channel_prompt_evidence_payload_from_diagnostic(evidence);
        if self
            .repos
            .channel_and_stewardship
            .channels
            .get_task_delivery_link(
                &completed_task.task_id,
                CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY,
            )
            .await
            .ok()
            .flatten()
            .is_some()
        {
            return;
        }
        if let Some(config) = self.channel_stream_supervisor_config() {
            if config.enabled {
                if let Ok(outcome) = self
                    .services
                    .channel
                    .run_channel_stream_supervisor_for_task(
                        completed_task.task_id.clone(),
                        completed_task.session_id.clone(),
                        payload.clone(),
                        events.clone(),
                        assistant_text.to_owned(),
                        config,
                    )
                    .await
                {
                    if channel_stream_supervisor_outcome_handles_task_completion_delivery(
                        outcome.terminal_state.as_str(),
                    ) {
                        return;
                    }
                }
            }
        }
        let _queue_result = self
            .services
            .channel
            .queue_channel_task_completion_delivery(
                completed_task.task_id.clone(),
                payload,
                assistant_text.to_owned(),
            )
            .await;
    }

    fn channel_stream_supervisor_config(
        &self,
    ) -> Option<crate::channel::workflow::stream::ChannelStreamSupervisorConfig> {
        Some(self.options.channel_streaming.clone())
    }

    async fn append_task_state_changed(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        task_id: &TaskId,
        previous_state: &str,
        new_state: &str,
        reason: &str,
    ) -> anyhow::Result<()> {
        self.append_task_state_changed_event(
            session_id,
            next_sequence_no,
            task_id,
            previous_state,
            new_state,
            reason,
        )
        .await?;
        Ok(())
    }

    async fn fire_task_outcome_watch_triggers(
        &self,
        task_id: &TaskId,
        lifecycle_state: &TaskLifecycleState,
        at: time::OffsetDateTime,
    ) -> anyhow::Result<()> {
        self.fire_task_outcome_watch_triggers(task_id, lifecycle_state, at)
            .await?;
        Ok(())
    }
}
#[async_trait]
impl ModelTurnLoopRuntimePort for RuntimeArchitecture {
    async fn verify_research_report(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        turn: &crate::session::cancellation::TurnExecutionContext,
        draft: &str,
    ) -> Option<
        std::result::Result<
            crate::retrieval::research_evidence::VerifiedResearchReport,
            zen_agent_domain::RetrievalError,
        >,
    > {
        use crate::retrieval::{
            research_evidence,
            research_run::{run_key_for_turn, store_error, ResearchRun},
        };
        let store = self
            .options
            .retrieval_state
            .as_ref()
            .and_then(|state| state.run_store.as_ref());
        let run = match ResearchRun::load(store, run_key_for_turn(session, task, Some(turn))).await
        {
            Ok(Some(run)) => run,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };
        let verified = async {
            self.tool_service()
                .authorize_execution_context(session, task, Some(turn))
                .await
                .map_err(|_| {
                    zen_agent_domain::RetrievalError::new("research.source_out_of_scope")
                })?;
            turn.checkpoint().map_err(store_error)?;
            let visible = turn.research_visible_evidence().map_err(store_error)?;
            let parent = if run.usage.root_task_id.is_some() && run.key.child_authority.is_none() {
                Some(zen_agent_ports::DelegationParent {
                    task_id: task.task_id.clone(),
                    session_id: session.session_id.clone(),
                    turn_id: uuid::Uuid::parse_str(&task.turn_id)
                        .map_err(|error| store_error(error.into()))?,
                    owner_id: session.owner_id.0,
                })
            } else {
                None
            };
            let parent_evidence = self.options().subagent_runs.as_deref().zip(parent.as_ref());
            let waiting_for_children = match parent_evidence {
                Some((store, parent))
                    if run.usage.root_task_id.as_deref() == Some(run.key.task_id.as_str()) =>
                {
                    let active = self
                        .turn_cancellations
                        .context(&run.key.session_id, &run.key.turn_id)
                        .map_err(store_error)?
                        .ok_or_else(|| {
                            zen_agent_domain::RetrievalError::new("research.state_unavailable")
                        })?;
                    active
                        .history_lease()
                        .ensure_context(turn)
                        .map_err(store_error)?;
                    let now = time::OffsetDateTime::now_utc();
                    store
                        .seal_research_root(&parent.task_id, now)
                        .await
                        .map_err(store_error)?;
                    let children = store.list_subagents(parent).await.map_err(store_error)?;
                    !children.children.is_empty()
                        && !store
                            .claim_foreground_research_merge(
                                parent,
                                time::OffsetDateTime::now_utc(),
                            )
                            .await
                            .map_err(store_error)?
                }
                _ => false,
            };
            let report = if waiting_for_children {
                research_evidence::VerifiedResearchReport {
                    body: "Waiting for approved research tasks to finish.".to_owned(),
                    sources: Vec::new(),
                    gaps: Vec::new(),
                    evidence: Vec::new(),
                }
            } else {
                research_evidence::verify_report(
                    &run,
                    self.repos.core.tool_calls.as_ref(),
                    &visible,
                    draft,
                    parent_evidence,
                )
                .await?
            };
            turn.checkpoint().map_err(store_error)?;
            run.store
                .finish_research_run(&run.key, time::OffsetDateTime::now_utc())
                .await
                .map_err(store_error)?;
            self.tool_service()
                .authorize_execution_context(session, task, Some(turn))
                .await
                .map_err(|_| {
                    zen_agent_domain::RetrievalError::new("research.source_out_of_scope")
                })?;
            Ok(report)
        }
        .await;
        Some(verified)
    }
}
#[async_trait]
impl ModelCallStartRuntimePort for RuntimeArchitecture {
    fn model_call_capabilities(&self) -> (ChatModelCapabilityMetadata, bool) {
        (
            self.adapters.chat_model.capability_metadata(),
            self.adapters.chat_model.supports_tools(),
        )
    }

    async fn append_model_call_start_runtime_event(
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

    async fn resolve_model_call_visible_tools(
        &self,
        prompt_mode: crate::app::core_types::PromptExecutionMode,
        session: &zen_agent_domain::SessionRecord,
        turn: &crate::session::cancellation::TurnExecutionContext,
    ) -> anyhow::Result<crate::task::workflow::visible_tools::VisibleToolResolution> {
        self.services
            .tool
            .resolve_visible_tools_for_session(
                session,
                prompt_mode,
                Some(turn),
                self.model_call_capabilities().1,
                self.active_subagent_parent(session, turn).await?.is_some(),
            )
            .await
    }

    async fn transition_task_failed_with_runtime_effects(
        &self,
        executing_task: TaskRecord,
        reason: &str,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> anyhow::Result<TaskRecord> {
        self.transition_task_record_with_runtime_effects(
            executing_task,
            TaskLifecycleState::Failed,
            reason,
            task_events,
        )
        .await
    }
}

#[async_trait]
impl ModelLoopContextRuntimePort for RuntimeArchitecture {
    async fn allows_auxiliary_model_calls(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
    ) -> anyhow::Result<bool> {
        let Some(store) = self
            .options
            .retrieval_state
            .as_ref()
            .and_then(|state| state.run_store.as_ref())
        else {
            return Ok(true);
        };
        let turn = self
            .turn_cancellations
            .context(&session.session_id.0.to_string(), &task.turn_id)?;
        let run = store
            .get_research_run(&crate::retrieval::research_run::run_key_for_turn(
                session,
                task,
                turn.as_ref(),
            ))
            .await?;
        Ok(run.is_none_or(|usage| usage.root_task_id.is_none()))
    }
    async fn resolve_model_loop_frontier_policy(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<zen_agent_domain::ResolvedFrontierRuntimePolicy> {
        crate::app::frontier_rollout::resolve_frontier_runtime_policy(
            &self.options,
            self.frontier_runtime_policy_store(),
            workspace_id,
        )
        .await
    }

    async fn load_model_loop_frontier_context(
        &self,
        session: &SessionRecord,
        resolved: zen_agent_domain::ResolvedFrontierRuntimePolicy,
    ) -> anyhow::Result<crate::session::workflow::replay::SessionPromptContext> {
        crate::session::workflow::replay::load_submit_prompt_context_for_frontier_policy(
            resolved,
            &session.session_id,
            &session.workspace_id,
            self.repos.core.runtime_events.as_ref(),
            self.repos.memory_and_context.context_projections.as_ref(),
            &ContextCompressionPolicy::for_p4_m2(),
        )
        .await
    }

    fn frontier_context_budget_policy(&self) -> zen_agent_domain::ContextBudgetPolicy {
        self.options.context_budget_policy.clone()
    }

    fn frontier_projection_store(&self) -> Arc<dyn ContextProjectionStorePort> {
        self.repos.memory_and_context.context_projections.clone()
    }

    fn semantic_fold_runtime_dependencies(
        &self,
    ) -> crate::app::frontier_rollout::SemanticFoldRuntimeDependencies {
        crate::app::frontier_rollout::SemanticFoldRuntimeDependencies {
            token_owner: None,
            config: self.options.semantic_fold_runtime_config.clone(),
            renderer: self.options.semantic_renderer.clone(),
            provider_cost_estimator: self.options.provider_cost_estimator.clone(),
        }
    }

    async fn load_legacy_model_loop_events(
        &self,
        session: &SessionRecord,
    ) -> anyhow::Result<Vec<RuntimeEventRecord>> {
        load_model_loop_events_from_store_for_test(self.repos.core.runtime_events.as_ref(), session)
            .await
    }

    fn model_loop_pressure_input(
        &self,
        session: &SessionRecord,
        events: &[RuntimeEventRecord],
    ) -> PromptPressureInput {
        self.prompt_pressure_input(session, events, None)
    }

    async fn context_reduction_policy_for_workspace(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<zen_agent_domain::ContextReductionPolicy> {
        Ok(self
            .resolved_context_reduction_policy_for_workspace(workspace_id)
            .await?
            .policy)
    }

    async fn context_guard_state(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Option<zen_agent_domain::ContextGuardState>> {
        self.repos
            .memory_and_context
            .context_guard
            .get_context_guard_state(session_id)
            .await
    }

    async fn latest_compaction_replay_baseline_ranges(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Vec<crate::session::reduction::SourceSequenceRange>> {
        let checkpoint = self
            .repos
            .memory_and_context
            .context_projections
            .get_latest_compaction_checkpoint(session_id)
            .await?;
        Ok(checkpoint
            .map(|record| {
                vec![crate::session::reduction::SourceSequenceRange {
                    source_first_sequence_no: record.evidence.source_sequence_start,
                    source_last_sequence_no: record.evidence.source_sequence_end,
                }]
            })
            .unwrap_or_default())
    }

    async fn get_tool_output_projection(
        &self,
        tool_call_id: &str,
    ) -> anyhow::Result<Option<zen_agent_domain::ToolOutputContextProjectionRecord>> {
        self.repos
            .memory_and_context
            .context_projections
            .get_tool_output_projection(tool_call_id)
            .await
    }

    fn transcript_llm_projection_store(&self) -> Arc<dyn ContextProjectionStorePort> {
        self.repos.memory_and_context.context_projections.clone()
    }

    fn transcript_llm_summarizer(
        &self,
        owner: zen_agent_domain::UserId,
    ) -> Arc<dyn LlmCompactionSummarizer> {
        Arc::new(OwnedChatModelLlmCompactionSummarizer::for_owner(
            self.adapters.chat_model.clone(),
            owner,
        ))
    }

    fn transcript_llm_breaker_policy(&self) -> zen_agent_domain::LlmCompactionBreakerPolicy {
        self.options.llm_compaction_breaker_policy.clone()
    }

    fn transcript_llm_provider_label(&self) -> Option<String> {
        Some("chat_model".to_owned())
    }

    fn transcript_llm_model_label(
        &self,
        policy: &zen_agent_domain::ContextReductionPolicy,
    ) -> Option<String> {
        policy.transcript_summarizer_model.clone()
    }

    async fn upsert_context_guard_state(
        &self,
        state: zen_agent_domain::ContextGuardState,
    ) -> anyhow::Result<()> {
        self.repos
            .memory_and_context
            .context_guard
            .upsert_context_guard_state(state)
            .await?;
        Ok(())
    }

    async fn insert_compaction_checkpoint(
        &self,
        checkpoint: zen_agent_domain::CompactionCheckpointRecord,
    ) -> anyhow::Result<()> {
        self.repos
            .memory_and_context
            .context_projections
            .insert_compaction_checkpoint(checkpoint)
            .await?;
        Ok(())
    }

    async fn append_model_loop_context_runtime_event(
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

    async fn append_model_loop_reduction_metric_sample(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        trace: &PromptAssemblyTrace,
    ) -> anyhow::Result<()> {
        self.append_reduction_metric_sample_from_trace(
            &session.session_id,
            &executing_task.task_id,
            trace,
        )
        .await
    }
}

#[async_trait]
impl PromptSubmitExecutor for RuntimeArchitecture {
    fn ensure_parallel_research_available(&self) -> anyhow::Result<()> {
        self.ensure_parallel_research_qualified()
    }

    async fn start_parallel_research_root(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
    ) -> anyhow::Result<()> {
        let scope = self.parallel_research_scope().await?;
        let now = time::OffsetDateTime::now_utc();
        let store = self
            .options()
            .subagent_runs
            .as_ref()
            .ok_or_else(|| anyhow!("subagent.disabled"))?;
        store
            .open_research_root(zen_agent_ports::NewResearchRoot {
                model_profile_id: zen_agent_ports::current_model_route_scope()
                    .and_then(|s| s.profile_id),
                parent: zen_agent_ports::DelegationParent {
                    task_id: task.task_id.clone(),
                    session_id: session.session_id.clone(),
                    owner_id: session.owner_id.0,
                    turn_id: Uuid::parse_str(&task.turn_id)?,
                },
                workspace_id: session.workspace_id.clone(),
                project_id: session.project_id.map(|p| p.0.to_string()),
                policy_digest: self.subagent_policy_revision().into(),
                web_config_digest: scope.web_config_digest,
                research_digest: scope.research_digest,
                deadline_us: ((now + time::Duration::minutes(30)).unix_timestamp_nanos() / 1000)
                    .try_into()?,
                parent_limit: self.parallel_parent_limit()?,
                now,
            })
            .await?;
        self.start_research_run(session, task).await
    }
    fn ensure_subagents_available(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.options().subagents.enabled && self.options().subagent_runs.is_some(),
            "subagent.disabled"
        );
        Ok(())
    }
    fn ensure_research_workflow_available(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.options
                .web_retrieval
                .as_ref()
                .and_then(|web| web.snapshot())
                .is_some_and(|web| web.config.profile().research_workflow_enabled),
            "research.workflow_disabled"
        );
        anyhow::ensure!(
            self.options
                .retrieval_state
                .as_ref()
                .is_some_and(|state| state.run_store.is_some()),
            "research.state_unavailable"
        );
        Ok(())
    }

    async fn start_research_run(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
    ) -> anyhow::Result<()> {
        let store = self
            .options
            .retrieval_state
            .as_ref()
            .and_then(|state| state.run_store.as_ref())
            .ok_or_else(|| anyhow!("research.state_unavailable"))?;
        store
            .start_research_run(
                &crate::retrieval::research_run::run_key(session, task),
                time::OffsetDateTime::now_utc(),
            )
            .await
    }

    fn register_foreground_turn(
        &self,
        session_id: &SessionId,
        turn_id: &str,
        task_id: &zen_agent_domain::TaskId,
    ) -> anyhow::Result<crate::session::cancellation::TurnExecutionContext> {
        self.turn_cancellations.register(
            crate::session::cancellation::TurnKey {
                session_id: session_id.0.to_string(),
                turn_id: turn_id.to_owned(),
            },
            task_id.0.to_string(),
        )
    }

    fn abandon_foreground_turn(
        &self,
        context: &crate::session::cancellation::TurnExecutionContext,
    ) {
        self.turn_cancellations.abandon(context);
    }

    async fn bind_history_ingress(
        &self,
        context: &crate::session::cancellation::TurnExecutionContext,
        session: &SessionRecord,
        ingress: &crate::session::api::TrustedIngressContext,
    ) {
        context
            .bind_history_ingress_with_sessions(session, ingress, self.repos.core.sessions.as_ref())
            .await;
    }

    async fn fail_prompt_continuation(
        &self,
        prepared: PreparedPromptSubmit,
        _reason: &str,
    ) -> anyhow::Result<()> {
        use crate::session::cancellation::TurnTerminalOutcome;

        let turn_context = prepared.turn_context;
        if !turn_context.try_claim_terminal(TurnTerminalOutcome::Failed) {
            return Ok(());
        }
        let result = async {
            let task = self
                .repos
                .core
                .tasks
                .get_task(&prepared.planned_task.task_id)
                .await?
                .ok_or_else(|| anyhow!("prompt.continuation.task_not_found"))?;
            let previous_state = task.lifecycle_state.as_str().to_owned();
            let mut task_events = self
                .task_service()
                .list_task_event_records(&task.task_id)
                .await?;
            let failed_task = if task.lifecycle_state == TaskLifecycleState::Failed {
                task
            } else {
                self.transition_task_record_with_runtime_effects(
                    task,
                    TaskLifecycleState::Failed,
                    "prompt continuation failed after early acknowledgement",
                    &mut task_events,
                )
                .await?
            };
            let mut next_sequence_no = self
                .repos
                .core
                .runtime_events
                .list_session_events(&failed_task.session_id)
                .await?
                .into_iter()
                .map(|event| event.sequence_no)
                .max()
                .unwrap_or(0)
                + 1;
            let failed_event = self
                .append_runtime_event(
                    &failed_task.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::AssistantTurnFailed,
                    serde_json::to_string(&AssistantTurnFailedPayload {
                        task_id: failed_task.task_id.0.to_string(),
                        turn_id: failed_task.turn_id.clone(),
                        category: "internal".to_owned(),
                        exhausted: true,
                        recovery_path: "early_ack_continuation".to_owned(),
                        provider: String::new(),
                        model: String::new(),
                        display_message: "Prompt continuation failed.".to_owned(),
                    })?,
                )
                .await?;
            let terminal_sequence = if previous_state == TaskLifecycleState::Failed.as_str() {
                failed_event.sequence_no
            } else {
                self.append_task_state_changed_event(
                    &failed_task.session_id,
                    &mut next_sequence_no,
                    &failed_task.task_id,
                    &previous_state,
                    failed_task.lifecycle_state.as_str(),
                    "prompt continuation failed after early acknowledgement",
                )
                .await?
                .sequence_no
            };
            turn_context.persist_terminal(terminal_sequence as u64)
        }
        .await;
        if result.is_err() {
            turn_context.quarantine();
        }
        result
    }

    fn persist_foreground_terminal(
        &self,
        context: &crate::session::cancellation::TurnExecutionContext,
        last_sequence_no: u64,
    ) -> anyhow::Result<()> {
        self.turn_cancellations
            .persist_terminal(context, last_sequence_no)
    }

    async fn apply_foreground_tool_failure(
        &self,
        failure: crate::app::core_types::ToolCallFailureOutcome,
        turn_context: crate::session::cancellation::TurnExecutionContext,
        fallback_task: TaskRecord,
    ) -> anyhow::Result<()> {
        self.apply_foreground_tool_failure_with_terminal(failure, turn_context, fallback_task)
            .await
    }

    async fn prepare_submit_session(
        &self,
        input: PreparedSubmitSessionInput,
    ) -> anyhow::Result<PreparedSubmitSessionOutcome> {
        let PreparedSubmitSessionInput {
            session_id,
            ingress,
        } = input;
        self.turn_cancellations
            .ensure_session_available(&session_id)?;
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self.session_service().get_record(&session_id).await? else {
            return Err(anyhow!("session not found"));
        };
        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Err(anyhow!("session interrupted"));
        }
        let ingress = self
            .services
            .session
            .bind_ingress(&session_id, ingress)
            .await?;
        Ok(PreparedSubmitSessionOutcome { session, ingress })
    }

    async fn resolve_submit_skill_attachments(
        &self,
        session: &SessionRecord,
        skill_names: &[String],
    ) -> anyhow::Result<SkillAttachmentResolution> {
        self.services
            .extensions
            .resolve_effective_turn_skill_attachments(session, skill_names)
            .await
    }

    async fn load_submit_prompt_context(
        &self,
        input: PreparedSubmitPromptContextInput,
    ) -> anyhow::Result<PreparedSubmitPromptContextOutcome> {
        let PreparedSubmitPromptContextInput {
            session,
            allow_llm_compaction,
        } = input;
        let resolved_frontier = crate::app::frontier_rollout::resolve_frontier_runtime_policy(
            &self.options,
            self.frontier_runtime_policy_store(),
            &session.workspace_id,
        )
        .await?;
        let mut prompt_context =
            crate::session::workflow::replay::load_submit_prompt_context_for_frontier_policy(
                resolved_frontier,
                &session.session_id,
                &session.workspace_id,
                &*self.repos.core.runtime_events,
                &*self.repos.memory_and_context.context_projections,
                &ContextCompressionPolicy::for_p4_m2(),
            )
            .await?;
        if allow_llm_compaction {
            self.apply_optional_llm_compaction_to_prompt_context(&session, &mut prompt_context)
                .await?;
        }
        Ok(PreparedSubmitPromptContextOutcome { prompt_context })
    }

    async fn create_submit_prompt_task(
        &self,
        session: &SessionRecord,
        prompt_text: String,
        reserved_task_id: Option<TaskId>,
        turn_id: String,
        subagent_preset: Option<zen_agent_domain::SubagentPreset>,
    ) -> anyhow::Result<TaskRecord> {
        Ok(crate::app::contracts::TaskCommands::create_prompt_task(
            self.task_service(),
            session,
            prompt_text,
            reserved_task_id,
            turn_id,
            subagent_preset,
        )
        .await?
        .task)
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
        let mut task_events = self
            .task_service()
            .list_task_event_records(&planned_task.task_id)
            .await?;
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
            planned_task,
            prompt_text,
            memory_authority,
            mut next_sequence_no,
        } = input;
        self.record_submit_user_prompt(
            &session,
            &planned_task,
            &prompt_text,
            memory_authority,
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
            None,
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
        self.task_service()
            .register_background_prompt(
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
            .task_service()
            .list_task_event_records(&input.executing_task.task_id)
            .await?;
        RuntimeArchitecture::execute_tool_prompt(
            self,
            input.session,
            input.next_sequence_no,
            input.executing_task,
            task_events,
            tool_prompt,
            input.approval_source,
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
            .task_service()
            .list_task_event_records(&input.executing_task.task_id)
            .await?;
        self.create_prompt_approval_request(
            input.session,
            input.next_sequence_no,
            input.prompt_text,
            input.executing_task,
            task_events,
            requested_action,
            input.approval_source,
            input.ingress,
        )
        .await
    }

    async fn prepare_model_prompt(
        &self,
        input: PreparedInlinePromptSubmit,
    ) -> anyhow::Result<PreparedModelPromptContext> {
        // A new submission may reuse both compressed and uncompressed
        // results. Verify grants before any auxiliary renderer sees history.
        self.revalidate_replay_history(
            &input.session,
            &input.turn_context,
            input.prompt_context.latest_sequence_no,
        )
        .await?;
        let pressure_input = self.prompt_pressure_input(
            &input.session,
            &input.prompt_context.replay_events,
            input.prompt_context.through_sequence_no,
        );
        let knowledge_deadline = time::OffsetDateTime::now_utc()
            + time::Duration::milliseconds(
                crate::app::services::knowledge::prompt_knowledge_timeout_millis(),
            );
        let allow_auxiliary_model_calls = self
            .allows_auxiliary_model_calls(&input.session, &input.executing_task)
            .await?;
        let prompt_context_future = self.build_prompt_context_snapshot_from_loaded_context(
            &input.session,
            input.prompt_context.clone(),
            &input.prompt_text,
            &input.skill_resolution,
            input.channel_evidence_snapshot.clone(),
            pressure_input,
            knowledge_deadline,
            input.turn_context.cancellation_token(),
            allow_auxiliary_model_calls,
        );
        let prompt_context_snapshot = tokio::select! {
            biased;
            _ = input.turn_context.cancelled() => return Err(anyhow!("turn.cancelled")),
            result = prompt_context_future => result,
        };
        input.turn_context.checkpoint()?;
        use crate::session::context_planning::preparation::ProviderAttemptPreparationError;
        if let Some(ProviderAttemptPreparationError::RequiredSkillOverBudget) =
            prompt_context_snapshot
                .as_ref()
                .err()
                .and_then(|error| error.downcast_ref())
        {
            let mut next = input.next_sequence_no;
            self.record_budget_blocked_skills(
                &input.session,
                &input.executing_task,
                &input.skill_resolution,
                &mut next,
            )
            .await?;
            self.transition_task_and_record_runtime_event(
                &input.session.session_id,
                input.executing_task,
                TaskLifecycleState::Failed,
                ProviderAttemptPreparationError::RequiredSkillOverBudget.kind(),
                &mut Vec::new(),
                &mut next,
            )
            .await?;
            return Err(ProviderAttemptPreparationError::RequiredSkillOverBudget.into());
        }
        let prompt_context_snapshot = prompt_context_snapshot?;
        let skill_index_entry_count = prompt_context_snapshot.skill_index.len() as u32;
        let skill_index_rendered_bytes = prompt_context_snapshot
            .prompt_sections
            .iter()
            .find(|section| section.kind == "skill_index" && section.state != "dropped")
            .map_or(0, |section| section.rendered_bytes as u32);
        let crate::session::context_service::PromptContextSnapshot {
            messages,
            mut prompt_trace,
            knowledge,
            context_planning_seed,
            ..
        } = prompt_context_snapshot;
        let mut messages = messages;
        let can_dispatch = knowledge.required_blocker.is_none();
        if let Some(manager) = self.program_async_manager().filter(|_| can_dispatch) {
            let notices = manager.drain_pending_wakeups(
                &input.session.workspace_id,
                &input.session.session_id.0.to_string(),
            );
            if let Some(block) =
                crate::app::program_async_manager::render_wakeup_notices_context(&notices)
            {
                let insert_at = if messages.first().is_some_and(|message| {
                    message.role == zen_agent_domain::ModelMessageRole::System
                }) {
                    1
                } else {
                    0
                };
                if let Some(baseline) = &mut prompt_trace.attempt_baseline {
                    baseline.include_wakeup(&block);
                }
                messages.insert(insert_at, zen_agent_domain::ModelMessage::system(block));
            }
        }
        if can_dispatch {
            let manager = self.shell_async_manager();
            let notices = manager.drain_pending_wakeups(
                &input.session.workspace_id,
                &input.session.session_id.0.to_string(),
            );
            if let Some(block) =
                crate::app::shell_async_manager::render_shell_wakeup_notices_context(&notices)
            {
                let insert_at = if messages.first().is_some_and(|message| {
                    message.role == zen_agent_domain::ModelMessageRole::System
                }) {
                    1
                } else {
                    0
                };
                if let Some(baseline) = &mut prompt_trace.attempt_baseline {
                    baseline.include_wakeup(&block);
                }
                messages.insert(insert_at, zen_agent_domain::ModelMessage::system(block));
            }
        }
        let context_evidence_base =
            crate::session::context_evidence::AttemptEvidenceBase::from_trace(&mut prompt_trace);
        Ok(PreparedModelPromptContext {
            inline: input,
            messages,
            prompt_trace,
            knowledge,
            skill_index_entry_count,
            skill_index_rendered_bytes,
            context_planning_seed,
            context_evidence_base,
        })
    }

    async fn emit_knowledge_retrieval_signal(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<()> {
        if input.skill_index_entry_count > 0 {
            let payload = zen_agent_domain::SkillPromptIndexMeasuredPayload::new(
                input.inline.session.session_id.0.to_string(),
                input.skill_index_entry_count,
                input.skill_index_rendered_bytes,
                time::OffsetDateTime::now_utc().unix_timestamp(),
            )?;
            self.append_runtime_event(
                &input.inline.session.session_id,
                next_sequence_no,
                RuntimeEventKind::SkillPromptIndexMeasured,
                serde_json::to_string(&payload)?,
            )
            .await?;
        }
        self.record_prompt_sources(
            &input.inline.session,
            &input.inline.turn_context,
            &input.knowledge,
            next_sequence_no,
        )
        .await
    }

    async fn abort_model_prompt_if_knowledge_blocked(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<Option<SubmitPromptResult>> {
        if input.knowledge.required_blocker.is_none() {
            return Ok(None);
        }
        let previous_state = input
            .inline
            .executing_task
            .lifecycle_state
            .as_str()
            .to_owned();
        let reason = "knowledge.required_backend_unavailable";
        let mut task_events = Vec::new();
        let failed_task = self
            .transition_task_record_with_runtime_effects(
                input.inline.executing_task.clone(),
                TaskLifecycleState::Failed,
                reason,
                &mut task_events,
            )
            .await?;
        self.append_task_state_changed_event(
            &input.inline.session.session_id,
            next_sequence_no,
            &failed_task.task_id,
            &previous_state,
            failed_task.lifecycle_state.as_str(),
            reason,
        )
        .await?;
        self.fire_task_outcome_watch_triggers(
            &failed_task.task_id,
            &failed_task.lifecycle_state,
            time::OffsetDateTime::now_utc(),
        )
        .await?;
        Ok(Some(SubmitPromptResult {
            session_id: input.inline.session.session_id.0.to_string(),
            turn_id: failed_task.turn_id.clone(),
            lifecycle_state: input.inline.session.lifecycle_state.as_str().to_owned(),
            workspace_id: input.inline.session.workspace_id.clone(),
            assistant_text: String::new(),
            runtime_event_count: (*next_sequence_no - 1) as usize,
            last_event_type: Some(RuntimeEventKind::TaskStateChanged.as_str().to_owned()),
            task_id: failed_task.task_id.0.to_string(),
            task_lifecycle_state: failed_task.lifecycle_state.as_str().to_owned(),
            approval_request_id: None,
            approval_request_state: None,
            background_job_id: None,
            background_job_state: None,
        }))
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

    async fn abort_model_prompt_if_context_exhausted(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> anyhow::Result<Option<SubmitPromptResult>> {
        let reduction_policy = self
            .resolved_context_reduction_policy_for_workspace(&input.inline.session.workspace_id)
            .await?
            .policy;
        if !reduction_policy.new_reduction_stages_enabled {
            return Ok(None);
        }
        let guard_state = self
            .context_guard_store()
            .get_context_guard_state(&input.inline.session.session_id)
            .await?;
        let decision = evaluate_context_guard(
            guard_state.as_ref(),
            &reduction_policy,
            input.prompt_trace.used_context_units,
            input.prompt_trace.max_context_units,
        );
        let ReductionOutcome::ContextExhausted {
            utilization_pct, ..
        } = decision.outcome
        else {
            return Ok(None);
        };

        let mut trace = input.prompt_trace.clone();
        apply_context_exhausted_trace(
            &mut trace,
            utilization_pct,
            &decision.reason,
            ReductionInvocation::SubmitPrompt,
        );
        self.emit_context_signal(
            &input.inline.session.session_id,
            next_sequence_no,
            &input.inline.executing_task.task_id,
            &trace,
        )
        .await?;

        let previous_state = input
            .inline
            .executing_task
            .lifecycle_state
            .as_str()
            .to_owned();
        let reason = "context_exhausted: compaction_disabled_hard_limit";
        let mut task_events = Vec::new();
        let failed_task = self
            .transition_task_record_with_runtime_effects(
                input.inline.executing_task.clone(),
                TaskLifecycleState::Failed,
                reason,
                &mut task_events,
            )
            .await?;
        self.append_task_state_changed_event(
            &input.inline.session.session_id,
            next_sequence_no,
            &failed_task.task_id,
            &previous_state,
            failed_task.lifecycle_state.as_str(),
            reason,
        )
        .await?;
        self.fire_task_outcome_watch_triggers(
            &failed_task.task_id,
            &failed_task.lifecycle_state,
            time::OffsetDateTime::now_utc(),
        )
        .await?;

        Ok(Some(SubmitPromptResult {
            session_id: input.inline.session.session_id.0.to_string(),
            turn_id: failed_task.turn_id.clone(),
            lifecycle_state: input.inline.session.lifecycle_state.as_str().to_owned(),
            workspace_id: input.inline.session.workspace_id.clone(),
            assistant_text: String::new(),
            runtime_event_count: (*next_sequence_no - 1) as usize,
            last_event_type: Some(RuntimeEventKind::TaskStateChanged.as_str().to_owned()),
            task_id: failed_task.task_id.0.to_string(),
            task_lifecycle_state: failed_task.lifecycle_state.as_str().to_owned(),
            approval_request_id: None,
            approval_request_state: None,
            background_job_id: None,
            background_job_state: None,
        }))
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
        self.learning_service()
            .project_terminal_experience_for_task(task)
            .await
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

    async fn execute_model_completion_with_reactive_retry(
        &self,
        input: PreparedModelCompletionAttempt,
    ) -> anyhow::Result<PreparedModelCompletionAttemptResult> {
        let mut task_events = self
            .task_service()
            .list_task_event_records(&input.executing_task.task_id)
            .await?;
        let mut next_sequence_no = input.next_sequence_no;
        let completed = ModelCompletionReliabilityService::execute(
            self,
            ModelCompletionRetryInput {
                active_turn: crate::session::context_planning::preparation::ActiveTurn::Prompt,
                skill_resolution: Some(input.skill_resolution),
                turn_context: input.turn_context,
                session: input.session,
                executing_task: input.executing_task,
                messages: input.messages,
                metadata: input.metadata,
                tools: input.tools,
                context_planning_seed: input.context_planning_seed,
                context_evidence_base: input.context_evidence_base,
            },
            &mut task_events,
            &mut next_sequence_no,
        )
        .await?;
        Ok(PreparedModelCompletionAttemptResult {
            selected_skill_slots: completed.selected_skill_slots,
            completion: completed.completion,
            reasoning_content: completed.reasoning_content,
            request_tools: completed.request_tools,
            tool_name_projection: completed.tool_name_projection,
            next_sequence_no,
        })
    }

    async fn continue_model_completion_after_attempt(
        &self,
        input: PreparedModelCompletionContinuation,
    ) -> anyhow::Result<SubmitPromptResult> {
        let mut task_events = self
            .task_service()
            .list_task_event_records(&input.executing_task.task_id)
            .await?;
        ModelTurnLoopService::execute_model_turn_loop(
            self,
            ModelTurnLoopInput {
                turn_context: input.turn_context,
                session: input.session,
                executing_task: input.executing_task,
                messages: input.messages,
                next_sequence_no: input.next_sequence_no,
                prompt_mode: input.prompt_mode,
                initial_completion: Some(ModelTurnLoopInitialCompletion::Completion {
                    completion: input.initial_completion,
                    reasoning_content: input.initial_reasoning_content,
                    request_tools: input.request_tools,
                    tool_name_projection: input.tool_name_projection,
                }),
                approval_source: input.approval_source,
                max_model_tool_turns: self
                    .options()
                    .max_model_tool_turns
                    .unwrap_or(MAX_MODEL_TOOL_TURNS),
                unknown_or_invisible_reject_count: 0,
                context_planning_seed: input.context_planning_seed,
                context_evidence_base: input.context_evidence_base,
            },
            &mut task_events,
        )
        .await
    }
}

fn channel_stream_supervisor_outcome_handles_task_completion_delivery(
    terminal_state: &str,
) -> bool {
    matches!(
        terminal_state,
        "stream_finalized"
            | "atomic_fallback"
            | "stream_abandoned"
            | "skipped_empty_final_text"
            | "skipped_missing_thread_binding"
    )
}

fn channel_prompt_evidence_payload_from_diagnostic(
    evidence: crate::ChannelPromptEvidenceSnapshot,
) -> ChannelPromptEvidenceRecordedPayload {
    ChannelPromptEvidenceRecordedPayload {
        task_id: evidence.task_id,
        channel_trace_id: evidence.channel_trace_id,
        adapter_id: evidence.adapter_id,
        channel_kind: evidence.channel_kind,
        risk_class: evidence.risk_class,
        external_message_id: evidence.external_message_id,
        external_thread_id: evidence.external_thread_id,
        external_user_id: evidence.external_user_id,
        identity_binding_id: evidence.identity_binding_id,
        thread_binding_id: evidence.thread_binding_id,
        binding_state: evidence.binding_state,
        attachment_skipped_reason: evidence.attachment_skipped_reason,
        ingress_diagnostic_id: evidence.ingress_diagnostic_id,
        source_ingress_event_id: evidence.source_ingress_event_id,
        delivery_target: evidence.delivery_target,
    }
}

#[async_trait]
impl ModelLoopControlRuntimePort for RuntimeArchitecture {
    async fn transition_task_failed_with_runtime_effects(
        &self,
        executing_task: TaskRecord,
        reason: &str,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> anyhow::Result<TaskRecord> {
        self.transition_task_record_with_runtime_effects(
            executing_task,
            TaskLifecycleState::Failed,
            reason,
            task_events,
        )
        .await
    }

    async fn persist_failed_turn_terminal(
        &self,
        turn_context: &crate::session::cancellation::TurnExecutionContext,
        previous_state: &str,
        failed_task: &TaskRecord,
        reason: &str,
    ) -> anyhow::Result<()> {
        self.persist_failed_turn_terminal_event(turn_context, previous_state, failed_task, reason)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::channel_stream_supervisor_outcome_handles_task_completion_delivery;

    #[test]
    fn task_completion_hook_treats_stream_abandoned_as_handled() {
        assert!(
            channel_stream_supervisor_outcome_handles_task_completion_delivery("stream_abandoned")
        );
    }
}
