#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ModelChatRequestRuntimePort
    for SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    fn model_supports_streaming(&self) -> bool {
        self.chat_model.supports_streaming()
    }

    async fn complete_model_request(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<ChatCompletionResult> {
        self.chat_model.complete(request).await
    }

    async fn stream_model_request(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<zen_agent_ports::ChatModelStream> {
        self.chat_model.stream(request).await
    }

    async fn record_stream_assistant_delta(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        delta: String,
        delta_index: u32,
    ) -> Result<()> {
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::AssistantDelta,
            serde_json::to_string(&PromptExecutionWorkflow::assistant_delta_payload(
                task_id.to_owned(),
                delta,
                delta_index,
                false,
            ))?,
        )
        .await?;
        Ok(())
    }

    async fn record_stream_assistant_thinking_delta(
        &self,
        session_id: &SessionId,
        task_id: &str,
        next_sequence_no: &mut i64,
        delta: String,
        delta_index: u32,
    ) -> Result<()> {
        self.append_runtime_event(
            session_id,
            next_sequence_no,
            RuntimeEventKind::AssistantThinkingDelta,
            serde_json::to_string(&PromptExecutionWorkflow::assistant_thinking_delta_payload(
                task_id.to_owned(),
                delta,
                delta_index,
            ))?,
        )
        .await?;
        Ok(())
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
    ) -> Result<()> {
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
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ModelCompletionRetryRuntimePort
    for SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn execute_model_completion_request(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        request: ChatCompletionRequest,
    ) -> Result<ChatCompletionResult> {
        self.execute_chat_model_request(
            &session.session_id,
            &executing_task.task_id.0.to_string(),
            next_sequence_no,
            metadata,
            request,
        )
        .await
    }

    async fn record_provider_error_classified(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        metadata: &ChatModelCapabilityMetadata,
        normalized: &zen_agent_domain::NormalizedProviderError,
    ) -> Result<()> {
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
        let _ = self
            .transition_task(
                executing_task,
                TaskLifecycleState::Failed,
                "model completion failed",
                task_events,
            )
            .await;
    }

    async fn latest_reactive_retry_checkpoint(
        &self,
        session: &SessionRecord,
    ) -> Option<zen_agent_domain::CompactionCheckpointRecord> {
        self.context_projection_store
            .get_latest_compaction_checkpoint(&session.session_id)
            .await
            .ok()
            .flatten()
    }

    fn prepare_reactive_retry_compaction(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        normalized: &zen_agent_domain::NormalizedProviderError,
        latest_checkpoint: Option<&zen_agent_domain::CompactionCheckpointRecord>,
        messages: &[ModelMessage],
    ) -> Result<PreparedReactiveRetryCompaction> {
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
    ) -> Result<()> {
        self.apply_optional_llm_compaction_to_reactive_retry(session, prepared_retry)
            .await
    }

    async fn store_reactive_retry_checkpoint(
        &self,
        prepared_retry: &PreparedReactiveRetryCompaction,
    ) {
        let _ = self
            .context_projection_store
            .insert_compaction_checkpoint(prepared_retry.checkpoint.clone())
            .await;
        self.observe_hook_lifecycle_best_effort(HookLifecycleEvent::CompactionCheckpoint)
            .await;
    }

    async fn record_reactive_retry_attempt(
        &self,
        session: &SessionRecord,
        next_sequence_no: &mut i64,
        payload: zen_agent_domain::ReactiveRetryAttemptRecordedPayload,
    ) -> Result<()> {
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
    ) -> Result<()> {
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
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ModelCallStartRuntimePort
    for SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    fn model_call_capabilities(&self) -> (ChatModelCapabilityMetadata, bool) {
        (
            self.chat_model.capability_metadata(),
            self.chat_model.supports_tools(),
        )
    }

    async fn record_model_call_started(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        metadata: &ChatModelCapabilityMetadata,
        next_sequence_no: &mut i64,
    ) -> Result<()> {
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
        prompt_mode: PromptExecutionMode,
    ) -> Result<VisibleToolResolution> {
        self.resolve_visible_tools_for_prompt_mode(prompt_mode)
            .await
    }

    async fn fail_unsupported_model_call_tools(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        normalized: &zen_agent_domain::NormalizedProviderError,
        metadata: &ChatModelCapabilityMetadata,
    ) -> Result<()> {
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
        let _ = self
            .transition_task(
                executing_task,
                TaskLifecycleState::Failed,
                &normalized.message,
                task_events,
            )
            .await;
        Ok(())
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ApprovedToolContinuationRuntimePort
    for SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn prepare_approved_tool_continuation(
        &self,
        resolution: crate::app::core_types::ApprovalResponseResolution,
    ) -> Result<crate::app::core_types::ApprovedToolContinuationPreparation> {
        self.runtime_architecture
            .prepare_approved_tool_continuation(resolution)
            .await
    }

    async fn load_approved_tool_session(&self, session_id: &SessionId) -> Result<SessionRecord> {
        self.session_store
            .get_session(session_id)
            .await?
            .ok_or_else(|| anyhow!("session not found"))
    }

    async fn execute_approved_tool_call(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> Result<RegisteredToolExecutionOutcome> {
        self.runtime_architecture
            .execute_approved_tool_call(self, input)
            .await
    }

    async fn compact_approved_tool_outcome_for_replay(
        &self,
        session: &SessionRecord,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> Result<()> {
        self.compact_executed_tool_outcome_for_replay(session, outcome)
            .await
    }

    async fn apply_approved_tool_transition(
        &self,
        session_id: &SessionId,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> Result<()> {
        self.runtime_architecture
            .apply_recommended_tool_transition(self, session_id, outcome)
            .await
    }

    async fn list_approved_tool_task_events(
        &self,
        task: &TaskRecord,
    ) -> Result<Vec<TaskEventRecord>> {
        self.runtime_architecture
            .list_task_event_records(&task.task_id)
            .await
    }

    async fn continue_approved_tool_model_loop(
        &self,
        replay: ApprovedToolModelLoopReplay,
        next_sequence_no: i64,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<TaskRecord> {
        let continued = ModelTurnLoopService::execute_model_turn_loop(
            self,
            ModelTurnLoopInput {
                session: replay.session,
                executing_task: replay.executing_task,
                messages: replay.messages,
                next_sequence_no,
                prompt_mode: PromptExecutionMode::Normal,
                initial_completion: None,
            },
            task_events,
        )
        .await?;
        let continued_task_id = TaskId(
            Uuid::parse_str(&continued.task_id)
                .map_err(|error| anyhow!("invalid continued task id: {error}"))?,
        );
        self.task_store
            .get_task(&continued_task_id)
            .await?
            .ok_or_else(|| anyhow!("continued task not found"))
    }

    async fn complete_stub_tool_result(
        &self,
        session: SessionRecord,
        outcome: RegisteredToolExecutionOutcome,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<ApprovedToolContinuationTaskOutcome> {
        let mut next_sequence_no = outcome.next_sequence_no;
        let completed = ModelAssistantCompletionService::complete_final_assistant_model_turn(
            self,
            FinalAssistantCompletionInput::stub_tool_completion(
                session,
                outcome.task,
                format!("stub-tool: {}", outcome.tool_result_message.content),
            ),
            task_events,
            &mut next_sequence_no,
        )
        .await?;
        Ok(ApprovedToolContinuationTaskOutcome {
            task_id: completed.task_id,
            task_lifecycle_state: completed.task_lifecycle_state,
        })
    }

    async fn load_approved_tool_prompt_context(
        &self,
        session: &SessionRecord,
    ) -> Result<SessionPromptContext> {
        load_or_rebuild_session_prompt_context(
            &session.session_id,
            &session.workspace_id,
            &self.runtime_event_store,
            &self.context_projection_store,
            &ContextCompressionPolicy::for_p4_m2(),
        )
        .await
    }

    async fn load_approved_tool_memory_context(
        &self,
        session: &SessionRecord,
    ) -> ApprovedToolMemoryContext {
        match self
            .memory_store
            .list_memories_for_context(&session.workspace_id, Some(&session.session_id))
            .await
        {
            Ok(memories) if memories.is_empty() => ApprovedToolMemoryContext {
                memories,
                recall_state: MemoryRuntimeState::Skipped.as_note_str().to_owned(),
                recall_error: None,
                recall_note: "no_memory_blocks".to_owned(),
            },
            Ok(memories) => ApprovedToolMemoryContext {
                memories,
                recall_state: MemoryRuntimeState::Ok.as_note_str().to_owned(),
                recall_error: None,
                recall_note: "used".to_owned(),
            },
            Err(error) => ApprovedToolMemoryContext {
                memories: Vec::new(),
                recall_state: MemoryRuntimeState::Degraded.as_note_str().to_owned(),
                recall_error: Some(classify_memory_error_category(&error.to_string())),
                recall_note: "fallback_without_memory".to_owned(),
            },
        }
    }

    async fn load_approved_tool_profile_context(
        &self,
        session: &SessionRecord,
    ) -> ApprovedToolProfileContext {
        match self
            .profile_fact_store
            .list_active_profile_facts_for_context(&session.workspace_id, 16)
            .await
        {
            Ok(profile_facts) if profile_facts.is_empty() => ApprovedToolProfileContext {
                profile_facts,
                context_state: "skipped".to_owned(),
                context_note: "no_profile_facts".to_owned(),
            },
            Ok(profile_facts) => ApprovedToolProfileContext {
                profile_facts,
                context_state: "ok".to_owned(),
                context_note: "used".to_owned(),
            },
            Err(_) => ApprovedToolProfileContext {
                profile_facts: Vec::new(),
                context_state: "degraded".to_owned(),
                context_note: "fallback_without_profile".to_owned(),
            },
        }
    }

    async fn build_approved_tool_replay_events(
        &self,
        prompt_context: &SessionPromptContext,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.build_replay_events_with_compacted_tool_outputs(&prompt_context.replay_events)
            .await
    }

    async fn emit_approved_tool_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        trace: &PromptAssemblyTrace,
    ) -> Result<()> {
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
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ModelLoopContextRuntimePort
    for SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn load_model_loop_events(
        &self,
        session: &SessionRecord,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.runtime_event_store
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
    ) -> Result<()> {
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
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ModelTurnLoopRuntimePort
    for SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn emit_repeated_model_loop_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        messages: &[ModelMessage],
        next_sequence_no: &mut i64,
    ) -> Result<()> {
        self.emit_repeated_model_loop_context_signal(
            session,
            executing_task,
            messages,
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
        prompt_mode: PromptExecutionMode,
    ) -> Result<(ChatModelCapabilityMetadata, Vec<zen_agent_domain::ToolSpec>)> {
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
    ) -> Result<ChatCompletionResult> {
        self.execute_model_completion_with_reactive_retry(
            session,
            executing_task,
            task_events,
            messages,
            next_sequence_no,
            metadata,
            tools,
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
    ) -> Result<SubmitPromptResult> {
        self.complete_final_assistant_model_turn(
            session,
            executing_task,
            task_events,
            next_sequence_no,
            assistant_text,
        )
        .await
    }

    async fn handle_model_tool_calls_outcome(
        &self,
        input: ModelToolCallsOutcomeInput,
        task_events: &mut Vec<TaskEventRecord>,
        messages: &mut Vec<ModelMessage>,
        next_sequence_no: &mut i64,
    ) -> Result<LegacyModelToolCallsOutcome> {
        self.handle_model_tool_calls_outcome(input, task_events, messages, next_sequence_no)
            .await
    }

    async fn fail_exhausted_model_tool_loop(
        &self,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<SubmitPromptResult> {
        self.fail_exhausted_model_tool_loop(executing_task, task_events)
            .await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ModelLoopControlRuntimePort
    for SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn fail_model_loop_task(
        &self,
        executing_task: TaskRecord,
        reason: &'static str,
        task_events: &mut Vec<TaskEventRecord>,
    ) {
        let _ = self
            .transition_task(
                executing_task,
                TaskLifecycleState::Failed,
                reason,
                task_events,
            )
            .await;
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ModelAssistantCompletionRuntimePort
    for SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn persist_final_assistant_turn(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        assistant_text: String,
        completion_reason: &'static str,
        write_assistant_delta: Option<bool>,
    ) -> Result<ToolExecutionAppOutcome> {
        self.persist_assistant_turn_and_complete_task(
            &session.session_id,
            executing_task,
            task_events,
            next_sequence_no,
            assistant_text,
            completion_reason,
            write_assistant_delta.unwrap_or_else(|| !self.chat_model.supports_streaming()),
        )
        .await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ModelToolCallRuntimePort
    for SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn fail_model_tool_calls_task(
        &self,
        executing_task: TaskRecord,
        reason: &'static str,
        task_events: &mut Vec<TaskEventRecord>,
    ) {
        let _ = self
            .transition_task(
                executing_task,
                TaskLifecycleState::Failed,
                reason,
                task_events,
            )
            .await;
    }

    async fn record_model_tool_calls_completed(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
    ) -> Result<()> {
        self.append_runtime_event(
            &session.session_id,
            next_sequence_no,
            RuntimeEventKind::ModelCallCompleted,
            serde_json::to_string(&PromptExecutionWorkflow::model_call_completed_payload(
                executing_task.task_id.0.to_string(),
                "TOOL_CALLS",
                0,
            ))?,
        )
        .await?;
        Ok(())
    }

    async fn execute_model_requested_tool_call(
        &self,
        session: SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        tool_call: ModelToolCall,
        next_sequence_no: i64,
    ) -> Result<RegisteredToolCallAppOutcome> {
        SessionRuntimeAppService::execute_model_requested_tool_call(
            self,
            session,
            executing_task,
            task_events,
            tool_call,
            next_sequence_no,
        )
        .await
    }
}

#[async_trait]
impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> PromptSubmitExecutor
    for SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort,
    TE: TaskEventStorePort,
    TC: ToolCallStorePort,
    AR: ApprovalRequestStorePort,
    BJ: BackgroundJobStorePort,
    N: MemoryStorePort + MemoryEvidenceStorePort,
    P: ContextProjectionStorePort,
    R: ToolRegistryPort,
    X: ToolExecutorPort,
    M: ChatModelPort,
    Y: PolicyEvaluatorPort,
    Z: BudgetLedgerPort,
    Q: SandboxProfileCatalogPort,
    K: ExtensionCatalogPort,
    H: ExperienceRecordStorePort + LearningIntentStorePort + Sync,
    I: ProfileFactStorePort,
    J: SkillCandidateStorePort,
    L: SkillRegistryStorePort,
    G: GatewayBindingStorePort + ChannelStorePort,
    U: StewardshipStorePort + AutonomyStorePort,
{
    async fn prepare_submit_session(
        &self,
        input: PreparedSubmitSessionInput,
    ) -> Result<PreparedSubmitSessionOutcome> {
        let PreparedSubmitSessionInput { session_id } = input;
        let session_id = SessionId(Uuid::parse_str(&session_id)?);
        let Some(session) = self
            .runtime_architecture
            .get_session_record(&session_id)
            .await?
        else {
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
    ) -> Result<SkillAttachmentResolution> {
        self.resolve_skill_attachments(&session.workspace_id, skill_names)
            .await
    }

    async fn load_submit_prompt_context(
        &self,
        input: PreparedSubmitPromptContextInput,
    ) -> Result<PreparedSubmitPromptContextOutcome> {
        let PreparedSubmitPromptContextInput { session } = input;
        let mut prompt_context = load_or_rebuild_session_prompt_context(
            &session.session_id,
            &session.workspace_id,
            &self.runtime_event_store,
            &self.context_projection_store,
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
    ) -> Result<TaskRecord> {
        self.runtime_architecture
            .create_prompt_task(session, prompt_text)
            .await
    }

    async fn evaluate_prepared_submit_guard(
        &self,
        input: PreparedPromptGuardInput,
    ) -> Result<PreparedPromptGuardOutcome> {
        let PreparedPromptGuardInput {
            session,
            prompt_text,
            planned_task,
            mut next_sequence_no,
            source_kind,
        } = input;
        let mut task_events = self
            .task_event_store
            .list_task_events(&planned_task.task_id)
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
        if guard_verdict.outcome != PromptGuardVerdictOutcome::Allow {
            let reason = match guard_verdict.outcome {
                PromptGuardVerdictOutcome::Review => {
                    format!("prompt guard review required: {}", guard_verdict.detail)
                }
                PromptGuardVerdictOutcome::Block => {
                    format!("prompt guard blocked: {}", guard_verdict.detail)
                }
                PromptGuardVerdictOutcome::Allow => unreachable!(),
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

    async fn record_submit_user_prompt(&self, input: PreparedSubmitUserPromptInput) -> Result<i64> {
        let PreparedSubmitUserPromptInput {
            session,
            prompt_text,
            mut next_sequence_no,
        } = input;
        SessionRuntimeAppService::record_submit_user_prompt(
            self,
            &session,
            &prompt_text,
            &mut next_sequence_no,
            OffsetDateTime::now_utc(),
        )
        .await?;
        Ok(next_sequence_no)
    }

    async fn record_submit_evidence(
        &self,
        input: PreparedSubmitEvidenceInput,
    ) -> Result<PreparedSubmitEvidenceOutcome> {
        let PreparedSubmitEvidenceInput {
            session,
            planned_task,
            gateway_ingress,
            channel_evidence,
            mut next_sequence_no,
        } = input;
        let channel_evidence_snapshot = SessionRuntimeAppService::record_submit_evidence(
            self,
            &session,
            &planned_task,
            gateway_ingress.as_ref(),
            channel_evidence.as_ref(),
            &mut next_sequence_no,
            OffsetDateTime::now_utc(),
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
    ) -> Result<i64> {
        let PreparedSubmitSkillContextInput {
            session,
            planned_task,
            skill_resolution,
            mut next_sequence_no,
        } = input;
        SessionRuntimeAppService::record_submit_skill_context(
            self,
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
    ) -> Result<TaskExecutionState> {
        let task = self
            .runtime_architecture
            .transition_task_record(input.task, input.next, &input.reason)
            .await?;
        Ok(TaskExecutionState { task })
    }

    async fn register_background_prompt(
        &self,
        input: PreparedBackgroundPromptSubmit,
    ) -> Result<SubmitPromptResult> {
        self.register_background_prompt(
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
    ) -> Result<SubmitPromptResult> {
        let task_events = self
            .task_event_store
            .list_task_events(&input.executing_task.task_id)
            .await?;
        self.execute_tool_prompt(
            input.session,
            input.next_sequence_no,
            input.prompt_text,
            input.executing_task,
            task_events,
            tool_prompt,
        )
        .await
    }

    async fn reject_retired_tool_alias(
        &self,
        input: PreparedInlinePromptSubmit,
    ) -> Result<SubmitPromptResult> {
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
    ) -> Result<SubmitPromptResult> {
        self.execute_prepared_approval_prompt(PreparedApprovalPromptRequest {
            inline: input,
            requested_action,
        })
        .await
    }

    async fn prepare_model_prompt(
        &self,
        input: PreparedInlinePromptSubmit,
    ) -> Result<PreparedModelPromptContext> {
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
        let PromptContextSnapshot {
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
    ) -> Result<()> {
        self.emit_context_signal(
            &input.inline.session.session_id,
            next_sequence_no,
            &input.inline.executing_task.task_id,
            &input.prompt_trace,
        )
        .await?;
        Ok(())
    }

    async fn append_inline_execution_started(
        &self,
        input: &PreparedModelPromptContext,
        next_sequence_no: &mut i64,
    ) -> Result<()> {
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
    ) -> Result<PreparedModelCallStart> {
        Ok(PreparedModelCallStart {
            input,
            metadata: self.chat_model.capability_metadata(),
            model_supports_tools: self.chat_model.supports_tools(),
        })
    }

    async fn record_model_call_started(
        &self,
        input: &PreparedModelCallStart,
        mut next_sequence_no: i64,
    ) -> Result<i64> {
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
    ) -> Result<VisibleToolResolution> {
        self.runtime_architecture
            .resolve_visible_tools_for_prompt_mode(mode)
            .await
    }

    async fn execute_tool_call(
        &self,
        input: ExecuteToolCallInput,
    ) -> Result<ToolCallExecutionOutcome> {
        self.runtime_architecture
            .execute_tool_runtime_call(input)
            .await
    }

    async fn execute_approved_tool_call(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> Result<RegisteredToolExecutionResult> {
        self.runtime_architecture
            .execute_approved_tool_runtime_call(input)
            .await
    }

    async fn observe_terminal_task(&self, task: &TaskRecord) -> Result<()> {
        self.project_terminal_experience_for_task(task).await?;
        Ok(())
    }

    async fn apply_recommended_tool_transition(
        &self,
        session_id: &SessionId,
        task: TaskRecord,
        recommendation: TaskTransitionRecommendation,
        next_sequence_no: i64,
    ) -> Result<RuntimeTaskTransitionOutcome> {
        self.runtime_architecture
            .apply_recommended_task_transition(session_id, task, recommendation, next_sequence_no)
            .await
    }

    async fn apply_tool_transition_intent(
        &self,
        intent: ToolTaskTransitionIntent,
    ) -> Result<TaskExecutionState> {
        self.runtime_architecture
            .apply_tool_transition_intent(intent)
            .await
    }

    async fn handle_unsupported_model_tools(
        &self,
        input: PreparedModelCallStart,
        mut next_sequence_no: i64,
    ) -> Result<SubmitPromptResult> {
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
            .task_event_store
            .list_task_events(&input.input.executing_task.task_id)
            .await?;
        let _ = self
            .transition_task(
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
    ) -> Result<PreparedModelCompletionAttemptResult> {
        let mut task_events = self
            .task_event_store
            .list_task_events(&input.executing_task.task_id)
            .await?;
        let mut next_sequence_no = input.next_sequence_no;
        let completion = self
            .execute_model_completion_with_reactive_retry(
                &input.session,
                &input.executing_task,
                &mut task_events,
                &input.messages,
                &mut next_sequence_no,
                &input.metadata,
                input.tools,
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
    ) -> Result<SubmitPromptResult> {
        let mut task_events = self
            .task_event_store
            .list_task_events(&input.executing_task.task_id)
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

