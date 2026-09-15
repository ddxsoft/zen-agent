use std::time::Duration;

use anyhow::Result;
use tokio::time::timeout;
use uuid::Uuid;
use zen_agent_app::{CancelTurnInput, CancelTurnOutcome, RuntimeTestBuilder, SubmitPromptInput};
use zen_agent_domain::ApprovalRequiredPayload;

async fn wait_for_event_kind(
    service: &zen_agent_app::ZenAgentApp,
    session_id: &str,
    kind: &str,
) -> Result<()> {
    timeout(Duration::from_secs(5), async {
        loop {
            let events = service
                .session()
                .list_runtime_events_after(session_id.to_owned(), 0)
                .await?;
            if events.iter().any(|event| event.event_kind == kind) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| anyhow::anyhow!("timeout waiting for {kind}"))?
}

#[tokio::test]
async fn explicit_turn_id_submit_returns_ack_before_terminal_event() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite().build_app().await?;
    let started = service.session().start_session().await?;
    let turn_id = Uuid::new_v4().to_string();

    let reply = service
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: started.session_id.clone(),
                turn_id: Some(turn_id.clone()),
                prompt_text: "hello early runtime".to_owned(),
                skill_names: Vec::new(),
            },
            zen_agent_app::TrustedIngressContext::acp_bridge(),
        )
        .await?;

    assert_eq!(reply.turn_id, turn_id);
    assert_eq!(reply.task_lifecycle_state, "PLANNED");
    assert_eq!(reply.assistant_text, "");
    assert!(reply.approval_request_id.is_none());

    wait_for_event_kind(&service, &started.session_id, "AssistantTurnCompleted").await?;
    Ok(())
}

#[tokio::test]
async fn continuation_error_emits_failed_terminal_and_releases_session() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite().build_app().await?;
    let started = service.session().start_session().await?;
    let ack = service
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: started.session_id.clone(),
                turn_id: Some(Uuid::new_v4().to_string()),
                prompt_text: "tool:echo obsolete".to_owned(),
                skill_names: Vec::new(),
            },
            zen_agent_app::TrustedIngressContext::acp_bridge(),
        )
        .await?;
    assert_eq!(ack.task_lifecycle_state, "PLANNED");

    wait_for_event_kind(&service, &started.session_id, "AssistantTurnFailed").await?;
    let failed = service
        .task()
        .get_task(ack.task_id)
        .await?
        .expect("failed task");
    assert_eq!(failed.lifecycle_state, "FAILED");

    let next = service
        .session()
        .submit_prompt(started.session_id, "after failed continuation".to_owned())
        .await?;
    assert_eq!(next.task_lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn empty_turn_id_submit_still_sync_completed() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite().build_app().await?;
    let started = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(started.session_id, "hello sync".to_owned())
        .await?;
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert!(!reply.assistant_text.is_empty());
    Ok(())
}

#[tokio::test]
async fn ack_on_accept_second_submit_is_turn_busy_while_approval_parked() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite().build_app().await?;
    let started = service.session().start_session().await?;
    let turn_id = Uuid::new_v4().to_string();

    let ack = service
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: started.session_id.clone(),
                turn_id: Some(turn_id),
                prompt_text: "approval:deploy prod".to_owned(),
                skill_names: Vec::new(),
            },
            zen_agent_app::TrustedIngressContext::acp_bridge(),
        )
        .await?;
    assert_eq!(ack.task_lifecycle_state, "PLANNED");
    wait_for_event_kind(&service, &started.session_id, "ApprovalRequired").await?;

    let tasks_before = service
        .task()
        .list_session_tasks(started.session_id.clone())
        .await?;
    let busy = service
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: started.session_id.clone(),
                turn_id: Some(Uuid::new_v4().to_string()),
                prompt_text: "should be busy".to_owned(),
                skill_names: Vec::new(),
            },
            zen_agent_app::TrustedIngressContext::acp_bridge(),
        )
        .await
        .expect_err("active turn must reject concurrent submit");
    assert!(busy.to_string().contains("prompt.turn_busy"), "got {busy}");
    let tasks_after = service
        .task()
        .list_session_tasks(started.session_id.clone())
        .await?;
    assert_eq!(
        tasks_after, tasks_before,
        "busy submit must not persist an orphan task"
    );
    let snapshot = service
        .session()
        .get_session(started.session_id)
        .await?
        .expect("session");
    assert_eq!(
        snapshot.latest_task_id.as_deref(),
        Some(ack.task_id.as_str())
    );
    Ok(())
}

#[tokio::test]
async fn cancel_after_early_ack_emits_turn_cancelled_and_allows_next_submit() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite().build_app().await?;
    let started = service.session().start_session().await?;
    let turn_id = Uuid::new_v4().to_string();

    let ack = service
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: started.session_id.clone(),
                turn_id: Some(turn_id.clone()),
                prompt_text: "approval:deploy prod".to_owned(),
                skill_names: Vec::new(),
            },
            zen_agent_app::TrustedIngressContext::acp_bridge(),
        )
        .await?;
    assert_eq!(ack.task_lifecycle_state, "PLANNED");
    assert!(ack.approval_request_id.is_none());

    wait_for_event_kind(&service, &started.session_id, "ApprovalRequired").await?;

    let cancelled = service
        .session()
        .cancel_turn(CancelTurnInput {
            session_id: started.session_id.clone(),
            turn_id: turn_id.clone(),
            reason: "m2 test cancel".to_owned(),
            request_id: Uuid::new_v4().to_string(),
        })
        .await?;
    assert!(matches!(
        cancelled.outcome,
        CancelTurnOutcome::Accepted
            | CancelTurnOutcome::AlreadyCancelling
            | CancelTurnOutcome::AlreadyTerminal
    ));

    wait_for_event_kind(&service, &started.session_id, "TurnCancelled").await?;

    let next = service
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: started.session_id,
                turn_id: Some(Uuid::new_v4().to_string()),
                prompt_text: "after cancel".to_owned(),
                skill_names: Vec::new(),
            },
            zen_agent_app::TrustedIngressContext::acp_bridge(),
        )
        .await?;
    assert_eq!(next.task_lifecycle_state, "PLANNED");
    Ok(())
}

#[tokio::test]
async fn explicit_turn_id_approval_is_event_path_not_unary_waiting() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite().build_app().await?;
    let started = service.session().start_session().await?;
    let turn_id = Uuid::new_v4().to_string();

    let ack = service
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: started.session_id.clone(),
                turn_id: Some(turn_id.clone()),
                prompt_text: "approval:deploy prod".to_owned(),
                skill_names: Vec::new(),
            },
            zen_agent_app::TrustedIngressContext::acp_bridge(),
        )
        .await?;
    assert_eq!(ack.task_lifecycle_state, "PLANNED");
    assert!(ack.approval_request_id.is_none());

    wait_for_event_kind(&service, &started.session_id, "ApprovalRequired").await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let required = events
        .iter()
        .find(|event| event.event_kind == "ApprovalRequired")
        .expect("ApprovalRequired");
    let payload: ApprovalRequiredPayload = serde_json::from_str(&required.payload_json)?;
    assert_eq!(payload.turn_id, turn_id);

    service
        .task()
        .respond_approval(
            payload.approval_request_id.clone(),
            "deny".to_owned(),
            "m2 deny".to_owned(),
        )
        .await?;
    wait_for_event_kind(&service, &started.session_id, "ApprovalResolved").await?;
    Ok(())
}
