//! v0.31.0 E2E: large `native.shell.run` output is redacted before offload,
//! paged back through `native.shell.output_read`, and never exposed to generic
//! workspace reads or another session.

use std::path::Path;
use std::sync::Arc;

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
use zen_agent_domain::{ApprovalScope, ApprovalTtlPolicy, ToolCallCompletedPayload};

const OSS_URL: &str = "https://b.oss-cn-beijing.aliyuncs.com/x.mp4?OSSAccessKeyId=AKIAEXAMPLE&Signature=SIGNATURE&Expires=1";
const SK_SECRET: &str = "sk-live-secret-value";
const USERINFO_URL: &str = "https://alice:hunter2@media.internal/clip.mp4";

fn local_ingress() -> TrustedIngressContext {
    TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:50051".parse().unwrap(),
        Some("127.0.0.1:50052".parse().unwrap()),
    )
    .unwrap()
}

async fn build_app(db_path: &Path, profile_dir: &Path, workspace_root: &Path) -> Result<ZenAgentApp> {
    std::fs::create_dir_all(profile_dir)?;
    std::fs::create_dir_all(workspace_root)?;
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
    output: Option<Value>,
    error: String,
}

impl ToolCall {
    fn output(&self) -> Value {
        self.output.clone().unwrap_or_else(|| {
            panic!("expected tool output (error={:?})", self.error);
        })
    }

