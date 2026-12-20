use std::sync::Arc;

use anyhow::Result;
use serde_json::json;
use zen_agent_adapters::{
    InMemoryProtectedSecretBackend, ProtectedProgramSecretResolver, SqliteRuntimeStateStore,
    StubChatModel,
};
use zen_agent_app::{
    LocalWorkbenchTokenVerifier, RuntimeBuilder, SandboxRuntimeBootstrapConfig, SubmitPromptInput,
    TrustedIngressContext, ZenAgentApp,
};
use zen_agent_core::{ApprovalProfileConfig, SandboxProfileConfig};
use zen_agent_domain::ApprovalTtlPolicy;

async fn build_app(
    db_path: &std::path::Path,
    profile_dir: &std::path::Path,
    workspace_root: &std::path::Path,
) -> Result<ZenAgentApp> {
    std::fs::create_dir_all(workspace_root.join("sub"))?;
    std::fs::create_dir_all(profile_dir)?;
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(db_path, ttl).await?;
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let resolver = Arc::new(ProtectedProgramSecretResolver::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    RuntimeBuilder::sqlite_defaults()
        .with_database_url(db_url)
        .with_sqlite_runtime_state_store(store)
        .with_workspace_root(workspace_root.to_path_buf())
        .with_skill_discovery_tools_enabled(false)
        .with_program_secret_resolver(resolver)
        .with_sandbox_runtime_bootstrap(SandboxRuntimeBootstrapConfig {
            profile_dir: profile_dir.to_path_buf(),
            sandbox: SandboxProfileConfig::default_personal_native(),
            approval: ApprovalProfileConfig::default_personal_supervised(),
        })
        .build_with_chat_model(StubChatModel)
        .await
}

fn local_ingress() -> TrustedIngressContext {
    let verifier = LocalWorkbenchTokenVerifier::new("test-listing-e2e-token").unwrap();
    let proof = verifier.verify_bearer("test-listing-e2e-token").unwrap();
    TrustedIngressContext::local_workbench(
        "127.0.0.1:54321".parse().unwrap(),
        "127.0.0.1:50001".parse().unwrap(),
        proof,
    )
    .unwrap()
}

async fn pending_shell_approval(app: &ZenAgentApp, session_id: &str) -> Result<String> {
    let payload = json!({
        "command": "git rev-parse --show-toplevel",
        "cwd_relative": "sub",
    });
    let result = app
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session_id.to_owned(),
                turn_id: None,
                prompt_text: format!("tool:native.shell.run {payload}"),
                skill_names: Vec::new(),
            },
            local_ingress(),
        )
        .await?;
    result
        .approval_request_id
        .ok_or_else(|| anyhow::anyhow!("expected pending approval"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn list_session_approvals_filters_pending_and_preserves_shell_readonly_metadata(
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let app = build_app(
        &dir.path().join("db/runtime.sqlite3"),
        &dir.path().join("profile"),
        &dir.path().join("workspace"),
    )
    .await?;
    let session_a = app.session().start_session().await?;
    let session_b = app.session().start_session().await?;
    let approval_a = pending_shell_approval(&app, &session_a.session_id).await?;

    let pending = app
        .task()
        .list_session_approvals(session_a.session_id.clone(), true)
        .await?;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].approval_request_id, approval_a);
    assert_eq!(pending[0].approval_state, "PENDING");
    assert_eq!(pending[0].cwd_relative.as_deref(), Some("sub"));
    assert_eq!(pending[0].classification.as_deref(), Some("read"));
    assert_eq!(pending[0].execpolicy_family.as_deref(), Some("git_read"));
    assert!(pending[0]
        .execpolicy_digest
        .as_deref()
        .is_some_and(|digest| digest.starts_with("sha256:")));

    let session_b_approvals = app
        .task()
        .list_session_approvals(session_b.session_id.clone(), false)
        .await?;
    assert!(session_b_approvals.is_empty());

    let denied = Box::pin(app.task().respond_approval_from_ingress(
        approval_a.clone(),
        "deny".to_owned(),
        "listing test deny".to_owned(),
        zen_agent_app::RespondApprovalOptions::default(),
        local_ingress(),
    ))
    .await?;
    assert_eq!(denied.approval_state, "DENIED");

    let pending_after = app
        .task()
        .list_session_approvals(session_a.session_id.clone(), true)
        .await?;
    assert!(pending_after.is_empty());
    let all_after = app
        .task()
        .list_session_approvals(session_a.session_id.clone(), false)
        .await?;
    assert_eq!(all_after.len(), 1);
    assert_eq!(all_after[0].approval_request_id, approval_a);
    assert_eq!(all_after[0].approval_state, "DENIED");
    Ok(())
}
