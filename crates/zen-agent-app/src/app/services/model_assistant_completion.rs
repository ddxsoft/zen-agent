use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{SessionRecord, TaskEventRecord, TaskRecord};

use crate::{app::core_types::ToolExecutionAppOutcome, session::api::SubmitPromptResult};

pub(crate) struct FinalAssistantCompletionInput {
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub assistant_text: String,
    pub completion_reason: &'static str,
    pub write_assistant_delta: Option<bool>,
}

impl FinalAssistantCompletionInput {
    pub(crate) fn model_assistant(
        session: SessionRecord,
        executing_task: TaskRecord,
        assistant_text: String,
    ) -> Self {
        Self {
            session,
            executing_task,
            assistant_text,
            completion_reason: "assistant reply persisted",
            write_assistant_delta: None,
        }
    }

    pub(crate) fn stub_tool_completion(
        session: SessionRecord,
        executing_task: TaskRecord,
        assistant_text: String,
    ) -> Self {
        Self {
            session,
            executing_task,
            assistant_text,
            completion_reason: "tool result persisted",
            write_assistant_delta: Some(true),
        }
    }
}

#[async_trait(?Send)]
pub(crate) trait ModelAssistantCompletionRuntimePort {
    async fn persist_final_assistant_turn(
        &self,
        session: &SessionRecord,
        executing_task: TaskRecord,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
        assistant_text: String,
        completion_reason: &'static str,
        write_assistant_delta: Option<bool>,
    ) -> Result<ToolExecutionAppOutcome>;
}

pub(crate) struct ModelAssistantCompletionService;

impl ModelAssistantCompletionService {
    pub(crate) async fn complete_final_assistant_model_turn<R>(
        runtime: &R,
        input: FinalAssistantCompletionInput,
        task_events: &mut Vec<TaskEventRecord>,
        next_sequence_no: &mut i64,
    ) -> Result<SubmitPromptResult>
    where
        R: ModelAssistantCompletionRuntimePort,
    {
        let FinalAssistantCompletionInput {
            session,
            executing_task,
            assistant_text,
            completion_reason,
            write_assistant_delta,
        } = input;
        let outcome = runtime
            .persist_final_assistant_turn(
                &session,
                executing_task,
                task_events,
                next_sequence_no,
                assistant_text,
                completion_reason,
                write_assistant_delta,
            )
            .await?;
        Ok(ModelAssistantCompletionOrchestrator::complete_submit_result(&session, outcome))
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
