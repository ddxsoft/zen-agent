impl RuntimeArchitecture {
    pub(crate) async fn remote_event_head(&self, id: &str) -> anyhow::Result<i64> {
        Ok(self
            .handles
            .runtime_events
            .summarize_session_events(&zen_agent_domain::SessionId(uuid::Uuid::parse_str(id)?))
            .await?
            .last_sequence_no
            .unwrap_or(0))
    }
    pub(crate) async fn remote_event_page(
        &self,
        id: &str,
        after: i64,
    ) -> anyhow::Result<Vec<zen_agent_domain::RuntimeEventRecord>> {
        self.handles
            .runtime_events
            .list_session_events_after_bounded(
                &zen_agent_domain::SessionId(uuid::Uuid::parse_str(id)?),
                after,
                100,
            )
            .await
    }

    pub(crate) async fn bind_remote_session(&self, id: &str) -> anyhow::Result<()> {
        self.services
            .session
            .bind_ingress(
                &zen_agent_domain::SessionId(uuid::Uuid::parse_str(id)?),
                crate::TrustedIngressContext::remote_http(),
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn execute_remote_prepared(
        &self,
        prepared: crate::app::core_types::PreparedPromptSubmit,
    ) -> anyhow::Result<SubmitPromptResult> {
        self.services
            .prompt_execution
            .execute_prepared_task_submit_for_scheduler(self, prepared)
            .await
    }

    pub(crate) async fn submit_prompt_with_input(
        &self,
        _executor: &dyn PromptSubmitExecutor,
        input: crate::session::api::SubmitPromptInput,
    ) -> anyhow::Result<SubmitPromptResult> {
        self.submit_prompt_from_ingress(
            _executor,
            input,
            crate::session::api::TrustedIngressContext::unclassified(),
        )
        .await
    }

    pub(crate) async fn submit_prompt_from_ingress(
        &self,
        _executor: &dyn PromptSubmitExecutor,
        input: crate::session::api::SubmitPromptInput,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> anyhow::Result<SubmitPromptResult> {
        use crate::app::services::prompt_continuation::ModeAwarePromptContinuationScheduler;
        use crate::app::services::prompt_execution::AdmitSubmitOutcome;

        let engine = self.services.prompt_execution.clone();
        match engine
            .admit_submit_from_ingress(self, input, ingress)
            .await?
        {
            AdmitSubmitOutcome::Background(result) => Ok(result),
            AdmitSubmitOutcome::Foreground(admitted) => {
                ModeAwarePromptContinuationScheduler
                    .dispatch(self.clone(), engine, admitted)
                    .await
            }
        }
    }

    pub(crate) async fn admit_submit_prompt_for_test(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: crate::session::api::SubmitPromptInput,
    ) -> anyhow::Result<crate::session::api::AdmitSubmitPromptProbe> {
        self.coordinator
            .admit_submit_prompt_for_test(executor, input)
            .await
    }

    pub(crate) async fn interrupt_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<InterruptSessionResult> {
        self.turn_cancellations.clear_session(&session_id);
        if let Some(bridge) = &self.options().sandbox_process_bridge {
            bridge.close_application_mcp_sessions(&session_id).await?;
        }
        self.coordinator.interrupt_session(session_id).await
    }

    pub(crate) async fn resume_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<ResumeSessionResult> {
        self.coordinator.resume_session(session_id).await
    }

    #[allow(dead_code)] // convenience wrapper; callers prefer submit_prompt_with_input
    pub(crate) async fn submit_prompt(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
    ) -> anyhow::Result<SubmitPromptResult> {
        self.coordinator
            .submit_prompt(executor, session_id, prompt_text)
            .await
    }

    #[allow(dead_code)] // convenience wrapper; callers prefer submit_prompt_with_input
    pub(crate) async fn submit_prompt_with_skills(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> anyhow::Result<SubmitPromptResult> {
        self.coordinator
            .submit_prompt_with_skills(executor, session_id, prompt_text, skill_names)
            .await
    }

    pub(crate) async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> anyhow::Result<SessionTranscriptSnapshot> {
        self.coordinator.get_session_transcript(session_id).await
    }

    pub(crate) async fn list_sessions(
        &self,
        limit: usize,
        status_filter: Option<String>,
    ) -> anyhow::Result<SessionListSnapshot> {
        self.coordinator.list_sessions(limit, status_filter).await
    }

    pub(crate) async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> anyhow::Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.coordinator
            .list_runtime_events_after(session_id, after_sequence_no)
            .await
    }

    pub(crate) async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.coordinator
            .list_runtime_events_after_bounded(session_id, after_sequence_no, limit)
            .await
    }

    pub(crate) async fn get_task(
        &self,
        task_id: String,
    ) -> anyhow::Result<Option<TaskRuntimeSnapshot>> {
        self.services.task.get_task(task_id).await
    }

    pub(crate) async fn get_task_record(
        &self,
        task_id: &TaskId,
    ) -> anyhow::Result<Option<TaskRecord>> {
        self.services.task.get_task_record(task_id).await
    }

    pub(crate) async fn list_tasks(&self) -> anyhow::Result<Vec<TaskRuntimeSnapshot>> {
        self.services.task.list_tasks().await
    }
}
