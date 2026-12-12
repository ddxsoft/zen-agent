use std::path::Path;
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use sqlx::sqlite::SqliteConnectOptions;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use zen_agent_client::{
    probe_service, respond_approval_scoped, start_session_in_directory, submit_prompt,
    ApprovalScopeSnapshot, ScopedApprovalResponseRequest,
};
use zen_agent_proto::control::{session_control_client::SessionControlClient, SubmitPromptRequest};

#[test]
fn raw_loopback_request_can_reuse_an_existing_manual_workspace_grant() -> Result<()> {
    // Full service startup in debug builds needs more stack than a libtest thread.
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(run_workspace_ingress_probe())
        })?
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

async fn run_workspace_ingress_probe() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let workspace = temp.path().join("workspace");
    std::fs::create_dir(&workspace)?;
    std::fs::write(
        temp.path().join("service.json"),
        r#"{"bind_address":"127.0.0.1:0","auth":{"mode":"local_dev_single_user"},"chat_model":{"provider":"stub"}}"#,
    )?;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let endpoint = format!("http://{address}");
    let database = temp.path().join("runtime.sqlite3");
    let mut config = zen_agent_service::config::resolve_service_config(
        Some(address),
        Some(format!(
            "sqlite://{}",
            database.to_string_lossy().replace('\\', "/")
        )),
        Some(temp.path().to_path_buf()),
    )?;
    config.workspace_root = workspace.clone();
    config.scheduler.enabled = false;
    let (shutdown, stop) = oneshot::channel();
    let service = zen_agent_service::grpc::serve_with_listener_shutdown_and_config(
        listener,
        config,
        async move {
            let _ = stop.await;
        },
    );
    let exercise = async {
        let result = tokio::time::timeout(Duration::from_secs(20), async {
            while probe_service(&endpoint, Duration::from_millis(200))
                .await
                .is_err()
            {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            compare_loopback_callers(&endpoint, &workspace, &database).await
        })
        .await;
        let _ = shutdown.send(());
        result.context("workspace ingress probe timed out")?
    };

    let (served, exercised) = tokio::time::timeout(Duration::from_secs(35), async {
        tokio::join!(service, exercise)
    })
    .await
    .context("workspace ingress service did not stop")?;
    served?;
    exercised
}

async fn compare_loopback_callers(endpoint: &str, workspace: &Path, database: &Path) -> Result<()> {
    let session = start_session_in_directory(endpoint.to_owned(), workspace.to_path_buf()).await?;
    let first = submit_prompt(
        endpoint.to_owned(),
        session.session_id.clone(),
        r#"tool:native.fs.write {"path":"first.txt","content":"manually approved"}"#.to_owned(),
    )
    .await?;
    assert_eq!(first.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(!workspace.join("first.txt").exists());
    ensure!(!first.approval_request_id.is_empty(), "missing request ID");
    let approved = respond_approval_scoped(
        endpoint.to_owned(),
        ScopedApprovalResponseRequest {
            approval_request_id: first.approval_request_id,
            session_id: String::new(),
            turn_id: String::new(),
            tool_call_id: String::new(),
            request_id: String::new(),
            decision: "approve".to_owned(),
            note: "workspace ingress probe".to_owned(),
            approval_scope: ApprovalScopeSnapshot::Session,
        },
    )
    .await?;
    assert_eq!(approved.effective_scope, ApprovalScopeSnapshot::Session);
    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(
        std::fs::read_to_string(workspace.join("first.txt"))?,
        "manually approved"
    );

    // A fresh connection uses no CLI state, interactive capability, or local proof.
    let mut raw = SessionControlClient::connect(endpoint.to_owned()).await?;
    let second = raw
        .submit_prompt(SubmitPromptRequest {
            session_id: session.session_id.clone(),
            prompt_text:
                r#"tool:native.fs.write {"path":"second.txt","content":"retried through raw gRPC"}"#
                    .to_owned(),
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(second.task_lifecycle_state, "COMPLETED");
    assert!(second.approval_request_id.is_empty());
    assert_eq!(
        std::fs::read_to_string(workspace.join("second.txt"))?,
        "retried through raw gRPC"
    );

    let control = start_session_in_directory(endpoint.to_owned(), workspace.to_path_buf()).await?;
    let other = raw
        .submit_prompt(SubmitPromptRequest {
            session_id: control.session_id,
            prompt_text: r#"tool:native.fs.write {"path":"other.txt","content":"untouched"}"#
                .to_owned(),
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(other.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(!other.approval_request_id.is_empty());
    assert!(!workspace.join("other.txt").exists());

    let pool = sqlx::SqlitePool::connect_with(
        SqliteConnectOptions::new()
            .filename(database.join("runtime-v0200.sqlite3"))
            .read_only(true)
            .busy_timeout(Duration::from_secs(3)),
    )
    .await?;
    let grant_uses = sqlx::query_scalar::<_, i64>("SELECT use_count FROM approval_grants_v1")
        .fetch_all(&pool)
        .await?;
    assert_eq!(grant_uses, [1]);
    let approvals_and_consumptions = sqlx::query_as::<_, (String, i64)>(
        "SELECT a.event_kind, COUNT(*) FROM approval_audit_events_v1 a \
         JOIN scoped_approval_requests_v1 r ON r.request_id = a.request_id \
         WHERE r.session_id = ? GROUP BY a.event_kind ORDER BY a.event_kind",
    )
    .bind(&session.session_id)
    .fetch_all(&pool)
    .await?;
    assert_eq!(
        approvals_and_consumptions,
        [
            ("APPROVED".to_owned(), 2),
            ("CONSUMED".to_owned(), 2),
            ("REQUESTED".to_owned(), 2),
        ]
    );
    pool.close().await;
    Ok(())
}
