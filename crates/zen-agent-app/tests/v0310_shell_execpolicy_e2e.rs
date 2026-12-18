//! v0.31.0 E2E: execpolicy read-only classification, family-scoped Session
//! reuse, cwd_relative binding, fail-closed execpolicy.toml, and team/origin
//! boundaries through the public ZenAgentApp surface.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde_json::{json, Value};
use zen_agent_adapters::{
    InMemoryProtectedSecretBackend, ProtectedProgramSecretResolver, SqliteRuntimeStateStore,
    StubChatModel,
};
use zen_agent_app::{
    RespondApprovalOptions, RuntimeBuilder, SandboxRuntimeBootstrapConfig, SubmitPromptInput,
    SubmitPromptResult, TrustedIngressContext, ZenAgentApp,
};
use zen_agent_core::{ApprovalProfileConfig, SandboxProfileConfig};
use zen_agent_domain::{
    ApprovalScope, ApprovalTtlPolicy, ToolCallCompletedPayload,
};

const SHELL_READ_ONLY_POLICY_REVISION: &str = "v0.31.0-shell-read-only-v1";
const OPAQUE_SHELL_POLICY_REVISION: &str = "v0.20.0-opaque-shell-once-v1";

fn local_ingress() -> TrustedIngressContext {
    TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:50051".parse().unwrap(),
        Some("127.0.0.1:50052".parse().unwrap()),
    )
    .unwrap()
}

async fn build_app(
    db_path: &Path,
    profile_dir: &Path,
    workspace_root: &Path,
) -> Result<ZenAgentApp> {
    std::fs::create_dir_all(profile_dir)?;
    std::fs::create_dir_all(workspace_root)?;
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

async fn latest_tool_output(
    app: &ZenAgentApp,
    session_id: &str,
    task_id: Option<&str>,
    tool_name: &str,
) -> Result<Option<Value>> {
    let events = app
        .session()
        .list_runtime_events_after(session_id.to_owned(), 0)
        .await?;
    let found = events.into_iter().rev().find(|event| {
        event.event_kind == "ToolCallCompleted"
            && serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json).is_ok_and(
                |payload| {
                    payload.tool_name.starts_with(tool_name)
                        && task_id.is_none_or(|task| payload.task_id == task)
                },
            )
    });
    Ok(found.and_then(|event| {
        let payload: ToolCallCompletedPayload = serde_json::from_str(&event.payload_json).ok()?;
        serde_json::from_str::<Value>(&payload.output_json).ok()
    }))
}

struct ToolCall {
    task_id: Option<String>,
    output: Option<Value>,
    error: String,
    pending_approval_request_id: Option<String>,
    approval_command: Option<String>,
}

impl ToolCall {
    fn output(&self) -> Value {
        self.output.clone().unwrap_or_else(|| {
            panic!(
                "expected tool output (error={:?}, pending={:?})",
                self.error, self.pending_approval_request_id
            )
        })
    }

    fn text(&self) -> String {
        format!(
            "{:?} {} {:?}",
            self.output, self.error, self.pending_approval_request_id
        )
    }
}

async fn approval_event_command(
    app: &ZenAgentApp,
    session_id: &str,
    request_id: &str,
) -> Result<Option<String>> {
    let events = app
        .session()
        .list_runtime_events_after(session_id.to_owned(), 0)
        .await?;
    Ok(events.into_iter().rev().find_map(|event| {
        if event.event_kind != "ApprovalRequired" {
            return None;
        }
        let payload: Value = serde_json::from_str(&event.payload_json).ok()?;
        (payload["approval_request_id"] == request_id)
            .then(|| payload["command"].as_str().map(str::to_owned))
            .flatten()
    }))
}

