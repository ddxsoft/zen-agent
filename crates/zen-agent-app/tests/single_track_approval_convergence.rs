use anyhow::Result;
use zen_agent_app::{RespondApprovalOptions, RuntimeTestBuilder};

#[tokio::test]
async fn remember_flag_cannot_bypass_single_track_once_approval() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace)?;
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let first_session = app.session().start_session().await?;
    let prompt = r#"tool:native.fs.write {"path":"note.txt","content":"approved"}"#.to_owned();
    let first = app
        .session()
        .submit_prompt(first_session.session_id.clone(), prompt.clone())
        .await?;
    assert_eq!(first.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(!workspace.join("note.txt").exists());
    let first_id = first.approval_request_id.expect("first approval");
    let approved = app
        .task()
        .respond_approval_with_options(
            first_id.clone(),
            "approve".to_owned(),
            "only this call".to_owned(),
            RespondApprovalOptions {
                remember_for_profile: true,
                ..Default::default()
            },
        )
        .await?;
    assert_eq!(
        approved.effective_scope,
        zen_agent_domain::ApprovalScope::Once
    );
    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(
        std::fs::read_to_string(workspace.join("note.txt"))?,
        "approved"
    );

    let second = app
        .session()
        .submit_prompt(first_session.session_id, prompt.clone())
        .await?;
    assert_eq!(second.task_lifecycle_state, "WAITING_APPROVAL");
    assert_ne!(
        second.approval_request_id.as_deref(),
        Some(first_id.as_str())
    );

    let other_session = app.session().start_session().await?;
    let third = app
        .session()
        .submit_prompt(other_session.session_id, prompt)
        .await?;
    assert_eq!(third.task_lifecycle_state, "WAITING_APPROVAL");
    Ok(())
}

#[tokio::test]
async fn explicit_approval_prompt_is_a_bindingless_scoped_once_request() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace)?;
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let session = app.session().start_session().await?;
    let waiting = app
        .session()
        .submit_prompt(session.session_id.clone(), "approval:deploy prod".to_owned())
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let approval_id = waiting.approval_request_id.expect("prompt approval id");

    // The prompt is a scoped Once request with no policy replay binding.
    let snapshot = app
        .task()
        .get_approval_request(approval_id.clone())
        .await?
        .expect("prompt approval visible");
    assert_eq!(snapshot.approval_state, "PENDING");
    assert_eq!(
        snapshot.remembered_decision_state, "SCOPED_AUTHORITY",
        "prompt must be served by the scoped authority, not the legacy table"
    );
    let sandbox = snapshot.sandbox_approval.expect("scoped projection");
    assert_eq!(
        sandbox.legal_scopes,
        std::collections::BTreeSet::from([zen_agent_domain::ApprovalScope::Once])
    );
    assert!(sandbox
        .requested_scope
        .eq(&zen_agent_domain::ApprovalScope::Once));

    // Duplicate approval is idempotent: one completion, no duplicate execution.
    let first = app
        .task()
        .respond_approval(approval_id.clone(), "approve".to_owned(), "ok".to_owned())
        .await?;
    assert_ne!(first.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(first.effective_scope, zen_agent_domain::ApprovalScope::Once);
    let after = app
        .task()
        .get_approval_request(approval_id.clone())
        .await?
        .expect("prompt approval still readable");
    // The Once ledger keeps the request CONSUMED; approval never rewrites it back.
    assert_eq!(after.approval_state, "CONSUMED");
    let repeated = app
        .task()
        .respond_approval(approval_id, "approve".to_owned(), "again".to_owned())
        .await;
    assert!(
        repeated.is_err(),
        "re-approving a consumed prompt must not run again"
    );
    Ok(())
}

#[tokio::test]
async fn explicit_approval_prompt_denial_does_not_continue() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace)?;
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let session = app.session().start_session().await?;
    let waiting = app
        .session()
        .submit_prompt(session.session_id.clone(), "approval:drop prod".to_owned())
        .await?;
    let approval_id = waiting.approval_request_id.expect("prompt approval id");
    let denied = app
        .task()
        .respond_approval(approval_id.clone(), "deny".to_owned(), "no".to_owned())
        .await?;
    assert_ne!(denied.task_lifecycle_state, "WAITING_APPROVAL");
    let after = app
        .task()
        .get_approval_request(approval_id)
        .await?
        .expect("prompt approval readable after deny");
    assert_eq!(after.approval_state, "DENIED");
    Ok(())
}
