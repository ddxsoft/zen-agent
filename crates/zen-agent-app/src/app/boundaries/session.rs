use async_trait::async_trait;

use crate::{
    app::contracts::PromptSubmitExecutor,
    session::{
        api::{
            AdmitSubmitPromptProbe, CancelTurnInput, CancelTurnResult, InterruptSessionResult,
            ResumeSessionResult, StartSessionInput, SubmitPromptInput, SubmitPromptResult,
        },
        service::SessionAppRuntimeBoundary,
        snapshot::{
            RuntimeEventDeltaSnapshot, SessionListSnapshot, SessionRuntimeSnapshot,
            SessionTranscriptSnapshot,
        },
    },
};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{RuntimeEventKind, SessionId, TurnCancelledPayload};

use super::RuntimeArchitecture;

#[async_trait]
impl SessionAppRuntimeBoundary for RuntimeArchitecture {
    async fn start_session(&self) -> anyhow::Result<SessionRuntimeSnapshot> {
        RuntimeArchitecture::start_session(self).await
    }

    async fn start_session_with_input(
        &self,
        input: StartSessionInput,
    ) -> anyhow::Result<SessionRuntimeSnapshot> {
        RuntimeArchitecture::start_session_with_input(self, input).await
    }

    async fn get_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<Option<SessionRuntimeSnapshot>> {
        self.session_service().get_session(session_id).await
    }

    async fn submit_prompt(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
    ) -> anyhow::Result<SubmitPromptResult> {
        RuntimeArchitecture::submit_prompt(self, executor, session_id, prompt_text).await
    }

    async fn submit_prompt_with_skills(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> anyhow::Result<SubmitPromptResult> {
        RuntimeArchitecture::submit_prompt_with_skills(
            self,
            executor,
            session_id,
            prompt_text,
            skill_names,
        )
        .await
    }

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
        match self.turn_cancellations.request_cancel(input)? {
            CancelRegistration::Immediate(result) => Ok(result),
            CancelRegistration::Accepted {
                context,
                request_id,
                reason,
                ..
            } => {
                match tokio::time::timeout(TURN_CANCELLATION_DEADLINE, context.wait_quiescent())
                    .await
                {
                    Ok(()) => {
                        let finalization = async {
                            let session_id = SessionId(Uuid::parse_str(context.session_id())?);
                            let mut convergence = self
                                .services
                                .task
                                .converge_turn_for_cancellation(
                                    &session_id,
                                    context.turn_id(),
                                    &reason,
                                )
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
                                        cancel_request_id: request_id.clone(),
                                        reason: reason.clone(),
                                        quiesced_at: crate::shared::time::format_rfc3339(
                                            OffsetDateTime::now_utc(),
                                        )?,
                                        last_tool_call_id: convergence.last_tool_call_id,
                                        terminal_outcome: "CANCELLED".to_owned(),
                                    })?,
                                )
                                .await?;
                            self.turn_cancellations.complete_cancel(
                                &context,
                                &request_id,
                                event.sequence_no as u64,
                            )
                        }
                        .await;
                        if finalization.is_err() {
                            self.turn_cancellations.quarantine(&context);
                        }
                        finalization
                    }
                    Err(_) => {
                        self.turn_cancellations.quarantine(&context);
                        Err(anyhow::anyhow!(
                            "turn.cancellation.quiescence_deadline_exceeded"
                        ))
                    }
                }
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

    async fn resume_session(&self, session_id: String) -> anyhow::Result<ResumeSessionResult> {
        RuntimeArchitecture::resume_session(self, session_id).await
    }

    async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> anyhow::Result<SessionTranscriptSnapshot> {
        self.session_service()
            .get_session_transcript(session_id)
            .await
    }

    async fn list_sessions(
        &self,
        limit: usize,
        status_filter: Option<String>,
    ) -> anyhow::Result<SessionListSnapshot> {
        self.session_service()
            .list_sessions(limit, status_filter)
            .await
    }

    async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> anyhow::Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.session_service()
            .list_runtime_events_after(session_id, after_sequence_no)
            .await
    }

    async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.session_service()
            .list_runtime_events_after_bounded(session_id, after_sequence_no, limit)
            .await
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
