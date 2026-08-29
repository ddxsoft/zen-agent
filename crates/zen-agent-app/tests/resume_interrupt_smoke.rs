use anyhow::Result;
use std::path::PathBuf;
use uuid::Uuid;
use zen_agent_domain::{FrontierRuntimeMode, TaskLifecycleState};

#[tokio::test]
async fn interrupt_session_persists_interrupted_state_and_emits_runtime_event() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    let interrupted = service
        .session()
        .interrupt_session(started.session_id.clone())
        .await?;
    let fetched = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    assert_eq!(interrupted.lifecycle_state, "INTERRUPTED");
    assert_eq!(fetched.lifecycle_state, "INTERRUPTED");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_kind, "SessionInterrupted");
    Ok(())
}

#[tokio::test]
async fn resume_rebuilds_request_and_rechecks_final_guard() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    let before = service
        .session()
        .submit_prompt(started.session_id.clone(), "before interrupt".to_owned())
        .await?;
    assert_eq!(before.assistant_text, "stub-echo: before interrupt");
    service
        .session()
        .interrupt_session(started.session_id.clone())
        .await?;

    let err = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await
        .expect_err("submit should be blocked while interrupted");
    assert!(err.to_string().contains("session interrupted"));

    let resumed = service
        .session()
        .resume_session(started.session_id.clone())
        .await?;
    assert_eq!(resumed.lifecycle_state, "IDLE");

    let reply = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    assert_eq!(reply.assistant_text, "stub-echo: hello world");
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let guard_attempt_ids = events
        .iter()
        .filter(|event| event.event_kind == "ContextFinalGuardEvaluated")
        .map(|event| {
            Ok(
                serde_json::from_str::<serde_json::Value>(&event.payload_json)?["attempt_id"]
                    .as_str()
                    .expect("guard attempt id")
                    .to_owned(),
            )
        })
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(guard_attempt_ids.len(), 2);
    assert_ne!(guard_attempt_ids[0], guard_attempt_ids[1]);
    Ok(())
}

#[tokio::test]
async fn interrupt_and_resume_preserve_pending_record_but_reject_stale_continuation() -> Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    let interrupted = service
        .session()
        .interrupt_session(started.session_id.clone())
        .await?;
    assert_eq!(interrupted.lifecycle_state, "INTERRUPTED");

    let resumed = service
        .session()
        .resume_session(started.session_id.clone())
        .await?;
    assert_eq!(resumed.lifecycle_state, "IDLE");

    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let approval = service
        .task()
        .get_approval_request(
            waiting
                .approval_request_id
                .clone()
                .expect("approval request should exist"),
        )
        .await?
        .expect("approval should still exist");
    let resolution_error = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval request id"),
            "approve".to_owned(),
            "ship it".to_owned(),
        )
        .await
        .expect_err("interrupted turn continuation must not be revived");

    assert_eq!(
        session.latest_approval_request_state.as_deref(),
        Some("PENDING")
    );
    assert_eq!(approval.approval_state, "PENDING");
    assert_eq!(resolution_error.to_string(), "turn.terminal_lost");
    let next = service
        .session()
        .submit_prompt(started.session_id, "continue after resume".to_owned())
        .await?;
    assert_eq!(next.task_lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn resumed_session_snapshot_preserves_latest_pending_task_and_approval() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    service
        .session()
        .interrupt_session(started.session_id.clone())
        .await?;
    service
        .session()
        .resume_session(started.session_id.clone())
        .await?;

    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task = service
        .task()
        .get_task(waiting.task_id.clone())
        .await?
        .expect("task should exist");
    let approval = service
        .task()
        .get_approval_request(
            waiting
                .approval_request_id
                .clone()
                .expect("approval should exist"),
        )
        .await?
        .expect("approval should exist");
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    assert_eq!(session.lifecycle_state, "IDLE");
    assert_eq!(
        session.latest_task_id.as_deref(),
        Some(waiting.task_id.as_str())
    );
    assert_eq!(
        session.latest_task_lifecycle_state.as_deref(),
        Some("WAITING_APPROVAL")
    );
    assert_eq!(
        session.latest_approval_request_id.as_deref(),
        waiting.approval_request_id.as_deref()
    );
    assert_eq!(
        session.latest_approval_request_state.as_deref(),
        Some("PENDING")
    );
    assert_eq!(task.lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(approval.approval_state, "PENDING");
    assert!(events
        .iter()
        .any(|event| event.event_kind == "ApprovalRequired"));
    assert!(events
        .iter()
        .any(|event| event.event_kind == "SessionInterrupted"));
    assert!(events
        .iter()
        .any(|event| event.event_kind == "SessionResumed"));

    Ok(())
}

#[tokio::test]
async fn cancel_waiting_approval_task_while_interrupted_resolves_approval_and_survives_resume(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    service
        .session()
        .interrupt_session(started.session_id.clone())
        .await?;
    let canceled = service
        .task()
        .cancel_task(
            waiting.task_id.clone(),
            "operator canceled while interrupted".to_owned(),
        )
        .await?;
    let resumed = service
        .session()
        .resume_session(started.session_id.clone())
        .await?;
    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let approval = service
        .task()
        .get_approval_request(
            waiting
                .approval_request_id
                .clone()
                .expect("approval should exist"),
        )
        .await?
        .expect("approval should exist");

    assert_eq!(canceled.lifecycle_state, "CANCELED");
    assert_eq!(approval.approval_state, "DENIED");
    assert_eq!(resumed.lifecycle_state, "IDLE");
    assert_eq!(
        session.latest_task_lifecycle_state.as_deref(),
        Some("CANCELED")
    );
    assert_eq!(
        session.latest_approval_request_state.as_deref(),
        Some("DENIED")
    );

    Ok(())
}

#[tokio::test]
async fn interrupt_after_background_submission_does_not_cancel_registered_job() -> Result<()> {
    use time::OffsetDateTime;

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    let submitted = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "background:echo hello world".to_owned(),
        )
        .await?;

    let interrupted = service
        .session()
        .interrupt_session(started.session_id.clone())
        .await?;
    assert_eq!(interrupted.lifecycle_state, "INTERRUPTED");

    let ran = service
        .task()
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;
    let task = service
        .task()
        .get_task(submitted.task_id.clone())
        .await?
        .expect("task should exist");
    let jobs = service
        .task()
        .list_task_background_jobs(submitted.task_id.clone())
        .await?;

    assert_eq!(ran.executed_job_count, 1);
    assert_eq!(task.lifecycle_state, "COMPLETED");
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].lifecycle_state, "SUCCEEDED");
    Ok(())
}

