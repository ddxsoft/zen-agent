use anyhow::Result;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_app::{ExpirePendingApprovalsInput, SubmitPromptInput};

#[tokio::test]
async fn expiry_denies_only_acp_approvals_and_is_idempotent() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let acp_session = app.session().start_session().await?;
    let legacy_session = app.session().start_session().await?;

    let acp = app
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: acp_session.session_id.clone(),
            turn_id: Some(Uuid::new_v4().to_string()),
            prompt_text: "approval:deploy prod".to_owned(),
            skill_names: Vec::new(),
        })
        .await?;
    let legacy = app
        .session()
        .submit_prompt(
            legacy_session.session_id.clone(),
            "approval:keep legacy pending".to_owned(),
        )
        .await?;

    let first = app
        .task()
        .expire_pending_approvals(ExpirePendingApprovalsInput {
            now: OffsetDateTime::now_utc() + Duration::seconds(61),
            limit: 100,
        })
        .await?;
    assert_eq!(first.expired_count, 1);

    let acp_approval = app
        .task()
        .get_approval_request(acp.approval_request_id.expect("ACP approval"))
        .await?
        .expect("stored ACP approval");
    assert_eq!(acp_approval.approval_state, "DENIED");
    assert_eq!(
        acp_approval.resolution_note.as_deref(),
        Some("approval_expired_fail_closed")
    );
    let acp_task = app
        .task()
        .get_task(acp.task_id.clone())
        .await?
        .expect("task");
    assert_eq!(acp_task.lifecycle_state, "CANCELED");

    let legacy_approval = app
        .task()
        .get_approval_request(legacy.approval_request_id.expect("legacy approval"))
        .await?
        .expect("stored legacy approval");
    assert_eq!(legacy_approval.approval_state, "PENDING");

    let event_count = app
        .session()
        .list_runtime_events_after(acp_session.session_id.clone(), 0)
        .await?
        .len();
    let second = app
        .task()
        .expire_pending_approvals(ExpirePendingApprovalsInput {
            now: OffsetDateTime::now_utc() + Duration::seconds(120),
            limit: 100,
        })
        .await?;
    assert_eq!(second.expired_count, 0);
    assert_eq!(
        app.session()
            .list_runtime_events_after(acp_session.session_id, 0)
            .await?
            .len(),
        event_count
    );
    Ok(())
}

#[tokio::test]
async fn expiry_rejects_unbounded_scans_and_late_approval() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    for limit in [0, 101] {
        let error = app
            .task()
            .expire_pending_approvals(ExpirePendingApprovalsInput {
                now: OffsetDateTime::now_utc(),
                limit,
            })
            .await
            .expect_err("invalid batch limit must fail");
        assert!(error.to_string().contains("approval.expiry.limit.invalid"));
    }

    let session = app.session().start_session().await?;
    let waiting = app
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: session.session_id,
            turn_id: Some(Uuid::new_v4().to_string()),
            prompt_text: "approval:deploy prod".to_owned(),
            skill_names: Vec::new(),
        })
        .await?;
    let approval_id = waiting.approval_request_id.expect("approval");
    app.task()
        .expire_pending_approvals(ExpirePendingApprovalsInput {
            now: OffsetDateTime::now_utc() + Duration::seconds(61),
            limit: 100,
        })
        .await?;
    let error = app
        .task()
        .respond_approval(approval_id, "approve".to_owned(), "too late".to_owned())
        .await
        .expect_err("late approval must conflict");
    assert!(error.to_string().contains("approval.request.conflict"));
    Ok(())
}
