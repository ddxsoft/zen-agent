use zen_agent_app::{
    build_sqlite_backed_app_service, ChannelBindingReviewRequest, ChannelIngressRequest,
};

#[tokio::test]
async fn unbound_channel_ingress_records_review_and_does_not_create_task() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service.ensure_builtin_channel_seeds().await?;
    service
        .enable_channel_by_adapter_id("feishu.default")
        .await?;

    let result = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "review-m1".to_owned(),
            external_thread_id: "review-thread-1".to_owned(),
            external_user_id: "review-user-1".to_owned(),
            text: "needs review".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    assert_eq!(result.binding_state, "REVIEW_NEEDED");
    assert!(!result.created_session);
    assert!(result.session_id.is_empty());
    assert!(result.task_id.is_empty());

    let diagnostics = service
        .list_channel_ingress_diagnostics(Some("feishu.default"), 10)
        .await?;
    assert_eq!(diagnostics[0].external_message_id, "review-m1");
    assert_eq!(diagnostics[0].binding_state, "REVIEW_NEEDED");
    Ok(())
}

#[tokio::test]
async fn approved_binding_allows_later_ingress_to_create_runtime_task() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service.ensure_builtin_channel_seeds().await?;
    service
        .enable_channel_by_adapter_id("feishu.default")
        .await?;

    let review = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "review-m2".to_owned(),
            external_thread_id: "review-thread-2".to_owned(),
            external_user_id: "review-user-2".to_owned(),
            text: "first seen message".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;
    assert_eq!(review.binding_state, "REVIEW_NEEDED");

    service
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "review-user-2".to_owned(),
            external_thread_id: "review-thread-2".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "known operator approved thread".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let accepted = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "review-m3".to_owned(),
            external_thread_id: "review-thread-2".to_owned(),
            external_user_id: "review-user-2".to_owned(),
            text: "now accepted".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    assert_eq!(accepted.binding_state, "ACTIVE");
    assert!(!accepted.task_id.is_empty());
    Ok(())
}

#[tokio::test]
async fn duplicate_ingress_records_duplicate_reason_without_duplicate_task() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service.ensure_builtin_channel_seeds().await?;
    service
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "sender@example.com".to_owned(),
            external_thread_id: "subject:dup".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approved email sender".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let first = service
        .submit_channel_ingress(test_email_ingress("dup-msg", "first"))
        .await?;
    let duplicate = service
        .submit_channel_ingress(test_email_ingress("dup-msg", "second"))
        .await?;

    assert_eq!(first.task_id, duplicate.task_id);
    assert!(duplicate.duplicate_ingress);
    assert_eq!(
        duplicate.duplicate_reason.as_deref(),
        Some("external_message_id already recorded")
    );
    Ok(())
}

#[tokio::test]
async fn unsupported_attachment_records_skipped_reason_and_keeps_text() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service.ensure_builtin_channel_seeds().await?;
    service
        .enable_channel_by_adapter_id("email.default")
        .await?;

    let result = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "attach-msg".to_owned(),
            external_thread_id: "subject:attachment".to_owned(),
            external_user_id: "sender@example.com".to_owned(),
            text: "please review attached file".to_owned(),
            attachments_json: r#"[{"content_type":"application/octet-stream"}]"#.to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    assert_eq!(result.binding_state, "REVIEW_NEEDED");
    let diagnostics = service
        .list_channel_ingress_diagnostics(Some("email.default"), 10)
        .await?;
    assert!(diagnostics[0]
        .attachment_skipped_reason
        .as_deref()
        .unwrap_or("")
        .contains("unsupported"));
    Ok(())
}

fn test_email_ingress(external_message_id: &str, text: &str) -> ChannelIngressRequest {
    ChannelIngressRequest {
        adapter_id: "email.default".to_owned(),
        external_message_id: external_message_id.to_owned(),
        external_thread_id: "subject:dup".to_owned(),
        external_user_id: "sender@example.com".to_owned(),
        text: text.to_owned(),
        attachments_json: "[]".to_owned(),
        cursor: None,
        received_at: None,
        skill_names: vec![],
    }
}