async fn run_tool(
    app: &ZenAgentApp,
    session_id: &str,
    ingress: TrustedIngressContext,
    tool_name: &str,
    payload: Value,
    approve_scope: Option<ApprovalScope>,
) -> Result<ToolCall> {
    let prompt = format!("tool:{tool_name} {payload}");
    let submitted = Box::pin(app.session().submit_prompt_from_ingress(
        SubmitPromptInput {
            session_id: session_id.to_owned(),
            turn_id: None,
            prompt_text: prompt,
            skill_names: vec![],
        },
        ingress.clone(),
    ))
    .await;
    let submitted: SubmitPromptResult = match submitted {
        Ok(submitted) => submitted,
        Err(error) => {
            let output = latest_tool_output(app, session_id, None, tool_name).await?;
            return Ok(ToolCall {
                task_id: None,
                output,
                error: error.to_string(),
                pending_approval_request_id: None,
                approval_command: None,
            });
        }
    };
    let mut task_id = submitted.task_id.clone();
    if let Some(request_id) = submitted.approval_request_id.clone() {
        let approval_command =
            approval_event_command(app, session_id, &request_id).await?;
        let Some(scope) = approve_scope else {
            return Ok(ToolCall {
                task_id: Some(task_id),
                output: None,
                error: String::new(),
                pending_approval_request_id: Some(request_id),
                approval_command,
            });
        };
        let approved = Box::pin(app.task().respond_approval_from_ingress(
            request_id,
            "approve".to_owned(),
            "v0310 execpolicy e2e approve".to_owned(),
            RespondApprovalOptions {
                requested_scope: Some(scope),
                ..Default::default()
            },
            ingress,
        ))
        .await;
        match approved {
            Ok(approved) => task_id = approved.task_id,
            Err(error) => {
                let output = latest_tool_output(app, session_id, None, tool_name).await?;
                return Ok(ToolCall {
                    task_id: Some(task_id),
                    output,
                    error: error.to_string(),
                    pending_approval_request_id: None,
                    approval_command,
                });
            }
        }
    }
    let output = latest_tool_output(app, session_id, Some(&task_id), tool_name).await?;
    Ok(ToolCall {
        task_id: Some(task_id),
        output,
        error: String::new(),
        pending_approval_request_id: None,
        approval_command: None,
    })
}

async fn deny(
    app: &ZenAgentApp,
    request_id: String,
    ingress: TrustedIngressContext,
) -> Result<()> {
    Box::pin(app.task().respond_approval_from_ingress(
        request_id,
        "deny".to_owned(),
        "v0310 execpolicy e2e deny".to_owned(),
        RespondApprovalOptions::default(),
        ingress,
    ))
    .await?;
    Ok(())
}

