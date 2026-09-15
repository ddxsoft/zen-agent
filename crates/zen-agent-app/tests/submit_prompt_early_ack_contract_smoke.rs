use anyhow::{bail, Result};
use uuid::{Uuid, Version};
use zen_agent_app::{
    AdmitSubmitPromptProbe, RuntimeTestBuilder, SubmitPromptDispatchMode, SubmitPromptInput,
};

#[tokio::test]
async fn explicit_turn_id_admit_probe_is_correlation_only_before_any_model_call() -> Result<()> {
    let ctx = RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = ctx.session().start_session().await?;
    let turn_id = Uuid::new_v4().to_string();

    let probe: AdmitSubmitPromptProbe = ctx
        .session()
        .admit_submit_prompt_for_test(SubmitPromptInput {
            session_id: started.session_id.clone(),
            turn_id: Some(turn_id.clone()),
            prompt_text: "hello early ack".to_owned(),
            skill_names: Vec::new(),
        })
        .await?;

    assert_eq!(probe.mode, SubmitPromptDispatchMode::SyncQuiescent);
    assert!(!probe.continuation_pending);
    assert_eq!(probe.ack.turn_id, turn_id);
    assert_eq!(probe.ack.assistant_text, "");
    assert!(probe.ack.approval_request_id.is_none());
    assert!(probe.ack.approval_request_state.is_none());
    assert_eq!(probe.ack.task_lifecycle_state, "PLANNED");
    assert!(!probe.ack.task_id.is_empty());
    assert!(
        ctx.captured_requests_for_test().is_empty(),
        "admit must not start model completion"
    );
    assert!(
        ctx.captured_messages_for_test().is_empty(),
        "admit must not produce assistant messages"
    );

    let events = ctx
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    assert!(
        events
            .iter()
            .all(|event| event.event_kind != "ModelCallStarted"
                && event.event_kind != "AssistantDelta"
                && event.event_kind != "AssistantTurnCompleted"),
        "admit must stop before model/tool side effects: {events:?}"
    );
    Ok(())
}

#[tokio::test]
async fn empty_turn_id_submit_remains_sync_quiescent_completed() -> Result<()> {
    let ctx = RuntimeTestBuilder::sqlite().build_app().await?;
    let started = ctx.session().start_session().await?;

    let reply = ctx
        .session()
        .submit_prompt(started.session_id, "hello sync".to_owned())
        .await?;

    let parsed = Uuid::parse_str(&reply.turn_id)?;
    assert_eq!(parsed.get_version(), Some(Version::Random));
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert!(!reply.assistant_text.is_empty());
    Ok(())
}

#[tokio::test]
async fn invalid_turn_id_fails_without_model_side_effects() -> Result<()> {
    let ctx = RuntimeTestBuilder::sqlite().build_memory_aware().await?;
    let started = ctx.session().start_session().await?;

    let err = match ctx
        .session()
        .admit_submit_prompt_for_test(SubmitPromptInput {
            session_id: started.session_id,
            turn_id: Some("not-a-uuid".to_owned()),
            prompt_text: "must not run".to_owned(),
            skill_names: Vec::new(),
        })
        .await
    {
        Ok(_) => bail!("expected invalid turn_id to fail"),
        Err(error) => error,
    };
    assert!(
        err.to_string().contains("prompt.turn_id.invalid"),
        "got {err}"
    );
    assert!(ctx.captured_requests_for_test().is_empty());
    Ok(())
}

#[tokio::test]
async fn explicit_acp_ingress_returns_planned_ack() -> Result<()> {
    let ctx = RuntimeTestBuilder::sqlite().build_app().await?;
    let started = ctx.session().start_session().await?;
    let turn_id = Uuid::new_v4().to_string();
    let reply = ctx
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: started.session_id,
                turn_id: Some(turn_id.clone()),
                prompt_text: "hello still early".to_owned(),
                skill_names: Vec::new(),
            },
            zen_agent_app::TrustedIngressContext::acp_bridge(),
        )
        .await?;
    assert_eq!(reply.turn_id, turn_id);
    assert_eq!(reply.task_lifecycle_state, "PLANNED");
    assert_eq!(reply.assistant_text, "");
    Ok(())
}
