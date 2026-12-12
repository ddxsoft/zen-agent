use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, AssistantTurnFailedPayload, AssistantTurnInterruptedPayload,
    RuntimeEventKind, SessionId, SessionRecord, TaskEventRecord, TaskId, TaskLifecycleState,
    TaskRecord, TurnCancelledPayload,
};

use crate::{
    app::core_types::ToolExecutionAppOutcome,
    session::{
        api::SubmitPromptResult,
        cancellation::{TurnExecutionContext, TurnTerminalOutcome},
        workflow::prompt_execution::PromptExecutionWorkflow,
    },
};

pub(crate) struct FinalAssistantCompletionInput {
    pub turn_context: TurnExecutionContext,
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub assistant_text: String,
    pub completion_reason: &'static str,
    pub write_assistant_delta: Option<bool>,
}

impl FinalAssistantCompletionInput {
    pub(crate) fn verified_research(
        turn_context: TurnExecutionContext,
        session: SessionRecord,
        executing_task: TaskRecord,
        assistant_text: String,
    ) -> Self {
        Self {
            turn_context,
            session,
            executing_task,
            assistant_text,
            completion_reason: "verified research report persisted",
            write_assistant_delta: Some(true),
        }
    }

    pub(crate) fn model_assistant(
        turn_context: TurnExecutionContext,
        session: SessionRecord,
        executing_task: TaskRecord,
        assistant_text: String,
    ) -> Self {
        Self {
            turn_context,
            session,
            executing_task,
            assistant_text,
            completion_reason: "assistant reply persisted",
            write_assistant_delta: None,
        }
    }

    pub(crate) fn stub_tool_completion(
        turn_context: TurnExecutionContext,
        session: SessionRecord,
        executing_task: TaskRecord,
        assistant_text: String,
    ) -> Self {
        Self {
            turn_context,
            session,
            executing_task,
            assistant_text,
            completion_reason: "tool result persisted",
            write_assistant_delta: Some(true),
        }
    }
}

#[async_trait]
pub(crate) trait ModelAssistantCompletionRuntimePort: Sync {
    async fn persist_research_resume_completion(
        &self,
        _session: &SessionRecord,
        _task: TaskRecord,
        _turn: &TurnExecutionContext,
        _assistant_text: String,
        _next: &mut i64,
    ) -> Result<ToolExecutionAppOutcome> {
        anyhow::bail!("subagent.disabled")
    }

    async fn append_final_assistant_event(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        next: &mut i64,
        kind: RuntimeEventKind,
        payload: String,
        assistant_text: &str,
    ) -> Result<()> {
        let _ = (task, assistant_text);
        self.append_assistant_completion_runtime_event(&session.session_id, next, kind, payload)
            .await
    }
    fn persist_foreground_terminal(
        &self,
        context: &TurnExecutionContext,
        last_sequence_no: u64,
    ) -> Result<()>;

    fn quarantine_foreground_turn(&self, context: &TurnExecutionContext);

    fn model_supports_streaming(&self) -> bool;