async fn wait_for_approval_request(app: &ZenAgentApp, task_id: &str) -> Result<String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(snapshot) = app.task().get_task(task_id.to_owned()).await? {
            if snapshot.lifecycle_state == "WAITING_APPROVAL" {
                if let Some(request_id) = snapshot.latest_approval_request_id {
                    return Ok(request_id);
                }
            }
        }
        if tokio::time::Instant::now() >= deadline {
            anyhow::bail!("timed out waiting for approval request on task {task_id}");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_v0310_attack_vectors_never_become_read_only() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let app = build_app(&dir.path().join("db/runtime.sqlite3"), &profile_dir, &workspace).await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    for command in [
        "git status && rm -rf x",
        "git status; whoami",
        "git status | cat",
        "git status > out.txt",
        "git -c core.pager=sh status",
        "rg --pre sh foo",
        "cat .env",
        "cat README.md",
        "cargo check",
        "git diff",
        "git status",
        "cat .zen-agent/programs.toml",
        "git status %PATH%",
        "git status ^& whoami",
        "$(whoami)",
        "cat .e*",
    ] {
        let pending = run_tool(
            &app,
            &session.session_id,
            ingress.clone(),
            "native.shell.run",
            json!({"command": command}),
            None,
        )
        .await?;
        let request_id = pending
            .pending_approval_request_id
            .clone()
            .unwrap_or_else(|| panic!("{command}: expected approval prompt, got {}", pending.text()));
        let snapshot = app
            .task()
            .get_approval_request(request_id.clone())
            .await?
            .unwrap_or_else(|| panic!("{command}: approval snapshot missing"));
        let sandbox = snapshot
            .sandbox_approval
            .unwrap_or_else(|| panic!("{command}: missing sandbox approval snapshot"));
        assert_eq!(
            sandbox.legal_scopes,
            BTreeSet::from([ApprovalScope::Once]),
            "{command}: attack vector must be once-only"
        );
        assert_eq!(sandbox.policy_revision, OPAQUE_SHELL_POLICY_REVISION, "{command}");
        assert!(
            sandbox.risks.iter().any(|risk| risk == "process_execute"),
            "{command}: risks={:?}",
            sandbox.risks
        );
        assert!(
            sandbox.risks.iter().any(|risk| risk == "workspace_write"),
            "{command}: risks={:?}",
            sandbox.risks
        );
        let command_line = pending.approval_command.unwrap_or_default();
        assert!(
            !command_line.contains("classification: read"),
            "{command}: opaque card must not advertise read classification: {command_line}"
        );
        deny(&app, request_id, ingress.clone()).await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_v0310_family_scoped_session_reuse_and_write_stays_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let app = build_app(&dir.path().join("db/runtime.sqlite3"), &profile_dir, &workspace).await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    let first = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.shell.run",
        json!({"command":"git rev-parse --show-toplevel"}),
        Some(ApprovalScope::Session),
    )
    .await?;
    let first_out = first.output();
    assert_eq!(first_out["execpolicy_family"], "git_read", "{first_out}");
    assert_eq!(first_out["content_trust"], "untrusted_external_tool_output");

    // Same family reuses the Session grant without a new prompt.
    let second = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.shell.run",
        json!({"command":"git rev-parse --is-inside-work-tree"}),
        None,
    )
    .await?;
    assert!(
        second.pending_approval_request_id.is_none(),
        "same-family read must reuse the grant: {}",
        second.text()
    );
    let second_out = second.output();
    assert_eq!(second_out["execpolicy_family"], "git_read", "{second_out}");
    assert_eq!(
        second_out["content_trust"],
        "untrusted_external_tool_output"
    );

    // A different family still prompts.
    let other_family = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.shell.run",
        json!({"command":"pwd"}),
        None,
    )
    .await?;
    let other_request = other_family
        .pending_approval_request_id
        .clone()
        .unwrap_or_else(|| panic!("pwd must prompt: {}", other_family.text()));
    deny(&app, other_request, ingress.clone()).await?;

    // Writes stay opaque once-only.
    let write = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.shell.run",
        json!({"command":"git commit -m x"}),
        None,
    )
    .await?;
    let write_request = write
        .pending_approval_request_id
        .clone()
        .unwrap_or_else(|| panic!("git commit must prompt: {}", write.text()));
    let write_snapshot = app
        .task()
        .get_approval_request(write_request.clone())
        .await?
        .expect("write approval snapshot");
    let write_sandbox = write_snapshot.sandbox_approval.expect("write sandbox approval");
    assert_eq!(
        write_sandbox.legal_scopes,
        BTreeSet::from([ApprovalScope::Once])
    );
    assert_eq!(write_sandbox.policy_revision, OPAQUE_SHELL_POLICY_REVISION);
    assert!(write_sandbox.risks.iter().any(|risk| risk == "workspace_write"));
    let write_command = approval_event_command(&app, &session.session_id, &write_request)
        .await?
        .unwrap_or_default();
    assert!(!write_command.contains("classification: read"), "{write_command}");
    deny(&app, write_request, ingress).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_v0310_cwd_relative_with_read_only_family() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let app = build_app(&dir.path().join("db/runtime.sqlite3"), &profile_dir, &workspace).await?;
    std::fs::create_dir_all(workspace.join("sub dir"))?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    let pending = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.shell.run",
        json!({"command":"git rev-parse --show-toplevel","cwd_relative":"sub dir"}),
        None,
    )
    .await?;
    let request_id = pending
        .pending_approval_request_id
        .clone()
        .expect("cwd read-only approval prompt");
    let snapshot = app
        .task()
        .get_approval_request(request_id.clone())
        .await?
        .expect("cwd approval snapshot");
    let sandbox = snapshot.sandbox_approval.expect("cwd sandbox approval");
    assert_eq!(
        sandbox.legal_scopes,
        BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session])
    );
    assert_eq!(sandbox.policy_revision, SHELL_READ_ONLY_POLICY_REVISION);
    assert!(sandbox.reusable_scope_summary.is_some());
    let command_line = pending.approval_command.unwrap_or_default();
    assert!(
        command_line.contains("cwd_relative: sub dir"),
        "card must show cwd_relative: {command_line}"
    );
    assert!(
        command_line.contains("classification: read (execpolicy: git_read)"),
        "card must show read classification: {command_line}"
    );
    assert!(
        command_line.contains("execpolicy_digest: sha256:"),
        "card must show digest prefix: {command_line}"
    );
    let approved = Box::pin(app.task().respond_approval_from_ingress(
        request_id,
        "approve".to_owned(),
        "cwd once approve".to_owned(),
        RespondApprovalOptions {
            requested_scope: Some(ApprovalScope::Once),
            ..Default::default()
        },
        ingress.clone(),
    ))
    .await?;
    let output = latest_tool_output(
        &app,
        &session.session_id,
        Some(&approved.task_id),
        "native.shell.run",
    )
    .await?
    .expect("cwd shell output");
    assert_eq!(output["cwd_relative"], "sub dir", "{output}");
    assert_eq!(output["execpolicy_family"], "git_read", "{output}");

    for (cwd, expected) in [
        ("missing", "opaque_shell.cwd_escape"),
        ("../escape", "opaque_shell.cwd_invalid"),
    ] {
        let invalid = run_tool(
            &app,
            &session.session_id,
            ingress.clone(),
            "native.shell.run",
            json!({"command":"git rev-parse --show-toplevel","cwd_relative":cwd}),
            None,
        )
        .await?;
        assert!(
            invalid.text().contains(expected),
            "cwd {cwd} must fail with {expected}: {}",
            invalid.text()
        );
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_v0310_execpolicy_toml_with_interpreter_rule_disables_all_reuse() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::write(
        profile_dir.join("execpolicy.toml"),
        "schema_version = 1\n\n[[custom_rules]]\nfamily = \"shell_alias\"\nexecutable = \"sh\"\nsubcommand_prefix = [\"--version\"]\n",
    )?;
    let app = build_app(&dir.path().join("db/runtime.sqlite3"), &profile_dir, &workspace).await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    let pending = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.shell.run",
        json!({"command":"git rev-parse --show-toplevel"}),
        None,
    )
    .await?;
    let request_id = pending
        .pending_approval_request_id
        .clone()
        .unwrap_or_else(|| panic!("bad config must disable reuse: {}", pending.text()));
    let snapshot = app
        .task()
        .get_approval_request(request_id.clone())
        .await?
        .expect("approval snapshot");
    let sandbox = snapshot.sandbox_approval.expect("sandbox approval");
    assert_eq!(
        sandbox.legal_scopes,
        BTreeSet::from([ApprovalScope::Once])
    );
    assert_eq!(sandbox.policy_revision, OPAQUE_SHELL_POLICY_REVISION);
    let command_line = pending.approval_command.unwrap_or_default();
    assert!(!command_line.contains("classification: read"));
    deny(&app, request_id, ingress).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_v0310_team_edition_and_non_local_origin_never_reuse() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::write(
        profile_dir.join("execpolicy.toml"),
        "schema_version = 1\nenabled = true\n",
    )?;

    // Non-local origins never obtain a ShellReadOnly plan.
    let app = build_app(&dir.path().join("personal/runtime.sqlite3"), &profile_dir, &workspace).await?;
    let session = app.session().start_session().await?;
    for denied_ingress in [
        TrustedIngressContext::scheduler(),
        TrustedIngressContext::channel(),
        TrustedIngressContext::remote_http(),
    ] {
        let denied = run_tool(
            &app,
            &session.session_id,
            denied_ingress,
            "native.shell.run",
            json!({"command":"git rev-parse --show-toplevel"}),
            None,
        )
        .await?;
        assert!(
            denied.output.as_ref().and_then(|v| v.get("execpolicy_family")).is_none(),
            "non-local origin must not get read-only shell: {}",
            denied.text()
        );
        assert!(
            denied.pending_approval_request_id.is_none()
                || denied.error.contains("sandbox")
                || denied.error.contains("remote")
                || denied.error.contains("opaque_shell"),
            "unexpected non-local shell outcome: {}",
            denied.text()
        );
    }

    // ACP may run read-only shell but is offered Once only.
    let acp_session = app.session().start_session().await?;
    let acp_pending = run_tool(
        &app,
        &acp_session.session_id,
        TrustedIngressContext::acp_bridge(),
        "native.shell.run",
        json!({"command":"git rev-parse --show-toplevel"}),
        None,
    )
    .await?;
    let acp_request = match acp_pending.pending_approval_request_id.clone() {
        Some(request_id) => request_id,
        None => {
            let task_id = acp_pending
                .task_id
                .clone()
                .ok_or_else(|| anyhow::anyhow!("ACP shell submission lost task id: {}", acp_pending.text()))?;
            wait_for_approval_request(&app, &task_id).await?
        }
    };
    let acp_snapshot = app
        .task()
        .get_approval_request(acp_request.clone())
        .await?
        .expect("ACP approval snapshot");
    let acp_sandbox = acp_snapshot.sandbox_approval.expect("ACP sandbox approval");
    assert_eq!(
        acp_sandbox.legal_scopes,
        BTreeSet::from([ApprovalScope::Once])
    );
    assert_eq!(acp_sandbox.policy_revision, SHELL_READ_ONLY_POLICY_REVISION);
    deny(&app, acp_request, TrustedIngressContext::acp_bridge()).await?;

    // Team edition keeps shell once-only / denied with no Session reuse.
    let team_db = dir.path().join("team/runtime.sqlite3");
    std::fs::create_dir_all(team_db.parent().unwrap())?;
    let team_policy = dir.path().join("team-risk-policy.toml");
    std::fs::write(
        &team_policy,
        "schema_revision = 1\n\n[risk]\nread_workspace = \"allow\"\nwrite_workspace = \"allow\"\nexecute_process = \"approve_session\"\nexternal_mutation = \"approve_once\"\nsensitive_shared = \"approve_maintainer\"\n",
    )?;
    let team_url = format!("sqlite://{}", team_db.to_string_lossy().replace('\\', "/"));
    let team_workspace = dir.path().join("team-workspace");
    std::fs::create_dir_all(&team_workspace)?;
    let team_app = RuntimeBuilder::sqlite_defaults()
        .with_database_url(team_url)
        .with_workspace_root(team_workspace)
        .with_team_enforced(true)
        .with_team_risk_policy_path(team_policy)
        .build()
        .await?;
    let team_session = team_app.session().start_session().await?;
    let team_outcome = run_tool(
        &team_app,
        &team_session.session_id,
        local_ingress(),
        "native.shell.run",
        json!({"command":"git rev-parse --show-toplevel"}),
        Some(ApprovalScope::Session),
    )
    .await?;
    let text = team_outcome.text();
    assert!(
        !text.contains("execpolicy_family"),
        "team edition must never produce read-only shell output: {text}"
    );
    assert!(
        text.contains("team_edition_denied")
            || text.contains("sandbox.backend_unavailable")
            || text.contains("sandbox.docker_required")
            || text.contains("approval.ingress"),
        "team shell must be denied/unavailable: {text}"
    );
    Ok(())
}
