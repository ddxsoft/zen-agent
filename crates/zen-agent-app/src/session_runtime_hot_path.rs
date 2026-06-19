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
        let completion = ModelCompletionRetryService::execute_model_completion_with_reactive_retry(
            self.runtime_architecture_ref(),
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
    ) -> Result<SubmitPromptResult> {
        let mut task_events = self
            .task_event_store
            .list_task_events(&input.executing_task.task_id)
            .await?;
        ModelTurnLoopService::execute_model_turn_loop(
            self.runtime_architecture_ref(),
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

