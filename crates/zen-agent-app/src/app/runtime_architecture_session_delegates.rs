impl RuntimeArchitecture {
    pub(crate) async fn remote_event_head(&self, id: &str) -> anyhow::Result<i64> {
        Ok(self
            .repos
            .core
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
        self.repos
            .core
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

    pub(crate) async fn admit_workbench_prompt_from_ingress(
        &self,
        input: crate::session::api::SubmitPromptInput,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> anyhow::Result<crate::session::api::AdmittedPromptSubmission> {
        use crate::app::services::prompt_execution::AdmitSubmitOutcome;
        let engine = self.services.prompt_execution.clone();
        match engine
            .admit_submit_from_ingress(self, input, ingress)
            .await?
        {
            AdmitSubmitOutcome::Background(result) => {
                Ok(crate::session::api::AdmittedPromptSubmission {
                    ack: result,
                    prepared: None,
                })
            }
            AdmitSubmitOutcome::Foreground(admitted) => {
                Ok(crate::session::api::AdmittedPromptSubmission {
                    ack: admitted.ack,
                    prepared: Some(admitted.prepared),
                })
            }
        }
    }

    pub(crate) async fn execute_admitted_workbench_prompt(
        &self,
        admitted: crate::session::api::AdmittedPromptSubmission,
    ) -> anyhow::Result<SubmitPromptResult> {
        let Some(prepared) = admitted.prepared else {
            return Ok(admitted.ack);
        };
        let recovery = prepared.clone();
        let engine = self.services.prompt_execution.clone();
        let result = engine
            .execute_prepared_task_submit_for_scheduler(self, prepared)
            .await;
        if let Err(error) = &result {
            let reason = error.to_string();
            if reason != "turn.cancelled" && !recovery.turn_context.is_cancelled() {
                if let Err(finalize_error) = crate::app::contracts::PromptSubmitExecutor::fail_prompt_continuation(
                    self, recovery, &reason,
                )
                .await
                {
                    tracing::error!(
                        error = %finalize_error,
                        "failed to persist workbench continuation failure"
                    );
                }
            }
        }
        result
    }

    pub(crate) fn active_turn_session_ids(&self) -> Vec<String> {
        self.turn_cancellations.active_session_ids()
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
        if self
            .turn_cancellations
            .active_session_is_executing(&session_id)
        {
            let request_id = format!("session-interrupt-{}", uuid::Uuid::new_v4());
            if let Err(error) = <Self as crate::session::service::SessionAppRuntimeBoundary>::cancel_active_session_turn(
                self,
                session_id.clone(),
                "operator interrupt".to_owned(),
                request_id,
            )
            .await
            {
                tracing::warn!(
                    session_id = %session_id,
                    error = %error,
                    "failed to cancel executing turn during session interrupt"
                );
            }
        }
        self.turn_cancellations.clear_session(&session_id);
        if let Some(bridge) = &self.options().sandbox_process_bridge {
            bridge.close_application_mcp_sessions(&session_id).await?;
        }
        self.services.session.interrupt_session(session_id).await
    }
}
