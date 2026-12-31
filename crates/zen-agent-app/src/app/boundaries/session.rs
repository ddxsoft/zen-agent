use async_trait::async_trait;

use crate::{
    app::contracts::PromptSubmitExecutor,
    session::{
        api::{
            AdmitSubmitPromptProbe, CancelTurnInput, CancelTurnResult, InterruptSessionResult,
            SubmitPromptInput, SubmitPromptResult,
        },
        service::SessionAppRuntimeBoundary,
    },
};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{RuntimeEventKind, SessionId, TurnCancelledPayload};

use super::RuntimeArchitecture;

#[async_trait]
impl SessionAppRuntimeBoundary for RuntimeArchitecture {
    async fn submit_prompt_with_input(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: SubmitPromptInput,
    ) -> anyhow::Result<SubmitPromptResult> {
        RuntimeArchitecture::submit_prompt_with_input(self, executor, input).await
    }

    async fn admit_submit_prompt_for_test(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: SubmitPromptInput,
    ) -> anyhow::Result<AdmitSubmitPromptProbe> {
        RuntimeArchitecture::admit_submit_prompt_for_test(self, executor, input).await
    }

    async fn submit_prompt_from_ingress(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: SubmitPromptInput,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> anyhow::Result<SubmitPromptResult> {
        RuntimeArchitecture::submit_prompt_from_ingress(self, executor, input, ingress).await
    }

    async fn admit_remote_prompt(
        &self,
        input: SubmitPromptInput,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> anyhow::Result<crate::mobile_access::remote_prompt::RemotePromptAdmission> {
        let admitted = self
            .services
            .prompt_execution
            .admit_remote_submit(self, input, ingress.clone())
            .await?;
        Ok(crate::mobile_access::remote_prompt::RemotePromptAdmission {
            host: self.clone(),
            prepared: Some(admitted.prepared),
            ack: admitted.ack,
            ingress,
        })
    }

    async fn interrupt_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<InterruptSessionResult> {
        RuntimeArchitecture::interrupt_session(self, session_id).await
    }

    async fn cancel_turn(&self, input: CancelTurnInput) -> anyhow::Result<CancelTurnResult> {
        use crate::session::cancellation::{CancelRegistration, TURN_CANCELLATION_DEADLINE};
        match self.turn_cancellations.request_cancel(input.clone())? {
            CancelRegistration::Immediate(mut result)
                if result.outcome == crate::CancelTurnOutcome::NotFound =>
            {
                let session_id = SessionId(Uuid::parse_str(&input.session_id)?);
                if let Some(session) = self.repos.core.sessions.get_session(&session_id).await? {
                    if let Some(sequence) = self
                        .repos
                        .core
                        .interactions
                        .cancel_interaction_turn(
                            &session_id,
                            session.owner_id,
                            &input.turn_id,
                            &input.request_id,
                            &input.reason,
                            OffsetDateTime::now_utc(),
                        )
                        .await?
                    {
                        result.outcome = crate::CancelTurnOutcome::Accepted;
                        result.terminal_state = Some("CANCELLED".to_owned());
                        result.last_event_sequence = sequence;
                    }
                }
                Ok(result)
            }
            CancelRegistration::Immediate(result) => Ok(result),
            CancelRegistration::Accepted {
                context,
                request_id,
                reason,
                ..
            } => {
                // Cancellation has won. Its durable work must survive a dropped
                // RPC while the approval dispatcher or a tool drains.
                let runtime = self.clone();
                tokio::spawn(async move {
                    let result = runtime
                        .finish_cancelled_turn(&context, &request_id, &reason)
                        .await;
                    if result.is_err() {
                        runtime.turn_cancellations.quarantine(&context);
                    }
                    result
                })
                .await?
            }
            CancelRegistration::DuplicateAccepted {
                context,
                request_id,
                ..
            } => {
                match tokio::time::timeout(TURN_CANCELLATION_DEADLINE, context.wait_terminal())
                    .await
                {
                    Ok(()) => self
                        .turn_cancellations
                        .result_for_request(&context, &request_id),
                    Err(_) => {
                        self.turn_cancellations.quarantine(&context);
                        Err(anyhow::anyhow!(
                            "turn.cancellation.quiescence_deadline_exceeded"
                        ))
                    }
                }
            }
        }
    }

    async fn cancel_active_session_turn(
        &self,
        session_id: String,
        reason: String,
        request_id: String,
    ) -> anyhow::Result<Option<CancelTurnResult>> {
        let Some(input) =
            self.turn_cancellations
                .session_cancel_input(&session_id, reason, request_id)
        else {
            return Ok(None);
        };
        let result = self.cancel_turn(input).await?;
        Ok(Some(result))
    }

    async fn get_session_budget_usage(
        &self,
        session_id: String,
    ) -> anyhow::Result<crate::session::snapshot::BudgetUsageAppSnapshot> {
        RuntimeArchitecture::read_session_budget_usage(self, &session_id).await
    }

    async fn inspect_session(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<crate::session::snapshot::SessionDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_session(self, &session_id, after_sequence_no, limit).await
    }

    async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> anyhow::Result<crate::session::snapshot::SessionDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_session_diagnostics(self, session_id).await
    }
}

impl RuntimeArchitecture {
    async fn finish_cancelled_turn(
        &self,
        context: &crate::session::cancellation::TurnExecutionContext,
        request_id: &str,
        reason: &str,
    ) -> anyhow::Result<CancelTurnResult> {
        use crate::session::cancellation::TURN_CANCELLATION_DEADLINE;

        let task_id = zen_agent_domain::TaskId(Uuid::parse_str(context.task_id())?);
        let (fence, quiescence) = tokio::join!(
            self.task_graph_store()
                .fence_parent_delegation(&task_id, OffsetDateTime::now_utc()),
            tokio::time::timeout(TURN_CANCELLATION_DEADLINE, context.wait_quiescent()),
        );
        fence?;
        quiescence
            .map_err(|_| anyhow::anyhow!("turn.cancellation.quiescence_deadline_exceeded"))?;
        let session_id = SessionId(Uuid::parse_str(context.session_id())?);
        if let Some(session) = self.repos.core.sessions.get_session(&session_id).await? {
            if let Some(sequence) = self
                .repos
                .core
                .interactions
                .cancel_interaction_turn(
                    &session_id,
                    session.owner_id,
                    context.turn_id(),
                    request_id,
                    reason,
                    OffsetDateTime::now_utc(),
                )
                .await?
            {
                return self
                    .turn_cancellations
                    .complete_cancel(context, request_id, sequence);
            }
        }
        let mut convergence = self
            .services
            .task
            .converge_turn_for_cancellation(&session_id, context.turn_id(), reason)
            .await?;
        let event = self
            .append_runtime_event(
                &session_id,
                &mut convergence.next_sequence_no,
                RuntimeEventKind::TurnCancelled,
                serde_json::to_string(&TurnCancelledPayload {
                    session_id: context.session_id().to_owned(),
                    task_id: convergence.task.task_id.0.to_string(),
                    turn_id: context.turn_id().to_owned(),
                    cancel_request_id: request_id.to_owned(),
                    reason: reason.to_owned(),
                    quiesced_at: crate::shared::time::format_rfc3339(OffsetDateTime::now_utc())?,
                    last_tool_call_id: convergence.last_tool_call_id,
                    terminal_outcome: "CANCELLED".to_owned(),
                })?,
            )
            .await?;
        self.turn_cancellations
            .complete_cancel(context, request_id, event.sequence_no as u64)
    }
}
