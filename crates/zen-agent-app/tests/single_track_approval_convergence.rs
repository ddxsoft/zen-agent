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