    fn text(&self) -> String {
        format!("{:?} {}", self.output, self.error)
    }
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
                output,
                error: error.to_string(),
            });
        }
    };
    let mut task_id = submitted.task_id.clone();
    if let Some(request_id) = submitted.approval_request_id.clone() {
        let Some(scope) = approve_scope else {
            return Ok(ToolCall {
                output: None,
                error: format!("pending approval {request_id}"),
            });
        };
        let approved = Box::pin(app.task().respond_approval_from_ingress(
            request_id,
            "approve".to_owned(),
            "v0310 e2e approve".to_owned(),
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
                    output,
                    error: error.to_string(),
                });
            }
        }
    }
    let output = latest_tool_output(app, session_id, Some(&task_id), tool_name).await?;
    Ok(ToolCall {
        output,
        error: String::new(),
    })
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_v0310_large_shell_output_offloads_and_pages_without_leaks() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&db_dir)?;

    // 500 KiB payload with OSS presigned URL, sk- secret, and URL userinfo.
    let mut payload = format!(
        "needle-line {OSS_URL} token {SK_SECRET} mirror {USERINFO_URL}\n"
    );
    let mut line = 0usize;
    while payload.len() < 512_000 {
        payload.push_str(&format!("bulk-line-{line:05}: {}", "abcdefgh".repeat(16)));
        payload.push('\n');
        line += 1;
    }
    payload.push_str("tail-marker-line\n");
    let subdir = workspace.join("log files");
    std::fs::create_dir(&subdir)?;
    std::fs::write(subdir.join("payload.txt"), &payload)?;

    let app = build_app(&db_dir.join("runtime.sqlite3"), &profile_dir, &workspace).await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();
    let workspace_id = app
        .session()
        .get_session(session.session_id.clone())
        .await?
        .expect("session")
        .workspace_id;

    let command = if cfg!(windows) {
        "type payload.txt"
    } else {
        "cat payload.txt"
    };

    // --- 1. Large shell output offloads to a redacted session artifact. -----
    let shell = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.shell.run",
        json!({"command": command, "cwd_relative": "./log files/"}),
        Some(ApprovalScope::Once),
    )
    .await?;
    let out = shell.output();
    assert_eq!(out["exit_code"], 0, "shell output: {out}");
    assert_eq!(out["cwd_relative"], "log files");
    assert_eq!(
        out["content_trust"],
        "untrusted_external_tool_output",
        "{out}"
    );
    let artifacts = out
        .get("output_artifacts")
        .filter(|value| value.is_object())
        .expect("offload must attach output_artifacts");
    let artifact_id = artifacts["artifact_id"]
        .as_str()
        .expect("artifact_id")
        .to_owned();
    assert!(artifact_id.starts_with("shell_"), "{artifact_id}");
    assert!(artifacts["stdout_bytes"].as_u64().unwrap_or(0) >= 500_000);

    let tool_text = serde_json::to_string(&out)?;
    assert!(!tool_text.contains(SK_SECRET));
    assert!(!tool_text.contains("Signature=SIGNATURE"));
    assert!(!tool_text.contains("alice:hunter2"));
    assert!(tool_text.contains("[REDACTED]"));

    // --- 2. Disk artifact holds no plaintext secrets. ------------------------
    let artifact_path = profile_dir
        .join("runtime-outputs")
        .join(&workspace_id)
        .join(&session.session_id)
        .join(format!("{artifact_id}.stdout"));
    let artifact_bytes = std::fs::read(&artifact_path)?;
    assert!(
        artifact_bytes.len() >= 500_000,
        "artifact must hold the captured 500 KiB output"
    );
    for needle in [
        SK_SECRET.as_bytes(),
        b"Signature=SIGNATURE",
        b"alice:hunter2",
    ] {
        assert!(
            !contains_bytes(&artifact_bytes, needle),
            "plaintext secret leaked into {}",
            artifact_path.display()
        );
    }
    assert!(contains_bytes(&artifact_bytes, b"[REDACTED]"));
    let artifact_text = String::from_utf8_lossy(&artifact_bytes).into_owned();

    // --- 3. native.shell.output_read pages back the redacted stream. ---------
    let mut offset = 0u64;
    let mut reassembled = String::new();
    let total_bytes = artifacts["stdout_bytes"].as_u64().expect("stdout_bytes");
    loop {
        let page = run_tool(
            &app,
            &session.session_id,
            ingress.clone(),
            "native.shell.output_read",
            json!({
                "artifact_id": artifact_id,
                "stream": "stdout",
                "offset_bytes": offset,
            }),
            None,
        )
        .await?;
        let page_out = page.output();
        assert_eq!(page_out["contract_kind"], "program_output_slice/v1");
        assert_eq!(page_out["tool"], "native.shell.output_read");
        assert_eq!(page_out["run_id"], artifact_id);
        assert_eq!(
            page_out["content_trust"],
            "untrusted_external_tool_output"
        );
        let content = page_out["content"].as_str().unwrap_or_default().to_owned();
        reassembled.push_str(&content);
        let next = page_out["next_offset_bytes"]
            .as_u64()
            .expect("next_offset_bytes");
        if page_out["truncated"].as_bool() == Some(false) {
            break;
        }
        assert!(next > offset, "paging cursor must advance");
        offset = next;
        assert!(offset <= total_bytes);
    }
    assert_eq!(reassembled, artifact_text);
    assert!(!reassembled.contains(SK_SECRET));
    assert!(!reassembled.contains("Signature=SIGNATURE"));
    assert!(reassembled.contains("needle-line"));
    assert!(reassembled.contains("[REDACTED]"));

    let grep = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.shell.output_read",
        json!({
            "artifact_id": artifact_id,
            "stream": "stdout",
            "grep_pattern": "needle-line",
        }),
        None,
    )
    .await?;
    let grep_out = grep.output();
    let grep_content = grep_out["content"].as_str().unwrap_or_default();
    assert!(grep_content.contains("needle-line"), "{grep_content}");
    assert!(!grep_content.contains(SK_SECRET));

    // --- 4. Generic workspace reads still cannot reach runtime artifacts. ----
    let blocked = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.fs.read",
        json!({
            "path": format!(".zen-agent/runtime-outputs/{workspace_id}/{}/{artifact_id}.stdout", session.session_id)
        }),
        None,
    )
    .await?;
    assert!(
        blocked.text().contains("readiness.path.sensitive_path"),
        "native.fs.read must keep runtime-outputs sensitive: {}",
        blocked.text()
    );

    // --- 5. Another session cannot read this artifact. ------------------------
    let other = app.session().start_session().await?;
    let denied = run_tool(
        &app,
        &other.session_id,
        ingress,
        "native.shell.output_read",
        json!({"artifact_id": artifact_id, "stream": "stdout"}),
        None,
    )
    .await?;
    assert!(
        denied.text().contains("program.output_not_found"),
        "cross-session read must fail: {}",
        denied.text()
    );

    drop(app);
    Ok(())
}
