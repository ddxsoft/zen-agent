use std::time::Duration;

use anyhow::Result;
use tokio::time::timeout;
use uuid::{Uuid, Version};
use zen_agent_app::SubmitPromptInput;
use zen_agent_domain::{
    ApprovalRequiredPayload, ApprovalResolvedPayload, AssistantDeltaPayload,
    AssistantTurnCompletedPayload, UserPromptSubmittedPayload,
};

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
async fn admission_legacy_submit_generates_uuid_v4_turn_id() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(started.session_id, "hello".to_owned())
        .await?;

    let turn_id = Uuid::parse_str(&reply.turn_id)?;
    assert_eq!(turn_id.get_version(), Some(Version::Random));
    assert!(!turn_id.is_nil());
    Ok(())
}

#[tokio::test]
async fn event_chain_correlates_approval_required_and_resolved_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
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
    let required: ApprovalRequiredPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ApprovalRequired")
            .expect("required event")
            .payload_json,
    )?;
    service
        .task()
        .respond_approval(
            required.approval_request_id.clone(),
            "deny".to_owned(),
            "not safe".to_owned(),
        )
        .await?;
    wait_for_event_kind(&service, &started.session_id, "ApprovalResolved").await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let resolved: ApprovalResolvedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ApprovalResolved")
            .expect("resolved event")
            .payload_json,
    )?;

    assert_eq!(required.task_id, ack.task_id);
    assert_eq!(required.turn_id, turn_id);
    assert!(!required.tool_call_id.is_empty());
    assert_eq!(resolved.approval_request_id, required.approval_request_id);
    assert_eq!(resolved.task_id, required.task_id);
    assert_eq!(resolved.turn_id, required.turn_id);
    assert_eq!(resolved.tool_call_id, required.tool_call_id);
    Ok(())
}

#[tokio::test]
async fn admission_explicit_uuid_v4_is_canonicalized_and_echoed() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let requested_turn_id = Uuid::new_v4();

    let reply = service
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: started.session_id,
            turn_id: Some(requested_turn_id.to_string().to_uppercase()),
            prompt_text: "hello".to_owned(),
            skill_names: Vec::new(),
        })
        .await?;

    assert_eq!(reply.turn_id, requested_turn_id.to_string());
    Ok(())
}

#[tokio::test]
async fn admission_invalid_turn_ids_are_rejected_before_side_effects() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let invalid_ids = [
        "not-a-uuid".to_owned(),
        Uuid::nil().to_string(),
        Uuid::new_v5(&Uuid::NAMESPACE_OID, b"not-v4").to_string(),
    ];

    for turn_id in invalid_ids {
        let error = service
            .session()
            .submit_prompt_with_input(SubmitPromptInput {
                session_id: started.session_id.clone(),
                turn_id: Some(turn_id),
                prompt_text: "must not run".to_owned(),
                skill_names: Vec::new(),
            })
            .await
            .expect_err("invalid turn id must fail closed");
        assert!(error.to_string().contains("prompt.turn_id.invalid"));
    }

    assert_eq!(service.task().list_tasks().await?.len(), 0);
    assert_eq!(
        service
            .session()
            .list_runtime_events_after(started.session_id, 0)
            .await?
            .len(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn admission_duplicate_turn_id_conflicts_only_within_same_session() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let first_session = service.session().start_session().await?;
    let second_session = service.session().start_session().await?;
    let turn_id = Uuid::new_v4().to_string();

    service
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: first_session.session_id.clone(),
            turn_id: Some(turn_id.clone()),
            prompt_text: "first".to_owned(),
            skill_names: Vec::new(),
        })
        .await?;
    wait_for_event_kind(
        &service,
        &first_session.session_id,
        "AssistantTurnCompleted",
    )
    .await?;
    let event_count = service
        .session()
        .list_runtime_events_after(first_session.session_id.clone(), 0)
        .await?
        .len();

    let error = service
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: first_session.session_id.clone(),
            turn_id: Some(turn_id.clone()),
            prompt_text: "duplicate".to_owned(),
            skill_names: Vec::new(),
        })
        .await
        .expect_err("duplicate session/turn pair must conflict");
    assert!(error.to_string().contains("prompt.turn_id.conflict"));
    assert_eq!(
        service
            .session()
            .list_runtime_events_after(first_session.session_id, 0)
            .await?
            .len(),
        event_count
    );

    let second = service
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: second_session.session_id,
            turn_id: Some(turn_id.clone()),
            prompt_text: "other session".to_owned(),
            skill_names: Vec::new(),
        })
        .await?;
    assert_eq!(second.turn_id, turn_id);
    assert_eq!(service.task().list_tasks().await?.len(), 2);
    Ok(())
}

#[tokio::test]
async fn event_chain_carries_one_turn_id_and_matching_task_id() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello event chain".to_owned())
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;

    let prompt = events
        .iter()
        .find(|event| event.event_kind == "UserPromptSubmitted")
        .expect("user prompt event");
    let prompt: UserPromptSubmittedPayload = serde_json::from_str(&prompt.payload_json)?;
    assert_eq!(prompt.turn_id, reply.turn_id);

    for event in events
        .iter()
        .filter(|event| event.event_kind == "AssistantDelta")
    {
        let delta: AssistantDeltaPayload = serde_json::from_str(&event.payload_json)?;
        assert_eq!(delta.turn_id, reply.turn_id);
        assert_eq!(delta.task_id, reply.task_id);
    }

    let completed = events
        .iter()
        .find(|event| event.event_kind == "AssistantTurnCompleted")
        .expect("assistant turn completed event");
    let completed: AssistantTurnCompletedPayload = serde_json::from_str(&completed.payload_json)?;
    assert_eq!(completed.turn_id, reply.turn_id);
    assert_eq!(completed.task_id, reply.task_id);
    Ok(())
}
