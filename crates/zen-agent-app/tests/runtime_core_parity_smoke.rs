use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    NormalizedProviderError,
};
use zen_agent_ports::ChatModelPort;

#[tokio::test]
async fn core_start_session_records_session_started_event() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;

    let started = service.start_session().await?;
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;

    assert_eq!(started.lifecycle_state, "IDLE");
    assert_eq!(started.runtime_event_count, 1);
    assert_eq!(started.last_event_type.as_deref(), Some("SessionStarted"));
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].sequence_no, 1);
    assert_eq!(events[0].event_kind, "SessionStarted");
    Ok(())
}

#[tokio::test]
async fn core_plain_prompt_preserves_runtime_and_task_event_order() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    let runtime_events = service
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let task_events = service
        .task()
        .list_task_events(reply.task_id.clone())
        .await?;

    assert_eq!(reply.assistant_text, "stub-echo: hello world");
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(
        runtime_events
            .iter()
            .map(|event| event.event_kind.as_str())
            .collect::<Vec<_>>(),
        vec![
            "SessionStarted",
            "UserPromptSubmitted",
            "PromptGuardVerdictRecorded",
            "ContextSignalEmitted",
            "TaskStateChanged",
            "ModelCallStarted",
            "AssistantDelta",
            "ModelCallCompleted",
            "AssistantTurnCompleted",
            "TaskStateChanged",
        ]
    );
    assert_eq!(
        task_events
            .iter()
            .map(|event| event.event_kind.as_str())
            .collect::<Vec<_>>(),
        vec![
            "TaskCreated",
            "TaskTransitioned",
            "TaskTransitioned",
            "TaskTransitioned",
        ]
    );
    Ok(())
}

#[tokio::test]
async fn core_streaming_prompt_preserves_assistant_delta_and_usage_events() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;

    assert_eq!(reply.assistant_text, "stub-echo: hello world");
    assert!(events
        .iter()
        .any(|event| event.event_kind == "AssistantDelta"));
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind == "AssistantDelta")
            .count(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn core_direct_tool_prompt_executes_tool_and_records_task_context() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_name, "native.echo");
    assert_eq!(tool_calls[0].lifecycle_state, "SUCCEEDED");
    assert!(events
        .iter()
        .any(|event| event.event_kind == "ToolCallRequested"));
    assert!(events
        .iter()
        .any(|event| event.event_kind == "ToolCallCompleted"));
    Ok(())
}

#[tokio::test]
async fn core_model_requested_tool_resumes_to_final_answer() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "please use a tool to echo hello".to_owned(),
        )
        .await?;
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let event_types = events
        .iter()
        .map(|event| event.event_kind.as_str())
        .collect::<Vec<_>>();

    assert_eq!(reply.assistant_text, "tool-finished: hello");
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert!(
        event_types
            .iter()
            .filter(|kind| **kind == "ModelCallStarted")
            .count()
            >= 2
    );
    assert!(event_types.contains(&"ToolCallCompleted"));
    assert!(event_types.contains(&"AssistantTurnCompleted"));
    Ok(())
}

#[tokio::test]
async fn core_policy_approval_preserves_wait_and_resume_behavior() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "please request approval to echo hello".to_owned(),
        )
        .await?;
    let approval_id = waiting
        .approval_request_id
        .clone()
        .expect("approval id should exist");
    let approved = service
        .task()
        .respond_approval(approval_id, "approve".to_owned(), "ok".to_owned())
        .await?;
    let task = service
        .task()
        .get_task(approved.task_id.clone())
        .await?
        .expect("task should exist");

    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(waiting.approval_request_state.as_deref(), Some("PENDING"));
    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(task.lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn core_background_prompt_preserves_registration_and_scheduler_completion() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;
    let started = service.start_session().await?;

    let submitted = service
        .submit_prompt(
            started.session_id.clone(),
            "background:echo hello world".to_owned(),
        )
        .await?;
    let pending_jobs = service
        .task()
        .list_task_background_jobs(submitted.task_id.clone())
        .await?;
    let tick = service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    let task = service
        .task()
        .get_task(submitted.task_id.clone())
        .await?
        .expect("task should exist");

    assert_eq!(submitted.task_lifecycle_state, "PLANNED");
    assert_eq!(pending_jobs.len(), 1);
    assert_eq!(pending_jobs[0].lifecycle_state, "PENDING");
    assert_eq!(tick.executed_job_count, 1);
    assert_eq!(tick.failed_job_count, 0);
    assert_eq!(task.lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn core_interrupt_resume_preserves_pending_approval() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "please request approval to echo hello".to_owned(),
        )
        .await?;
    service
        .interrupt_session(started.session_id.clone())
        .await?;
    let resumed = service.resume_session(started.session_id.clone()).await?;
    let approval = service
        .task()
        .get_approval_request(
            waiting
                .approval_request_id
                .clone()
                .expect("approval id should exist"),
        )
        .await?
        .expect("approval should exist");

    assert_eq!(resumed.lifecycle_state, "IDLE");
    assert_eq!(approval.approval_state, "PENDING");
    Ok(())
}

#[tokio::test]
async fn core_prompt_too_long_reactive_retry_preserves_success_path() -> Result<()> {
    let model = PromptTooLongThenSuccessChatModel::default();
    let database_url = temp_sqlite_database_url("m2-reactive-retry");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&database_url)
        .build_compat_with_chat_model(model.clone())
        .await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(started.session_id.clone(), "hello retry".to_owned())
        .await?;
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;

    assert_eq!(reply.assistant_text, "retry succeeded");
    assert!(model.request_count() >= 2);
    assert!(events
        .iter()
        .any(|event| event.event_kind == "ReactiveRetryAttemptRecorded"));
    assert!(events
        .iter()
        .any(|event| event.event_kind == "ProviderErrorClassified"));
    Ok(())
}

#[ignore = "enabled after M2 coordinator switch removes legacy core method bodies"]
#[test]
fn legacy_core_runtime_method_bodies_are_removed_after_m2() {
    let source = include_str!("../src/session_runtime.rs");
    for needle in [
        "async fn submit_prompt_for_session",
        "async fn execute_model_turn_loop",
        "async fn execute_registered_tool_request",
        "async fn transition_task",
        "async fn register_background_prompt",
        "async fn execute_background_job",
    ] {
        assert!(
            !source.contains(needle),
            "legacy runtime method body remains: {needle}"
        );
    }
}

#[derive(Debug, Clone, Default)]
struct PromptTooLongThenSuccessChatModel {
    calls: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
}

impl PromptTooLongThenSuccessChatModel {
    fn request_count(&self) -> usize {
        self.requests
            .lock()
            .expect("test model requests mutex poisoned")
            .len()
    }
}

#[async_trait]
impl ChatModelPort for PromptTooLongThenSuccessChatModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.requests
            .lock()
            .expect("test model requests mutex poisoned")
            .push(request);
        let call_index = self.calls.fetch_add(1, Ordering::SeqCst);
        if call_index == 0 {
            return Err(NormalizedProviderError::prompt_too_long(
                "maximum context length exceeded",
            )
            .into());
        }
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("retry succeeded"),
            },
        })
    }

    fn provider_label(&self) -> String {
        "stub".to_owned()
    }

    fn model_label(&self) -> String {
        "stub-retry-model".to_owned()
    }
}

fn temp_sqlite_database_url(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("zen-agent-{name}-{}.sqlite", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    format!("sqlite://{}?mode=rwc", path.to_string_lossy())
}