    async fn append_assistant_completion_runtime_event(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<()>;

    async fn observe_assistant_turn_completed_hook(&self);

    async fn transition_task_completed_with_runtime_effects(
        &self,
        executing_task: TaskRecord,
        completion_reason: &str,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<TaskRecord>;

    async fn maybe_queue_channel_delivery_on_task_completion(
        &self,
        completed_task: &TaskRecord,
        assistant_text: &str,
    );

    fn channel_stream_supervisor_config(
        &self,
    ) -> Option<crate::channel::workflow::stream::ChannelStreamSupervisorConfig>;

    async fn append_task_state_changed(
        &self,
        session_id: &SessionId,
        next_sequence_no: &mut i64,
        task_id: &TaskId,
        previous_state: &str,
        new_state: &str,
        reason: &str,
    ) -> Result<()>;

    async fn fire_task_outcome_watch_triggers(
        &self,
        task_id: &TaskId,
        lifecycle_state: &TaskLifecycleState,
        at: time::OffsetDateTime,
    ) -> Result<()>;
}

pub(crate) struct ModelAssistantCompletionService;

pub(crate) enum AssistantTerminalOutcome {
    Completed(AssistantTurnCompletedPayload),
    Interrupted(AssistantTurnInterruptedPayload),
    Failed(AssistantTurnFailedPayload),
    #[allow(dead_code)] // terminal mapping for cancelled turns
    Cancelled(TurnCancelledPayload),
}

impl AssistantTerminalOutcome {
    pub(crate) fn into_runtime_event(self) -> Result<(RuntimeEventKind, String)> {
        match self {
            Self::Completed(payload) => Ok((
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::to_string(&payload)?,
            )),
            Self::Interrupted(payload) => Ok((
                RuntimeEventKind::AssistantTurnInterrupted,
                serde_json::to_string(&payload)?,
            )),
            Self::Failed(payload) => Ok((
                RuntimeEventKind::AssistantTurnFailed,
                serde_json::to_string(&payload)?,
            )),
            Self::Cancelled(payload) => Ok((
                RuntimeEventKind::TurnCancelled,
                serde_json::to_string(&payload)?,
            )),
        }
    }
}

impl ModelAssistantCompletionService {
    pub(crate) async fn complete_final_assistant_model_turn<R>(
        runtime: &R,
        input: FinalAssistantCompletionInput,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
    ) -> Result<SubmitPromptResult>
    where
        R: ModelAssistantCompletionRuntimePort + ?Sized,
    {
        input.turn_context.checkpoint()?;
        if !input
            .turn_context
            .try_claim_terminal(TurnTerminalOutcome::Completed)
        {
            return Err(anyhow::anyhow!("turn.terminal_lost"));
        }
        let FinalAssistantCompletionInput {
            turn_context,
            session,
            executing_task,
            assistant_text,
            completion_reason,
            write_assistant_delta,
        } = input;
        let persisted = if turn_context.research_resume().is_some() {
            runtime
                .persist_research_resume_completion(
                    &session,
                    executing_task,
                    &turn_context,
                    assistant_text,
                    next_sequence_no,
                )
                .await
        } else {
            Self::persist_final_assistant_turn(
                runtime,
                &session,
                executing_task,
                task_events,
                next_sequence_no,
                assistant_text,
                completion_reason,
                write_assistant_delta,
            )
            .await
        };
        let outcome = match persisted {
            Ok(outcome) => outcome,
            Err(error) => {
                runtime.quarantine_foreground_turn(&turn_context);
                return Err(error);
            }
        };
        if let Err(error) = runtime.persist_foreground_terminal(
            &turn_context,
            (*next_sequence_no - 1).try_into().unwrap_or_default(),
        ) {
            runtime.quarantine_foreground_turn(&turn_context);
            return Err(error);
        }
        Ok(ModelAssistantCompletionOrchestrator::complete_submit_result(&session, outcome))
    }

    pub(crate) async fn persist_final_assistant_turn<R>(
        runtime: &R,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        assistant_text: String,
        completion_reason: &'static str,
        write_assistant_delta: Option<bool>,
    ) -> Result<ToolExecutionAppOutcome>
    where
        R: ModelAssistantCompletionRuntimePort + ?Sized,
    {
        let previous_state = executing_task.lifecycle_state.as_str().to_owned();
        let write_assistant_delta =
            write_assistant_delta.unwrap_or_else(|| !runtime.model_supports_streaming());
        if write_assistant_delta {
            runtime
                .append_assistant_completion_runtime_event(
                    &session.session_id,
                    next_sequence_no,
                    RuntimeEventKind::AssistantDelta,
                    serde_json::to_string(&PromptExecutionWorkflow::assistant_delta_payload(
                        executing_task.task_id.0.to_string(),
                        executing_task.turn_id.clone(),
                        assistant_text.clone(),
                        0,
                        true,
                    ))?,
                )
                .await?;
        }
        runtime
            .append_assistant_completion_runtime_event(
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
        let (terminal_kind, terminal_payload) = AssistantTerminalOutcome::Completed(
            PromptExecutionWorkflow::assistant_turn_completed_payload(
                &executing_task,
                assistant_text.clone(),
            ),
        )
        .into_runtime_event()?;
        runtime
            .append_final_assistant_event(
                session,
                &executing_task,
                next_sequence_no,
                terminal_kind,
                terminal_payload,
                &assistant_text,
            )
            .await?;
        runtime.observe_assistant_turn_completed_hook().await;
        let completed_task = runtime
            .transition_task_completed_with_runtime_effects(
                executing_task,
                completion_reason,
                task_events,
            )
            .await?;
        runtime
            .maybe_queue_channel_delivery_on_task_completion(&completed_task, &assistant_text)
            .await;
        runtime
            .append_task_state_changed(
                &session.session_id,
                next_sequence_no,
                &completed_task.task_id,
                &previous_state,
                completed_task.lifecycle_state.as_str(),
                completion_reason,
            )
            .await?;
        runtime
            .fire_task_outcome_watch_triggers(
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

pub(crate) struct ModelAssistantCompletionOrchestrator;

impl ModelAssistantCompletionOrchestrator {
    pub(crate) fn complete_submit_result(
        session: &SessionRecord,
        outcome: ToolExecutionAppOutcome,
    ) -> SubmitPromptResult {
        SubmitPromptResult {
            session_id: session.session_id.0.to_string(),
            turn_id: outcome.task.turn_id.clone(),
            lifecycle_state: session.lifecycle_state.as_str().to_owned(),
            workspace_id: session.workspace_id.clone(),
            assistant_text: outcome.assistant_text,
            runtime_event_count: outcome.runtime_event_count,
            last_event_type: Some(outcome.last_event_type),
            task_id: outcome.task.task_id.0.to_string(),
            task_lifecycle_state: outcome.task.lifecycle_state.as_str().to_owned(),
            approval_request_id: None,
            approval_request_state: None,
            background_job_id: None,
            background_job_state: None,
        }
    }
}
