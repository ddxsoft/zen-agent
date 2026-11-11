use std::time::Duration;

use anyhow::Result;
use time::{Duration as TimeDuration, OffsetDateTime};
use tokio::time::timeout;
use uuid::Uuid;
use zen_agent_app::{ExpirePendingApprovalsInput, SubmitPromptInput, TrustedIngressContext};
use zen_agent_domain::ApprovalRequiredPayload;

async fn wait_for_approval_required(
    app: &zen_agent_app::ZenAgentApp,
    session_id: &str,
) -> Result<ApprovalRequiredPayload> {
    timeout(Duration::from_secs(5), async {
        loop {
            let events = app
                .session()
                .list_runtime_events_after(session_id.to_owned(), 0)
                .await?;
            if let Some(event) = events
                .iter()
                .find(|event| event.event_kind == "ApprovalRequired")
            {
                return serde_json::from_str(&event.payload_json).map_err(anyhow::Error::from);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| anyhow::anyhow!("timeout waiting for ApprovalRequired"))?
}

#[tokio::test]
async fn expiry_denies_only_acp_approvals_and_is_idempotent() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let acp_session = app.session().start_session().await?;
    let legacy_session = app.session().start_session().await?;

    let acp = app
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: acp_session.session_id.clone(),
                turn_id: Some(Uuid::new_v4().to_string()),
                prompt_text: "approval:deploy prod".to_owned(),
                skill_names: Vec::new(),
            },
            TrustedIngressContext::acp_bridge(),
        )
        .await?;
    app.session()
        .submit_prompt(
            legacy_session.session_id.clone(),
            "approval:keep legacy pending".to_owned(),
        )
        .await?;

    let acp_required = wait_for_approval_required(&app, &acp_session.session_id).await?;
    let legacy_required = wait_for_approval_required(&app, &legacy_session.session_id).await?;

    let first = app
        .task()
        .expire_pending_approvals(ExpirePendingApprovalsInput {
            now: OffsetDateTime::now_utc() + TimeDuration::seconds(61),
            limit: 100,
        })
        .await?;
    assert_eq!(first.expired_count, 1);

    let acp_approval = app
        .task()
        .get_approval_request(acp_required.approval_request_id)
        .await?
        .expect("stored ACP approval");
    // The explicit prompt is a scoped Once request: expiry terminates it as
    // EXPIRED on the single ledger (not a legacy DENIED row) and cancels the task.
    assert_eq!(acp_approval.approval_state, "EXPIRED");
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

    // A second prompt on another session must independently remain PENDING
    // until its own TTL elapses.
    let legacy_approval = app
        .task()
        .get_approval_request(legacy_required.approval_request_id)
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
            now: OffsetDateTime::now_utc() + TimeDuration::seconds(120),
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
    let session_id = session.session_id.clone();
    app.session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session.session_id,
                turn_id: Some(Uuid::new_v4().to_string()),
                prompt_text: "approval:deploy prod".to_owned(),
                skill_names: Vec::new(),
            },
            TrustedIngressContext::acp_bridge(),
        )
        .await?;
    let required = wait_for_approval_required(&app, &session_id).await?;
    let approval_id = required.approval_request_id;
    app.task()
        .expire_pending_approvals(ExpirePendingApprovalsInput {
            now: OffsetDateTime::now_utc() + TimeDuration::seconds(61),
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