#[tokio::test]
async fn resumed_session_can_continue_after_reopen_with_persisted_projection() -> Result<()> {
    let db_url = temp_sqlite_database_url("resume-projection");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for turn in 0..6 {
        service
            .session()
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }
    service
        .session()
        .interrupt_session(started.session_id.clone())
        .await?;
    drop(service);

    let reopened = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    reopened
        .session()
        .resume_session(started.session_id.clone())
        .await?;
    let captured = reopened
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    let system = zen_agent_app::combined_system_message_content(&captured);
    assert!(system.contains("COMPRESSED CONTEXT"));
    assert!(!captured.iter().any(|item| item.content == "turn-0"));
    Ok(())
}

#[tokio::test]
async fn resume_after_terminal_tool_failure_preserves_failed_task_and_diagnostics() -> Result<()> {
    let db_url = temp_sqlite_database_url("m4-resume-after-failure");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let _ = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please call a failing tool".to_owned(),
        )
        .await
        .expect_err("failing tool should fail");
    service
        .session()
        .interrupt_session(started.session_id.clone())
        .await?;
    drop(service);

    let reopened = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_app()
        .await?;
    reopened
        .session()
        .resume_session(started.session_id.clone())
        .await?;
    let session = reopened
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session");
    let task_id = session.latest_task_id.clone().expect("latest task");
    let task = reopened.task().get_task(task_id).await?.expect("task");
    let diagnostics = reopened
        .session()
        .inspect_session(started.session_id.clone(), 0, 64)
        .await?;

    assert_eq!(session.lifecycle_state, "IDLE");
    assert_eq!(
        session.latest_task_lifecycle_state.as_deref(),
        Some("FAILED")
    );
    assert_eq!(task.lifecycle_state, "FAILED");
    assert_eq!(diagnostics.latest_tool_outcome.as_deref(), Some("FAILED"));
    assert!(diagnostics.latest_stuck_reason.is_none());
    assert!(diagnostics
        .latest_failure_chain
        .as_deref()
        .unwrap_or_default()
        .contains("latest tool"));

    Ok(())
}

#[tokio::test]
async fn parent_resume_consumes_bounded_child_summary() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let parent_session = service.session().start_session().await?;
    let parent = service
        .session()
        .submit_prompt(parent_session.session_id, "parent resume task".to_owned())
        .await?;

    let completed_session = service.session().start_session().await?;
    let completed_child = service
        .session()
        .submit_prompt(completed_session.session_id, "completed child".to_owned())
        .await?;
    service
        .task()
        .record_static_task_graph_edge_for_test(
            parent.task_id.clone(),
            completed_child.task_id.clone(),
            "completed child evidence".to_owned(),
        )
        .await?;

    let failed_session = service.session().start_session().await?;
    let failed_child = service
        .session()
        .submit_prompt(
            failed_session.session_id,
            "RAW CHILD TRANSCRIPT SECRET".to_owned(),
        )
        .await?;
    service
        .task()
        .set_task_lifecycle_for_test(failed_child.task_id.clone(), TaskLifecycleState::Failed)
        .await?;
    service
        .task()
        .record_static_task_graph_edge_for_test(
            parent.task_id.clone(),
            failed_child.task_id.clone(),
            "failed child evidence".to_owned(),
        )
        .await?;

    let projection = service
        .task()
        .resume_parent_from_task_graph_for_test(
            parent.task_id.clone(),
            "resume from graph evidence".to_owned(),
        )
        .await?;
    let rendered_projection = format!("{projection:?}");

    assert_eq!(projection.parent_task_id, parent.task_id);
    assert_eq!(projection.completed_child_count, 1);
    assert_eq!(projection.failed_child_count, 1);
    assert_eq!(projection.canceled_child_count, 0);
    assert_eq!(projection.redaction_marker, "names_only");
    assert_eq!(projection.child_completion_summary.len(), 1);
    assert_eq!(projection.child_failure_summary.len(), 1);
    assert_eq!(projection.bounded_output_summary.len(), 2);
    assert!(projection
        .child_completion_summary
        .iter()
        .any(|summary| summary.contains(&completed_child.task_id)));
    assert!(projection
        .child_failure_summary
        .iter()
        .any(|summary| summary.contains(&failed_child.task_id)));
    assert!(!rendered_projection.contains("RAW CHILD TRANSCRIPT SECRET"));
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}

#[tokio::test]
async fn channel_control_interrupt_reuses_idempotent_session_workflow() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let first = service
        .session()
        .interrupt_session(started.session_id.clone())
        .await?;
    let repeated = service
        .session()
        .interrupt_session(started.session_id.clone())
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 1)
        .await?;

    assert_eq!(first.lifecycle_state, "INTERRUPTED");
    assert_eq!(repeated.lifecycle_state, "INTERRUPTED");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_kind, "SessionInterrupted");
    Ok(())
}
