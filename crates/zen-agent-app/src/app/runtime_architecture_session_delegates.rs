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
        let admitted = self
            .services
            .prompt_execution
            .admit_foreground_submit(executor, input)
            .await?;
        executor.abandon_foreground_turn(&admitted.prepared.turn_context);
        Ok(crate::session::api::AdmitSubmitPromptProbe {
            mode: admitted.mode,
            ack: admitted.ack,
            continuation_pending: matches!(
                admitted.mode,
                crate::session::api::SubmitPromptDispatchMode::AckOnAccept
            ),
        })
    }

    pub(crate) async fn interrupt_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<InterruptSessionResult> {
        self.turn_cancellations.clear_session(&session_id);
        if let Some(bridge) = &self.options().sandbox_process_bridge {
            bridge.close_application_mcp_sessions(&session_id).await?;
        }
        self.services.session.interrupt_session(session_id).await
    }

    pub(crate) async fn resume_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<ResumeSessionResult> {
        self.services.session.resume_session(session_id).await
    }

}
