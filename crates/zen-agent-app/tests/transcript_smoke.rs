use anyhow::Result;

#[tokio::test]
async fn get_session_transcript_projects_runtime_events_into_ordered_messages() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;

    let transcript = service
        .session()
        .get_session_transcript(started.session_id.clone())
        .await?;

    assert_eq!(transcript.session_id, started.session_id);
    assert_eq!(transcript.items.len(), 2);
    assert_eq!(transcript.items[0].role, "user");
    assert_eq!(transcript.items[0].text, "hello world");
    assert_eq!(transcript.items[1].role, "assistant");
    assert_eq!(transcript.items[1].text, "stub-echo: hello world");
    assert!(transcript.runtime_event_count >= 8);
    Ok(())
}

#[tokio::test]
async fn list_runtime_events_after_only_returns_unseen_events() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    assert!(events.len() >= 8);
    let event_types: Vec<_> = events
        .iter()
        .map(|event| event.event_kind.as_str())
        .collect();
    assert!(event_types.contains(&"UserPromptSubmitted"));
    assert!(event_types.contains(&"AssistantTurnCompleted"));
    assert!(event_types.contains(&"AssistantDelta"));
    assert!(event_types.contains(&"TaskStateChanged"));
    Ok(())
}

#[tokio::test]
async fn transcript_projection_ignores_policy_budget_and_sandbox_events() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;

    let transcript = service
        .session()
        .get_session_transcript(started.session_id.clone())
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    assert_eq!(transcript.items.len(), 2);
    assert_eq!(transcript.items[0].role, "user");
    assert_eq!(transcript.items[1].role, "assistant");
    assert!(!transcript.items.iter().any(|item| item.role == "tool"));
    assert!(events
        .iter()
        .any(|event| event.event_kind == "PolicyDecisionRecorded"));
    assert!(events
        .iter()
        .any(|event| event.event_kind == "SandboxProfileSelected"));
    assert!(events
        .iter()
        .any(|event| event.event_kind == "BudgetCharged"));
    Ok(())
}

#[tokio::test]
async fn transcript_projection_ignores_channel_prompt_evidence_events() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .channel()
        .approve_channel_binding(zen_agent_app::ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approve pilot sender".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let accepted = service
        .channel()
        .submit_channel_ingress(zen_agent_app::ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "transcript-m2-msg".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            text: "hello transcript".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    let transcript = service
        .session()
        .get_session_transcript(accepted.session_id)
        .await?;
    assert_eq!(transcript.items[0].role, "user");
    assert_eq!(transcript.items[0].text, "hello transcript");
    assert!(!transcript
        .items
        .iter()
        .any(|item| item.source_event_type == "ChannelPromptEvidenceRecorded"));
    Ok(())
}
