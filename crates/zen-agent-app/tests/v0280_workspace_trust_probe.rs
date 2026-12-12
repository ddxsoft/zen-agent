use std::time::Duration;

use anyhow::{Context, Result};
use sqlx::{sqlite::SqliteConnectOptions, SqlitePool};
use zen_agent_adapters::{migrate_approval_authority_v0200, SqliteRuntimeStateStore};
use zen_agent_app::{
    RespondApprovalOptions, RuntimeBuilder, SubmitPromptInput, TrustedIngressContext,
};
use zen_agent_domain::{ApprovalScope, ApprovalTtlPolicy};

fn local_ingress() -> TrustedIngressContext {
    TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:50051".parse().unwrap(),
        Some("127.0.0.1:50052".parse().unwrap()),
    )
    .unwrap()
}

fn write_prompt(session_id: &str, path: &str) -> SubmitPromptInput {
    let input = serde_json::json!({ "path": path, "content": "workspace probe" });
    SubmitPromptInput {
        session_id: session_id.to_owned(),
        turn_id: None,
        prompt_text: format!("tool:native.fs.write {input}"),
        skill_names: vec![],
    }
}

#[tokio::test]
async fn manual_workspace_grant_audit_failure_prevents_writes() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let workspace = temp.path().join("workspace");
    std::fs::create_dir(&workspace)?;
    let configured = temp.path().join("runtime.sqlite3");
    let migration = migrate_approval_authority_v0200(&configured).await?;
    let pool = SqlitePool::connect_with(
        SqliteConnectOptions::new()
            .filename(migration.database_path)
            .busy_timeout(Duration::from_secs(5)),
    )
    .await?;
    let build_app = || async {
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(
            &configured,
            ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?;
        RuntimeBuilder::sqlite_defaults()
            .with_database_url(format!("sqlite://{}", configured.display()))
            .with_sqlite_runtime_state_store(store)
            .with_workspace_root(workspace.clone())
            .build()
            .await
    };
    let app = build_app().await?;
    let session_id = app.session().start_session().await?.session_id;
    let pending = app
        .session()
        .submit_prompt_from_ingress(write_prompt(&session_id, "first.txt"), local_ingress())
        .await?;
    assert_eq!(pending.approval_request_state.as_deref(), Some("PENDING"));
    let request_id = pending.approval_request_id.context("first request ID")?;

    sqlx::query(
        "CREATE TRIGGER fail_grant_approval_audit BEFORE INSERT ON approval_audit_events_v1 \
         WHEN NEW.event_kind = 'APPROVED' \
         BEGIN SELECT RAISE(ABORT, 'forced grant approval audit failure'); END",
    )
    .execute(&pool)
    .await?;
    let task = app.task();
    let approve = || {
        task.respond_approval_from_ingress(
            request_id.clone(),
            "approve".to_owned(),
            "workspace test".to_owned(),
            RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::Session),
                ..Default::default()
            },
            local_ingress(),
        )
    };
    let error = approve().await.expect_err("the grant audit must succeed");
    assert!(format!("{error:#}").contains("forced grant approval audit failure"));
    assert!(!workspace.join("first.txt").exists());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM approval_grants_v1")
            .fetch_one(&pool)
            .await?,
        0
    );

    sqlx::query("DROP TRIGGER fail_grant_approval_audit")
        .execute(&pool)
        .await?;
    assert_eq!(approve().await?.effective_scope, ApprovalScope::Session);
    assert_eq!(
        std::fs::read_to_string(workspace.join("first.txt"))?,
        "workspace probe"
    );
    drop(app);

    let app = build_app().await?;
    assert!(app
        .session()
        .get_session(session_id.clone())
        .await?
        .is_some());
    sqlx::query(
        "CREATE TRIGGER fail_grant_reuse_audit BEFORE INSERT ON approval_audit_events_v1 \
         WHEN NEW.event_kind = 'CONSUMED' \
         BEGIN SELECT RAISE(ABORT, 'forced grant reuse audit failure'); END",
    )
    .execute(&pool)
    .await?;
    let error = app
        .session()
        .submit_prompt_from_ingress(write_prompt(&session_id, "second.txt"), local_ingress())
        .await
        .expect_err("the grant reuse audit must succeed");
    assert!(format!("{error:#}").contains("forced grant reuse audit failure"));
    assert!(!workspace.join("second.txt").exists());
    let reuse_state: String = sqlx::query_scalar(
        "SELECT lifecycle_state FROM scoped_approval_requests_v1 WHERE session_id = ? AND request_id <> ?",
    )
    .bind(&session_id)
    .bind(&request_id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(reuse_state, "PENDING");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT use_count FROM approval_grants_v1")
            .fetch_one(&pool)
            .await?,
        0
    );
    Ok(())
}
