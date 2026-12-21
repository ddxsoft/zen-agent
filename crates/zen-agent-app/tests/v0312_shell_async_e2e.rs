//! v0.31.2 E2E acceptance suite: dual-stream redacted progress + SQLite replay,
//! async promotion / wait_any / offload / notify_only injection, quota,
//! cross-session isolation and timeout approval binding, cooperative
//! cancel / interrupt_session / shutdown over real local subprocesses.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use zen_agent_adapters::{
    InMemoryProtectedSecretBackend, ProtectedProgramSecretResolver, SqliteRuntimeStateStore,
    StubChatModel,
};
use zen_agent_app::{
    ApprovalRequestSnapshot, RespondApprovalOptions, RuntimeBuilder, SandboxRuntimeBootstrapConfig,
    SubmitPromptInput, SubmitPromptResult, TrustedIngressContext, ZenAgentApp,
};
use zen_agent_core::{ApprovalProfileConfig, SandboxProfileConfig};
use zen_agent_domain::{
    ApprovalScope, ApprovalTtlPolicy, ChatCompletionOutcome, ChatCompletionRequest,
    ChatCompletionResult, ModelMessage, ModelMessageRole, ShellRunFinishedPayload,
    ShellRunProgressPayload, ShellRunStartedPayload, ToolCallCompletedPayload,
};
use zen_agent_ports::{ChatModelPort, ExecutionCancellationSafety};

const SK_SECRET: &str = "sk-secret-v0312-plaintext-token";
const OSS_URL: &str = "https://b.oss-cn-beijing.aliyuncs.com/x.mp4?OSSAccessKeyId=AKIAEXAMPLE&Signature=SIGNATURE&Expires=1";
const USERINFO_URL: &str = "https://alice:hunter2@media.internal/clip.mp4";
const SHELL_READ_ONLY_POLICY_REVISION: &str = "v0.31.0-shell-read-only-v1";
const OPAQUE_SHELL_POLICY_REVISION: &str = "v0.20.0-opaque-shell-once-v1";

// --- Shared harness -------------------------------------------------------

fn local_ingress() -> TrustedIngressContext {
    TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:50051".parse().unwrap(),
        Some("127.0.0.1:50052".parse().unwrap()),
    )
    .unwrap()
}

/// Boxes the large `submit_prompt_from_ingress`/`respond_approval_from_ingress`
/// futures inside a callee so their debug-build state machines are never
/// materialised on the caller's poll stack.
fn submit_prompt_boxed<'a>(
    app: &'a ZenAgentApp,
    input: SubmitPromptInput,
    ingress: TrustedIngressContext,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<SubmitPromptResult>> + Send + 'a>> {
    Box::pin(async move {
        let session = app.session();
        session.submit_prompt_from_ingress(input, ingress).await
    })
}

fn respond_approval_boxed<'a>(
    app: &'a ZenAgentApp,
    request_id: String,
    decision: String,
    note: String,
    options: RespondApprovalOptions,
    ingress: TrustedIngressContext,
) -> std::pin::Pin<
    Box<
        dyn std::future::Future<Output = Result<zen_agent_app::ApprovalResponseResult>> + Send + 'a,
    >,
> {
    Box::pin(async move {
        let task = app.task();
        task.respond_approval_from_ingress(request_id, decision, note, options, ingress)
            .await
    })
}

/// Chat model stub that records every completion request without doing any work.
#[derive(Clone, Default)]
struct RecordingModel {
    requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
}

impl RecordingModel {
    fn requests(&self) -> Vec<ChatCompletionRequest> {
        self.requests
            .lock()
            .expect("recording model mutex poisoned")
            .clone()
    }
}

#[async_trait]
impl ChatModelPort for RecordingModel {
    async fn complete(
        &self,
        request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        self.requests
            .lock()
            .expect("recording model mutex poisoned")
            .push(request);
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("recorded"),
            },
        })
    }

    fn cancellation_safety(&self) -> ExecutionCancellationSafety {
        ExecutionCancellationSafety::Cooperative
    }
}

async fn build_app(
    db_path: &Path,
    profile_dir: &Path,
    workspace_root: &Path,
) -> Result<ZenAgentApp> {
    build_app_with_model(db_path, profile_dir, workspace_root, StubChatModel).await
}

async fn build_app_with_model<M>(
    db_path: &Path,
    profile_dir: &Path,
    workspace_root: &Path,
    model: M,
) -> Result<ZenAgentApp>
where
    M: ChatModelPort + Clone + 'static,
{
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
        .build_with_chat_model(model)
        .await
}

fn temp_layout(
    dir: &tempfile::TempDir,
) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    (workspace, profile_dir, db_dir)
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
    let submitted = submit_prompt_boxed(
        app,
        SubmitPromptInput {
            session_id: session_id.to_owned(),
            turn_id: None,
            prompt_text: prompt,
            skill_names: vec![],
        },
        ingress.clone(),
    )
    .await;
    let submitted: SubmitPromptResult = match submitted {
        Ok(submitted) => submitted,
        Err(error) => {
            let output = latest_tool_output(app, session_id, None, tool_name).await?;
            return Ok(ToolCall {
                output,
                error: error.to_string(),
                pending_approval_request_id: None,
                approval_command: None,
            });
        }
    };
    let mut task_id = submitted.task_id.clone();
    if let Some(request_id) = submitted.approval_request_id.clone() {
        let approval_command = approval_event_command(app, session_id, &request_id).await?;
        let Some(scope) = approve_scope else {
            return Ok(ToolCall {
                output: None,
                error: String::new(),
                pending_approval_request_id: Some(request_id),
                approval_command,
            });
        };
        let approved = respond_approval_boxed(
            app,
            request_id,
            "approve".to_owned(),
            "v0312 shell async e2e approve".to_owned(),
            RespondApprovalOptions {
                requested_scope: Some(scope),
                ..Default::default()
            },
            ingress,
        )
        .await;
        match approved {
            Ok(approved) => task_id = approved.task_id,
            Err(error) => {
                let output = latest_tool_output(app, session_id, None, tool_name).await?;
                return Ok(ToolCall {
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
        output,
        error: String::new(),
        pending_approval_request_id: None,
        approval_command: None,
    })
}

async fn deny(app: &ZenAgentApp, request_id: String, ingress: TrustedIngressContext) -> Result<()> {
    respond_approval_boxed(
        app,
        request_id,
        "deny".to_owned(),
        "v0312 shell async e2e deny".to_owned(),
        RespondApprovalOptions::default(),
        ingress,
    )
    .await?;
    Ok(())
}

async fn approval_snapshot(app: &ZenAgentApp, request_id: &str) -> Result<ApprovalRequestSnapshot> {
    app.task()
        .get_approval_request(request_id.to_owned())
        .await?
        .with_context(|| format!("approval snapshot missing for {request_id}"))
}

fn argument_shape(snapshot: &ApprovalRequestSnapshot) -> Value {
    let sandbox = snapshot
        .sandbox_approval
        .as_ref()
        .expect("sandbox approval snapshot");
    serde_json::from_str(&sandbox.execution_summary.argument_shape_json)
        .expect("argument_shape_json must be JSON")
}

/// Reads every runtime event through the bounded SQLite-backed read path,
/// paginating until drained.
async fn all_runtime_events(
    app: &ZenAgentApp,
    session_id: &str,
) -> Result<Vec<(i64, String, String)>> {
    const PAGE: usize = 64;
    let mut cursor = 0_i64;
    let mut collected = Vec::new();
    loop {
        let page = app
            .session()
            .list_runtime_events_after_bounded(session_id.to_owned(), cursor, PAGE)
            .await?;
        let fetched = page.len();
        for event in page {
            assert!(
                event.sequence_no > cursor,
                "runtime events must advance: {} <= {cursor}",
                event.sequence_no
            );
            cursor = event.sequence_no;
            collected.push((event.sequence_no, event.event_kind, event.payload_json));
        }
        if fetched < PAGE {
            break;
        }
    }
    Ok(collected)
}

async fn events_of_kind(app: &ZenAgentApp, session_id: &str, kind: &str) -> Result<Vec<Value>> {
    all_runtime_events(app, session_id)
        .await?
        .into_iter()
        .filter(|(_, event_kind, _)| event_kind == kind)
        .map(|(_, _, payload_json)| {
            serde_json::from_str::<Value>(&payload_json)
                .with_context(|| format!("{kind} payload must be JSON: {payload_json}"))
        })
        .collect()
}

async fn wait_for_event(
    app: &ZenAgentApp,
    session_id: &str,
    kind: &str,
    mut predicate: impl FnMut(&Value) -> bool,
) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        for event in events_of_kind(app, session_id, kind).await? {
            if predicate(&event) {
                return Ok(event);
            }
        }
        if Instant::now() >= deadline {
            anyhow::bail!("timed out waiting for {kind} in session {session_id}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_shell_progress_line(
    app: &ZenAgentApp,
    session_id: &str,
    handle_id: &str,
    needle: &str,
) -> Result<Value> {
    wait_for_event(app, session_id, "shell.run.progress", |event| {
        event["handle_id"] == handle_id
            && event["line"]
                .as_str()
                .is_some_and(|line| line.contains(needle))
    })
    .await
}

async fn wait_for_shell_finished(
    app: &ZenAgentApp,
    session_id: &str,
    handle_id: &str,
) -> Result<Value> {
    wait_for_event(app, session_id, "shell.run.finished", |event| {
        event["handle_id"] == handle_id
    })
    .await
}

// --- Scenario 1 -----------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_sync_shell_streams_dual_redacted_progress_and_sqlite_replay() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (workspace, profile_dir, db_dir) = temp_layout(&dir);
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&db_dir)?;

    // Raw bytes dumped by `type`/`cat`: bare `\r` segments, `sk-` secret,
    // presigned URL, and URL userinfo on both stdout and stderr.
    std::fs::write(
        workspace.join("payload.txt"),
        format!("stdout-line {SK_SECRET} {OSS_URL}\rprogress-10%\rprogress-60%\ntail-out-line\n"),
    )?;
    std::fs::write(
        workspace.join("err.txt"),
        format!("stderr-line {USERINFO_URL} {OSS_URL}\nstderr-tail-line\n"),
    )?;

    let app = build_app(&db_dir.join("runtime.sqlite3"), &profile_dir, &workspace).await?;
    let session = app.session().start_session().await?;
    let session_id = session.session_id.clone();
    let ingress = local_ingress();
    let command = if cfg!(windows) {
        "type payload.txt & type err.txt 1>&2"
    } else {
        "cat payload.txt; cat err.txt >&2"
    };

    // No `wait_secs`: stays strictly synchronous.
    let call = run_tool(
        &app,
        &session_id,
        ingress.clone(),
        "native.shell.run",
        json!({ "command": command }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(
        call.error.is_empty(),
        "sync shell must succeed: {}",
        call.text()
    );
    let card_command = call.approval_command.clone().unwrap_or_default();
    assert!(
        !card_command.contains("[timeout_secs:"),
        "default timeout must not decorate the card: {card_command}"
    );
    let out = call.output();
    assert_eq!(out["exit_code"], 0, "shell output: {out}");
    assert_eq!(out["timeout_secs"], 120, "{out}");
    assert_eq!(
        out["content_trust"], "untrusted_external_tool_output",
        "{out}"
    );
    assert!(
        !out["contract_kind"]
            .as_str()
            .is_some_and(|kind| kind == "shell_async_handle/v1"),
        "sync shell must not promote: {out}"
    );
    // The inline (non-offloaded) sync result keeps the command's raw stdout/stderr,
    // matching the pre-existing v0.31.0 inline shell contract; redaction is
    // enforced on the streamed progress events and on offloaded artifacts.
    let stdout = out["stdout"].as_str().unwrap_or_default();
    let stderr = out["stderr"].as_str().unwrap_or_default();
    assert!(stdout.contains("tail-out-line"), "{out}");
    assert!(stdout.contains("progress-60%"), "{out}");
    assert!(stderr.contains("stderr-tail-line"), "{out}");

    // ShellRun* events: started (sync), dual-stream redacted progress, finished.
    let started = events_of_kind(&app, &session_id, "shell.run.started").await?;
    assert_eq!(
        started.len(),
        1,
        "sync run must emit one started event: {started:?}"
    );
    let started_typed: ShellRunStartedPayload = serde_json::from_value(started[0].clone())?;
    assert_eq!(started_typed.timeout_secs, 120);
    assert_eq!(started_typed.cwd_relative, ".");
    assert!(!started_typed.promoted_async);
    assert!(
        started[0]["handle_id"].is_null(),
        "sync run carries no handle: {}",
        started[0]
    );

    let progress = events_of_kind(&app, &session_id, "shell.run.progress").await?;
    assert!(!progress.is_empty(), "sync run must stream progress");
    let mut saw_stdout_redacted = false;
    let mut saw_stderr = false;
    let mut saw_cr_split_60 = false;
    for payload in &progress {
        let typed: ShellRunProgressPayload = serde_json::from_value(payload.clone())?;
        assert!(
            typed.line.len() <= 512,
            "progress line must be bounded: {typed:?}"
        );
        for needle in [SK_SECRET, "Signature=SIGNATURE", "alice:hunter2"] {
            assert!(
                !typed.line.contains(needle),
                "progress leaked {needle}: {typed:?}"
            );
        }
        match typed.stream.as_str() {
            "stdout" => {
                if typed.line.contains("[REDACTED]") {
                    saw_stdout_redacted = true;
                }
                if typed.line.trim() == "progress-60%" {
                    saw_cr_split_60 = true;
                }
            }
            "stderr" => {
                if typed.line.contains("stderr-tail-line") {
                    saw_stderr = true;
                }
            }
            other => panic!("unexpected progress stream {other:?}: {payload}"),
        }
    }
    assert!(
        saw_stdout_redacted,
        "stdout progress must be redacted: {progress:?}"
    );
    assert!(saw_stderr, "stderr progress missing: {progress:?}");
    assert!(
        saw_cr_split_60,
        "`\\r` progress segment must split into its own line: {progress:?}"
    );

    let finished = events_of_kind(&app, &session_id, "shell.run.finished").await?;
    assert_eq!(
        finished.len(),
        1,
        "sync run must emit one finished event: {finished:?}"
    );
    let finished_typed: ShellRunFinishedPayload = serde_json::from_value(finished[0].clone())?;
    assert_eq!(finished_typed.status, "completed");
    assert_eq!(finished_typed.exit_code, Some(0));
    assert_eq!(finished_typed.wakeup_disposition, "inline");
    assert!(finished_typed.handle_id.is_none());
    assert!(finished_typed.stdout_bytes > 0);

    // No plaintext secret in any ShellRun* event (started preview, progress
    // lines, finished summary) — including those read back from SQLite.
    let all = all_runtime_events(&app, &session_id).await?;
    for (_, kind, payload) in &all {
        if !kind.starts_with("shell.run.") {
            continue;
        }
        for needle in [SK_SECRET, "Signature=SIGNATURE", "alice:hunter2"] {
            assert!(
                !payload.contains(needle),
                "{kind} leaked {needle}: {payload}"
            );
        }
    }
    // Bounded readback matches the unbounded read and parses every shell event.
    let unbounded = app
        .session()
        .list_runtime_events_after(session_id.clone(), 0)
        .await?;
    assert_eq!(unbounded.len(), all.len());
    for kind in [
        "shell.run.started",
        "shell.run.progress",
        "shell.run.finished",
    ] {
        assert!(
            all.iter().any(|(_, event_kind, _)| event_kind == kind),
            "bounded SQLite replay missing {kind}: {all:?}"
        );
    }

    // Sync runs leave no handle and no pending notify_only wakeup.
    assert!(app.list_session_shell_runs(&session_id).await?.is_empty());
    assert!(app
        .drain_shell_wakeups_for_test(&session_id)
        .await?
        .is_empty());
    Ok(())
}

// --- Scenario 2 -----------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_async_shell_promotion_wait_any_offload_and_output_read() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (workspace, profile_dir, db_dir) = temp_layout(&dir);
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&db_dir)?;

    // ~110 KiB payload (> 32 KiB inline budget) with a secret and tail marker.
    let mut payload = format!("prefix-line {SK_SECRET}\n");
    let mut line = 0usize;
    while payload.len() < 110 * 1024 {
        payload.push_str(&format!("bulk-line-{line:05}: {}\n", "abcdefgh".repeat(16)));
        line += 1;
    }
    payload.push_str("tail-marker-line\n");
    std::fs::write(workspace.join("payload.txt"), payload)?;

    let model = RecordingModel::default();
    let app = build_app_with_model(
        &db_dir.join("runtime.sqlite3"),
        &profile_dir,
        &workspace,
        model.clone(),
    )
    .await?;
    let session = app.session().start_session().await?;
    let session_id = session.session_id.clone();
    let workspace_id = app
        .session()
        .get_session(session_id.clone())
        .await?
        .expect("session")
        .workspace_id;
    let ingress = local_ingress();

    // Fast (~2s) and slow (~7s) real subprocesses; both outlive wait_secs = 1.
    let fast_command = if cfg!(windows) {
        "ping -n 3 127.0.0.1 >nul & echo fast-a-marker"
    } else {
        "sleep 2; echo fast-a-marker"
    };
    let slow_command = if cfg!(windows) {
        "ping -n 8 127.0.0.1 >nul & type payload.txt"
    } else {
        "sleep 7; cat payload.txt"
    };

    let fast = run_tool(
        &app,
        &session_id,
        ingress.clone(),
        "native.shell.run",
        json!({ "command": fast_command, "wait_secs": 1 }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(
        fast.error.is_empty(),
        "fast shell promotion failed: {}",
        fast.text()
    );
    let fast_out = fast.output();
    assert_eq!(
        fast_out["contract_kind"], "shell_async_handle/v1",
        "{fast_out}"
    );
    assert_eq!(fast_out["status"], "running", "{fast_out}");
    assert_eq!(fast_out["timeout_secs"], 120, "{fast_out}");
    assert_eq!(fast_out["wait_secs"], 1, "{fast_out}");
    assert_eq!(fast_out["cwd_relative"], ".", "{fast_out}");
    assert_eq!(
        fast_out["content_trust"], "untrusted_external_tool_output",
        "{fast_out}"
    );
    let fast_handle = fast_out["handle_id"]
        .as_str()
        .context("fast handle_id")?
        .to_owned();
    assert!(fast_handle.starts_with("sh_"), "{fast_handle}");
    assert!(fast_out["progress_tail"].is_array(), "{fast_out}");

    let slow = run_tool(
        &app,
        &session_id,
        ingress.clone(),
        "native.shell.run",
        json!({ "command": slow_command, "wait_secs": 1 }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(
        slow.error.is_empty(),
        "slow shell promotion failed: {}",
        slow.text()
    );
    let slow_out = slow.output();
    assert_eq!(
        slow_out["contract_kind"], "shell_async_handle/v1",
        "{slow_out}"
    );
    assert_eq!(slow_out["status"], "running", "{slow_out}");
    let slow_handle = slow_out["handle_id"]
        .as_str()
        .context("slow handle_id")?
        .to_owned();
    assert!(slow_handle.starts_with("sh_"), "{slow_handle}");
    assert_ne!(fast_handle, slow_handle);

    // Batch wait_any wakes as soon as the fast handle completes; the slow one
    // is still running in the returned snapshot.
    let batch = run_tool(
        &app,
        &session_id,
        ingress.clone(),
        "native.shell.poll",
        json!({ "handle_ids": [slow_handle, fast_handle], "wait_secs": 20 }),
        None,
    )
    .await?;
    assert!(
        batch.error.is_empty(),
        "batch poll failed: {}",
        batch.text()
    );
    let batch_out = batch.output();
    assert_eq!(
        batch_out["contract_kind"], "shell_poll_batch/v1",
        "{batch_out}"
    );
    assert_eq!(
        batch_out["content_trust"], "untrusted_external_tool_output",
        "{batch_out}"
    );
    let completed = batch_out["completed"]
        .as_array()
        .context("completed rows")?;
    let running = batch_out["running"].as_array().context("running rows")?;
    assert_eq!(
        completed.len(),
        1,
        "only the fast handle should be done: {batch_out}"
    );
    assert_eq!(
        running.len(),
        1,
        "the slow handle must still be running: {batch_out}"
    );
    let fast_row = &completed[0];
    assert_eq!(fast_row["handle_id"], fast_handle.as_str(), "{batch_out}");
    assert_eq!(fast_row["status"], "completed", "{batch_out}");
    assert_eq!(fast_row["exit_code"], 0, "{batch_out}");
    assert_eq!(fast_row["cwd_relative"], ".", "{batch_out}");
    assert!(
        fast_row["stdout"]
            .as_str()
            .unwrap_or("")
            .contains("fast-a-marker"),
        "{batch_out}"
    );
    assert_eq!(running[0]["handle_id"], slow_handle.as_str(), "{batch_out}");
    assert!(running[0]["progress_tail"].is_array(), "{batch_out}");

    // Back-to-back zero-wait polls: first immediate, second deterministically
    // throttled by the 1000ms cooldown and reporting `throttled: true`.
    let first_zero = run_tool(
        &app,
        &session_id,
        ingress.clone(),
        "native.shell.poll",
        json!({ "handle_id": slow_handle, "wait_secs": 0 }),
        None,
    )
    .await?;
    assert!(first_zero.error.is_empty(), "{}", first_zero.text());
    let first_zero_out = first_zero.output();
    assert_eq!(
        first_zero_out["contract_kind"], "shell_poll/v1",
        "{first_zero_out}"
    );
    assert_eq!(first_zero_out["status"], "running", "{first_zero_out}");
    assert_eq!(first_zero_out["throttled"], false, "{first_zero_out}");
    assert!(
        first_zero_out["progress_tail"].is_array(),
        "{first_zero_out}"
    );

    let throttle_started = Instant::now();
    let second_zero = run_tool(
        &app,
        &session_id,
        ingress.clone(),
        "native.shell.poll",
        json!({ "handle_id": slow_handle, "wait_secs": 0 }),
        None,
    )
    .await?;
    let throttle_elapsed = throttle_started.elapsed();
    assert!(second_zero.error.is_empty(), "{}", second_zero.text());
    let second_zero_out = second_zero.output();
    assert_eq!(
        second_zero_out["contract_kind"], "shell_poll/v1",
        "{second_zero_out}"
    );
    assert_eq!(second_zero_out["status"], "running", "{second_zero_out}");
    assert_eq!(
        second_zero_out["throttled"], true,
        "back-to-back zero-wait poll must report throttled: {second_zero_out}"
    );
    assert!(
        throttle_elapsed >= Duration::from_millis(800),
        "zero-wait throttle must wait the cooldown window, took {throttle_elapsed:?}"
    );

    // Terminal poll waits for the slow handle and reports the offloaded artifact.
    let terminal = run_tool(
        &app,
        &session_id,
        ingress.clone(),
        "native.shell.poll",
        json!({ "handle_id": slow_handle, "wait_secs": 20 }),
        None,
    )
    .await?;
    assert!(terminal.error.is_empty(), "{}", terminal.text());
    let terminal_out = terminal.output();
    assert_eq!(
        terminal_out["contract_kind"], "shell_poll/v1",
        "{terminal_out}"
    );
    assert_eq!(terminal_out["status"], "completed", "{terminal_out}");
    assert_eq!(terminal_out["exit_code"], 0, "{terminal_out}");
    assert_eq!(
        terminal_out["content_trust"], "untrusted_external_tool_output",
        "{terminal_out}"
    );
    let artifact_id = terminal_out["output_artifacts"]["artifact_id"]
        .as_str()
        .with_context(|| format!("offloaded terminal must carry an artifact_id: {terminal_out}"))?
        .to_owned();
    assert!(artifact_id.starts_with("shell_"), "{artifact_id}");
    let terminal_text = serde_json::to_string(&terminal_out)?;
    assert!(
        !terminal_text.contains(SK_SECRET),
        "terminal poll leaked secret: {terminal_out}"
    );
    assert!(
        !terminal_text.contains("Signature=SIGNATURE"),
        "{terminal_out}"
    );

    // On-disk artifact is redacted, then `native.shell.output_read` pages the
    // complete stream back.
    let artifact_path = profile_dir
        .join("runtime-outputs")
        .join(&workspace_id)
        .join(&session_id)
        .join(format!("{artifact_id}.stdout"));
    let artifact_text = String::from_utf8_lossy(&std::fs::read(&artifact_path)?).into_owned();
    assert!(
        artifact_text.len() >= 100 * 1024,
        "artifact too small: {}",
        artifact_text.len()
    );
    assert!(!artifact_text.contains(SK_SECRET));
    assert!(!artifact_text.contains("Signature=SIGNATURE"));
    assert!(artifact_text.contains("[REDACTED]"));
    assert!(artifact_text.contains("tail-marker-line"));

    let mut offset = 0u64;
    let mut reassembled = String::new();
    loop {
        let page = run_tool(
            &app,
            &session_id,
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
        assert!(page.error.is_empty(), "output_read failed: {}", page.text());
        let page_out = page.output();
        assert_eq!(
            page_out["contract_kind"], "program_output_slice/v1",
            "{page_out}"
        );
        assert_eq!(page_out["run_id"], artifact_id.as_str(), "{page_out}");
        assert_eq!(
            page_out["content_trust"], "untrusted_external_tool_output",
            "{page_out}"
        );
        let content = page_out["content"].as_str().unwrap_or_default().to_owned();
        reassembled.push_str(&content);
        if page_out["truncated"].as_bool() == Some(false) {
            break;
        }
        let next = page_out["next_offset_bytes"]
            .as_u64()
            .context("next_offset_bytes")?;
        assert!(next > offset, "paging cursor must advance");
        offset = next;
    }
    assert_eq!(
        reassembled, artifact_text,
        "output_read must reproduce the artifact byte-for-byte"
    );
    assert!(!reassembled.contains(SK_SECRET));
    assert!(!reassembled.contains("Signature=SIGNATURE"));
    assert!(reassembled.contains("prefix-line"));
    assert!(reassembled.contains("[REDACTED]"));
    assert!(reassembled.contains("tail-marker-line"));

    // Notified terminal events for both handles; no secrets in ShellRun* events.
    let slow_finished = wait_for_shell_finished(&app, &session_id, &slow_handle).await?;
    let slow_finished_typed: ShellRunFinishedPayload =
        serde_json::from_value(slow_finished.clone())?;
    assert_eq!(slow_finished_typed.status, "completed");
    assert_eq!(slow_finished_typed.exit_code, Some(0));
    assert_eq!(slow_finished_typed.wakeup_disposition, "notified");
    assert_eq!(
        slow_finished_typed.artifact_id.as_deref(),
        Some(artifact_id.as_str())
    );
    assert!(slow_finished_typed.stdout_bytes >= 100 * 1024);
    let fast_finished = wait_for_shell_finished(&app, &session_id, &fast_handle).await?;
    assert_eq!(fast_finished["status"], "completed", "{fast_finished}");
    assert_eq!(
        fast_finished["wakeup_disposition"], "notified",
        "{fast_finished}"
    );

    for (_, kind, payload) in all_runtime_events(&app, &session_id).await? {
        if !kind.starts_with("shell.run.") {
            continue;
        }
        assert!(
            !payload.contains(SK_SECRET),
            "{kind} leaked secret: {payload}"
        );
        assert!(
            !payload.contains("Signature=SIGNATURE"),
            "{kind} leaked presigned signature: {payload}"
        );
    }

    // Background completion never triggers a paid model turn; the next user
    // message injects the notify_only summary through `boundaries/model.rs`.
    assert!(
        model.requests().is_empty(),
        "background shell completion must not trigger an automatic model turn"
    );
    submit_prompt_boxed(
        &app,
        SubmitPromptInput {
            session_id: session_id.clone(),
            turn_id: None,
            prompt_text: "summarize the background shell results".to_owned(),
            skill_names: vec![],
        },
        ingress.clone(),
    )
    .await?;
    let requests = model.requests();
    assert_eq!(
        requests.len(),
        1,
        "next user message must perform exactly one model call with no automatic charged turn"
    );
    let summary = requests[0]
        .messages
        .iter()
        .find(|message| {
            message.role == ModelMessageRole::System
                && message.content.contains("shell_wakeup_summary/v1")
        })
        .with_context(|| {
            "next user message model context must carry the shell wakeup summary block"
        })?;
    assert!(
        summary.content.contains("untrusted_external_tool_output"),
        "summary must be marked untrusted: {}",
        summary.content
    );
    assert!(
        summary.content.contains(&slow_handle),
        "{}",
        summary.content
    );
    assert!(
        summary.content.contains(&fast_handle),
        "{}",
        summary.content
    );
    assert!(
        summary.content.contains(&artifact_id),
        "{}",
        summary.content
    );
    assert!(
        summary.content.contains("notified") || summary.content.contains("completed"),
        "{}",
        summary.content
    );
    assert!(!summary.content.contains(SK_SECRET), "{}", summary.content);
    assert!(
        !summary.content.contains("Signature=SIGNATURE"),
        "{}",
        summary.content
    );
    assert!(
        app.drain_shell_wakeups_for_test(&session_id)
            .await?
            .is_empty(),
        "notify_only wakeups must be drained after injection"
    );
    Ok(())
}

// --- Scenario 3 -----------------------------------------------------------

async fn approve_with_scope(
    app: &ZenAgentApp,
    request_id: String,
    scope: ApprovalScope,
    ingress: TrustedIngressContext,
) -> Result<String> {
    let approved = respond_approval_boxed(
        app,
        request_id,
        "approve".to_owned(),
        "v0312 shell async e2e scoped approve".to_owned(),
        RespondApprovalOptions {
            requested_scope: Some(scope),
            ..Default::default()
        },
        ingress,
    )
    .await?;
    Ok(approved.task_id)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_async_shell_quota_cross_session_and_extended_timeout_approval() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (workspace, profile_dir, db_dir) = temp_layout(&dir);
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&db_dir)?;
    let app = build_app(&db_dir.join("runtime.sqlite3"), &profile_dir, &workspace).await?;
    let session_a_id = app.session().start_session().await?.session_id;
    let session_b_id = app.session().start_session().await?.session_id;
    let session_c_id = app.session().start_session().await?.session_id;
    let ingress = local_ingress();

    let first_handle = Box::pin(scenario3_fill_quota_and_reject_fifth(
        &app,
        &workspace,
        session_a_id.clone(),
        ingress.clone(),
    ))
    .await?;
    Box::pin(scenario3_cross_session_isolation(
        &app,
        session_a_id.clone(),
        session_b_id.clone(),
        &first_handle,
        ingress.clone(),
    ))
    .await?;
    Box::pin(scenario3_extended_timeout_approval(
        &app,
        session_c_id.clone(),
        ingress.clone(),
    ))
    .await?;

    // Cleanup: shutdown reaps every in-flight background shell.
    app.shutdown_shell_async_runs().await?;
    assert!(app.list_session_shell_runs(&session_a_id).await?.is_empty());
    Ok(())
}

async fn scenario3_fill_quota_and_reject_fifth(
    app: &ZenAgentApp,
    workspace: &Path,
    session_a_id: String,
    ingress: TrustedIngressContext,
) -> Result<String> {
    // Fill the per-session background shell quota (4 active handles).
    let long_command = if cfg!(windows) {
        "ping -n 31 127.0.0.1 >nul"
    } else {
        "sleep 30"
    };
    let mut handles = Vec::new();
    for index in 0..4 {
        let call = run_tool(
            &app,
            &session_a_id,
            ingress.clone(),
            "native.shell.run",
            json!({ "command": long_command, "wait_secs": 0 }),
            Some(ApprovalScope::Once),
        )
        .await?;
        assert!(
            call.error.is_empty(),
            "handle {index} promotion failed: {}",
            call.text()
        );
        let out = call.output();
        assert_eq!(out["contract_kind"], "shell_async_handle/v1", "{out}");
        assert_eq!(out["status"], "running", "{out}");
        let handle_id = out["handle_id"]
            .as_str()
            .with_context(|| format!("handle {index} missing handle_id: {out}"))?
            .to_owned();
        assert!(handle_id.starts_with("sh_"), "{handle_id}");
        handles.push(handle_id);
    }
    let first_handle = handles[0].clone();

    // The 5th concurrent background request fails before any child is spawned.
    let fifth_command = "echo spawned > quota_fifth.txt";
    let fifth = run_tool(
        &app,
        &session_a_id,
        ingress.clone(),
        "native.shell.run",
        json!({ "command": fifth_command, "wait_secs": 0 }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(
        fifth.text().contains("shell.async_limit_exceeded"),
        "5th concurrent background shell must be rejected by quota: {}",
        fifth.text()
    );
    assert!(
        !workspace.join("quota_fifth.txt").exists(),
        "rejected 5th shell must never spawn its child process"
    );
    let started_a = events_of_kind(&app, &session_a_id, "shell.run.started").await?;
    assert_eq!(
        started_a.len(),
        4,
        "rejected 5th request must not start: {started_a:?}"
    );
    assert!(
        started_a.iter().all(|event| !event["command_preview"]
            .as_str()
            .unwrap_or("")
            .contains("quota_fifth")),
        "quota rejection must happen before shell execution starts: {started_a:?}"
    );
    Ok(first_handle)
}

async fn scenario3_cross_session_isolation(
    app: &ZenAgentApp,
    session_a_id: String,
    session_b_id: String,
    first_handle: &str,
    ingress: TrustedIngressContext,
) -> Result<()> {
    // Cross-session poll/cancel must report `shell.handle_not_found` and leave
    // the owning session's handles untouched.
    let cross_poll = run_tool(
        &app,
        &session_b_id,
        ingress.clone(),
        "native.shell.poll",
        json!({ "handle_id": first_handle, "wait_secs": 0 }),
        None,
    )
    .await?;
    assert!(
        cross_poll.text().contains("shell.handle_not_found"),
        "cross-session poll must fail with shell.handle_not_found: {}",
        cross_poll.text()
    );
    let cross_cancel = run_tool(
        &app,
        &session_b_id,
        ingress.clone(),
        "native.shell.cancel",
        json!({ "handle_id": first_handle, "wait_secs": 1 }),
        None,
    )
    .await?;
    assert!(
        cross_cancel.text().contains("shell.handle_not_found"),
        "cross-session cancel must fail with shell.handle_not_found: {}",
        cross_cancel.text()
    );
    let cross_app_cancel = app
        .cancel_session_shell_run(&session_b_id, first_handle, 1)
        .await
        .expect_err("cross-session app cancel must fail");
    assert!(
        cross_app_cancel
            .to_string()
            .contains("shell.handle_not_found"),
        "{cross_app_cancel}"
    );
    assert!(
        app.list_session_shell_runs(&session_b_id).await?.is_empty(),
        "other session must not see the handles"
    );
    let owner_handles = app.list_session_shell_runs(&session_a_id).await?;
    assert_eq!(owner_handles.len(), 4, "owning session keeps its 4 handles");
    assert!(
        owner_handles
            .iter()
            .all(|summary| !summary.completed && summary.status == "running"),
        "cross-session attempts must not disturb live handles: {owner_handles:?}"
    );
    Ok(())
}

async fn scenario3_extended_timeout_approval(
    app: &ZenAgentApp,
    session_c_id: String,
    ingress: TrustedIngressContext,
) -> Result<()> {
    Box::pin(scenario3_approval_card_binding(
        app,
        &session_c_id,
        &ingress,
    ))
    .await?;
    Box::pin(scenario3_readonly_short_timeout(
        app,
        &session_c_id,
        &ingress,
    ))
    .await?;
    Box::pin(scenario3_reuse_default_readonly(
        app,
        &session_c_id,
        &ingress,
    ))
    .await?;
    Box::pin(scenario3_downgraded_180_readonly(
        app,
        &session_c_id,
        &ingress,
    ))
    .await?;
    Ok(())
}

async fn scenario3_approval_card_binding(
    app: &ZenAgentApp,
    session_c_id: &str,
    ingress: &TrustedIngressContext,
) -> Result<()> {
    // --- timeout_secs approval card, argument_shape, digest, and read-only --
    let read_only_command = "git rev-parse --show-toplevel";

    // Baseline: default 120s stays ShellReadOnly with v1/v2 digest compatibility.
    let baseline = run_tool(
        app,
        session_c_id,
        ingress.clone(),
        "native.shell.run",
        json!({ "command": read_only_command }),
        None,
    )
    .await?;
    let baseline_request = baseline
        .pending_approval_request_id
        .clone()
        .expect("default read-only must prompt");
    let baseline_snapshot = approval_snapshot(app, &baseline_request).await?;
    let baseline_sandbox = baseline_snapshot
        .sandbox_approval
        .as_ref()
        .expect("baseline sandbox approval");
    assert_eq!(
        baseline_sandbox.legal_scopes,
        BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session])
    );
    assert_eq!(
        baseline_sandbox.policy_revision,
        SHELL_READ_ONLY_POLICY_REVISION
    );
    let baseline_card = baseline.approval_command.clone().unwrap_or_default();
    assert!(
        !baseline_card.contains("[timeout_secs:"),
        "default timeout must not decorate the card: {baseline_card}"
    );
    assert!(
        baseline_card.contains("classification: read (execpolicy: git_read)"),
        "{baseline_card}"
    );
    let baseline_shape = argument_shape(&baseline_snapshot);
    assert_eq!(baseline_shape["timeout_secs"], 120, "{baseline_shape}");
    assert_eq!(baseline_shape["classification"], "read", "{baseline_shape}");
    assert_eq!(
        baseline_shape["execpolicy_family"], "git_read",
        "{baseline_shape}"
    );
    let baseline_plan_digest = baseline_shape["execution_plan_digest"]
        .as_str()
        .context("baseline execution_plan_digest")?
        .to_owned();
    deny(app, baseline_request, ingress.clone()).await?;

    // timeout_secs = 300: shown on the card and argument_shape, and the bound
    // digest changes; >120s read-only downgrades to OpaqueShell + Once.
    let extended = run_tool(
        app,
        session_c_id,
        ingress.clone(),
        "native.shell.run",
        json!({ "command": read_only_command, "timeout_secs": 300 }),
        None,
    )
    .await?;
    let extended_request = extended
        .pending_approval_request_id
        .clone()
        .expect("timeout_secs=300 must prompt");
    let extended_snapshot = approval_snapshot(app, &extended_request).await?;
    let extended_sandbox = extended_snapshot
        .sandbox_approval
        .as_ref()
        .expect("extended sandbox approval");
    assert_eq!(
        extended_sandbox.legal_scopes,
        BTreeSet::from([ApprovalScope::Once]),
        "extended timeout must be Once-only"
    );
    assert_eq!(
        extended_sandbox.policy_revision,
        OPAQUE_SHELL_POLICY_REVISION
    );
    assert_ne!(
        extended_snapshot.classification.as_deref(),
        Some("read"),
        "extended timeout must not be classified read"
    );
    let extended_card = extended.approval_command.clone().unwrap_or_default();
    assert!(
        extended_card.contains("[timeout_secs: 300]"),
        "card must surface timeout_secs: {extended_card}"
    );
    assert!(
        !extended_card.contains("classification: read"),
        "{extended_card}"
    );
    let extended_shape = argument_shape(&extended_snapshot);
    assert_eq!(extended_shape["timeout_secs"], 300, "{extended_shape}");
    assert_ne!(extended_shape["classification"], "read", "{extended_shape}");
    assert!(
        extended_shape.get("execpolicy_family").is_none(),
        "{extended_shape}"
    );
    assert_ne!(
        extended_shape["execution_plan_digest"],
        baseline_plan_digest.as_str(),
        "timeout_secs change must change the bound plan digest: {extended_shape}"
    );
    deny(app, extended_request, ingress.clone()).await?;
    Ok(())
}

async fn scenario3_readonly_short_timeout(
    app: &ZenAgentApp,
    session_c_id: &str,
    ingress: &TrustedIngressContext,
) -> Result<()> {
    let read_only_command = "git rev-parse --show-toplevel";
    // ShellReadOnly with timeout_secs = 30 keeps read-only classification and a
    // session scope whose ceiling stays at 120s, so a later default request
    // still reuses the grant.
    let short = run_tool(
        app,
        session_c_id,
        ingress.clone(),
        "native.shell.run",
        json!({ "command": read_only_command, "timeout_secs": 30 }),
        None,
    )
    .await?;
    let short_request = short
        .pending_approval_request_id
        .clone()
        .expect("30s read-only must prompt");
    let short_snapshot = approval_snapshot(app, &short_request).await?;
    let short_sandbox = short_snapshot
        .sandbox_approval
        .as_ref()
        .expect("short sandbox approval");
    assert_eq!(
        short_sandbox.legal_scopes,
        BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session]),
        "30s keeps read-only selectable scopes"
    );
    assert_eq!(
        short_sandbox.policy_revision,
        SHELL_READ_ONLY_POLICY_REVISION
    );
    assert_eq!(short_snapshot.classification.as_deref(), Some("read"));
    let short_card = short.approval_command.clone().unwrap_or_default();
    assert!(short_card.contains("[timeout_secs: 30]"), "{short_card}");
    assert!(
        short_card.contains("classification: read (execpolicy: git_read)"),
        "{short_card}"
    );
    let short_shape = argument_shape(&short_snapshot);
    assert_eq!(short_shape["timeout_secs"], 30, "{short_shape}");
    assert_eq!(short_shape["classification"], "read", "{short_shape}");
    assert_eq!(
        short_shape["execpolicy_family"], "git_read",
        "{short_shape}"
    );
    let short_task_id =
        approve_with_scope(app, short_request, ApprovalScope::Session, ingress.clone()).await?;
    let short_out = latest_tool_output(app, session_c_id, Some(&short_task_id), "native.shell.run")
        .await?
        .expect("30s read-only shell output");
    assert_eq!(short_out["timeout_secs"], 30, "{short_out}");
    assert_eq!(short_out["execpolicy_family"], "git_read", "{short_out}");
    assert_eq!(
        short_out["content_trust"], "untrusted_external_tool_output",
        "{short_out}"
    );
    Ok(())
}

async fn scenario3_reuse_default_readonly(
    app: &ZenAgentApp,
    session_c_id: &str,
    ingress: &TrustedIngressContext,
) -> Result<()> {
    let read_only_command = "git rev-parse --show-toplevel";
    // The subsequent default (120s) request reuses the session grant without a
    // new prompt: the 30s request did not lock the session ceiling to 30s.
    let reuse = run_tool(
        app,
        session_c_id,
        ingress.clone(),
        "native.shell.run",
        json!({ "command": read_only_command }),
        None,
    )
    .await?;
    assert!(
        reuse.pending_approval_request_id.is_none(),
        "30s session grant must not lock out the default 120s reuse: {}",
        reuse.text()
    );
    assert!(
        reuse.error.is_empty(),
        "default reuse failed: {}",
        reuse.text()
    );
    let reuse_out = reuse.output();
    assert_eq!(reuse_out["timeout_secs"], 120, "{reuse_out}");
    assert_eq!(reuse_out["execpolicy_family"], "git_read", "{reuse_out}");
    assert_eq!(
        reuse_out["content_trust"], "untrusted_external_tool_output",
        "{reuse_out}"
    );
    Ok(())
}

async fn scenario3_downgraded_180_readonly(
    app: &ZenAgentApp,
    session_c_id: &str,
    ingress: &TrustedIngressContext,
) -> Result<()> {
    let read_only_command = "git rev-parse --show-toplevel";
    // ShellReadOnly with timeout_secs = 180 downgrades to OpaqueShell + Once
    // even though a session read-only grant exists: it must prompt again, stay
    // Once-only, and run without read-only classification (preserving the
    // duplicate-skip/repeat guard path).
    let downgraded = run_tool(
        app,
        session_c_id,
        ingress.clone(),
        "native.shell.run",
        json!({ "command": read_only_command, "timeout_secs": 180 }),
        None,
    )
    .await?;
    let downgraded_request = downgraded
        .pending_approval_request_id
        .clone()
        .expect("timeout_secs=180 read-only must prompt even with a session read grant");
    let downgraded_snapshot = approval_snapshot(app, &downgraded_request).await?;
    let downgraded_sandbox = downgraded_snapshot
        .sandbox_approval
        .as_ref()
        .expect("downgraded sandbox approval");
    assert_eq!(
        downgraded_sandbox.legal_scopes,
        BTreeSet::from([ApprovalScope::Once]),
        "read-only >120s downgrades to Once-only opaque shell"
    );
    assert_eq!(
        downgraded_sandbox.policy_revision,
        OPAQUE_SHELL_POLICY_REVISION
    );
    assert_ne!(
        downgraded_snapshot.classification.as_deref(),
        Some("read"),
        "180s read-only must not stay classified read"
    );
    let downgraded_card = downgraded.approval_command.clone().unwrap_or_default();
    assert!(
        downgraded_card.contains("[timeout_secs: 180]"),
        "{downgraded_card}"
    );
    assert!(
        !downgraded_card.contains("classification: read"),
        "{downgraded_card}"
    );
    let downgraded_shape = argument_shape(&downgraded_snapshot);
    assert_eq!(downgraded_shape["timeout_secs"], 180, "{downgraded_shape}");
    assert_ne!(
        downgraded_shape["classification"], "read",
        "{downgraded_shape}"
    );
    assert!(
        downgraded_shape.get("execpolicy_family").is_none(),
        "{downgraded_shape}"
    );
    let downgraded_task_id = approve_with_scope(
        app,
        downgraded_request,
        ApprovalScope::Once,
        ingress.clone(),
    )
    .await?;
    let downgraded_out = latest_tool_output(
        app,
        session_c_id,
        Some(&downgraded_task_id),
        "native.shell.run",
    )
    .await?
    .expect("180s downgraded shell output");
    assert_eq!(downgraded_out["timeout_secs"], 180, "{downgraded_out}");
    assert!(downgraded_out["exit_code"].is_number(), "{downgraded_out}");
    assert!(
        downgraded_out.get("execpolicy_family").is_none(),
        "downgraded 180s run must not carry a read-only family: {downgraded_out}"
    );
    assert_eq!(
        downgraded_out["content_trust"], "untrusted_external_tool_output",
        "{downgraded_out}"
    );
    let started_c = events_of_kind(app, session_c_id, "shell.run.started").await?;
    let started_180 = started_c
        .iter()
        .find(|event| event["timeout_secs"].as_u64() == Some(180))
        .context("missing shell.run.started for the 180s run")?;
    assert_ne!(
        started_180["classification"], "read",
        "180s run must not be treated as locally read-only: {started_180}"
    );
    Ok(())
}

// --- Scenario 4 -----------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_async_shell_cooperative_cancel_interrupt_session_and_shutdown() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (workspace, profile_dir, db_dir) = temp_layout(&dir);
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&db_dir)?;
    let app = build_app(&db_dir.join("runtime.sqlite3"), &profile_dir, &workspace).await?;
    let session_id = app.session().start_session().await?.session_id;
    let ingress = local_ingress();

    Box::pin(scenario4_native_cancel(&app, &session_id, &ingress)).await?;
    Box::pin(scenario4_interrupt_session(&app, &session_id, &ingress)).await?;
    Box::pin(scenario4_shutdown_drains_background_runs(&app)).await?;
    Ok(())
}

async fn scenario4_native_cancel(
    app: &ZenAgentApp,
    session_id: &str,
    ingress: &TrustedIngressContext,
) -> Result<()> {
    let long_command = if cfg!(windows) {
        "echo line-before-cancel & ping -n 31 127.0.0.1 >nul"
    } else {
        "echo line-before-cancel; sleep 30"
    };
    let started = run_tool(
        app,
        session_id,
        ingress.clone(),
        "native.shell.run",
        json!({ "command": long_command, "wait_secs": 0 }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(
        started.error.is_empty(),
        "long shell failed to start: {}",
        started.text()
    );
    let started_out = started.output();
    assert_eq!(
        started_out["contract_kind"], "shell_async_handle/v1",
        "{started_out}"
    );
    let handle_id = started_out["handle_id"]
        .as_str()
        .context("handle_id")?
        .to_owned();
    wait_for_shell_progress_line(app, session_id, &handle_id, "line-before-cancel").await?;

    // `native.shell.cancel` cooperatively interrupts and waits for the terminal
    // state without a second approval prompt.
    let cancelled = run_tool(
        app,
        session_id,
        ingress.clone(),
        "native.shell.cancel",
        json!({ "handle_id": handle_id, "wait_secs": 8 }),
        None,
    )
    .await?;
    assert!(
        cancelled.error.is_empty(),
        "native.shell.cancel failed: {}",
        cancelled.text()
    );
    let cancelled_text = cancelled.text();
    assert!(
        !cancelled_text
            .to_ascii_lowercase()
            .contains("startambiguous"),
        "cancel must never report StartAmbiguous: {cancelled_text}"
    );
    let cancelled_out = cancelled.output();
    assert_eq!(
        cancelled_out["contract_kind"], "shell_cancel/v1",
        "{cancelled_out}"
    );
    assert_eq!(
        cancelled_out["status"], "interrupted",
        "cooperative cancel must return interrupted: {cancelled_out}"
    );
    assert_eq!(
        cancelled_out["handle_id"],
        handle_id.as_str(),
        "{cancelled_out}"
    );
    assert_eq!(
        cancelled_out["content_trust"], "untrusted_external_tool_output",
        "{cancelled_out}"
    );

    // The retained tombstone keeps the output captured before the interrupt.
    let polled = run_tool(
        app,
        session_id,
        ingress.clone(),
        "native.shell.poll",
        json!({ "handle_id": handle_id, "wait_secs": 1 }),
        None,
    )
    .await?;
    assert!(
        polled.error.is_empty(),
        "native.shell.poll failed: {}",
        polled.text()
    );
    let polled_text = polled.text();
    assert!(
        !polled_text.to_ascii_lowercase().contains("startambiguous"),
        "poll must never report StartAmbiguous: {polled_text}"
    );
    let polled_out = polled.output();
    assert_eq!(polled_out["contract_kind"], "shell_poll/v1", "{polled_out}");
    assert_eq!(polled_out["status"], "interrupted", "{polled_out}");
    assert!(
        polled_out["stdout"]
            .as_str()
            .unwrap_or("")
            .contains("line-before-cancel"),
        "interrupted shell must preserve captured stdout: {polled_out}"
    );

    let finished = wait_for_shell_finished(app, session_id, &handle_id).await?;
    let finished_typed: ShellRunFinishedPayload = serde_json::from_value(finished.clone())?;
    assert_eq!(finished_typed.status, "interrupted", "{finished}");
    assert_eq!(
        finished_typed.handle_id.as_deref(),
        Some(handle_id.as_str())
    );
    assert_eq!(finished_typed.wakeup_disposition, "notified", "{finished}");
    assert!(
        finished_typed.stdout_bytes > 0,
        "interrupted run must keep captured output: {finished}"
    );
    let listed = app.list_session_shell_runs(session_id).await?;
    let summary = listed
        .iter()
        .find(|summary| summary.handle_id == handle_id)
        .context("cancelled handle missing from listing")?;
    assert!(summary.completed, "{summary:?}");
    assert_eq!(summary.status, "interrupted", "{summary:?}");
    for (_, kind, payload) in all_runtime_events(app, session_id).await? {
        assert!(!payload.contains("StartAmbiguous"), "{kind}: {payload}");
        assert!(!payload.contains("start_ambiguous"), "{kind}: {payload}");
    }
    Ok(())
}

async fn scenario4_interrupt_session(
    app: &ZenAgentApp,
    session_id: &str,
    ingress: &TrustedIngressContext,
) -> Result<()> {
    let long_command = if cfg!(windows) {
        "echo interrupt-session-line & ping -n 31 127.0.0.1 >nul"
    } else {
        "echo interrupt-session-line; sleep 30"
    };
    let started = run_tool(
        app,
        session_id,
        ingress.clone(),
        "native.shell.run",
        json!({ "command": long_command, "wait_secs": 0 }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(
        started.error.is_empty(),
        "long shell failed to start: {}",
        started.text()
    );
    let started_out = started.output();
    assert_eq!(
        started_out["contract_kind"], "shell_async_handle/v1",
        "{started_out}"
    );
    let handle_id = started_out["handle_id"]
        .as_str()
        .context("handle_id")?
        .to_owned();
    wait_for_shell_progress_line(app, session_id, &handle_id, "interrupt-session-line").await?;

    // Interrupting the session drains and cooperatively interrupts every live
    // handle owned by that session.
    app.session()
        .interrupt_session(session_id.to_owned())
        .await?;

    let finished = wait_for_shell_finished(app, session_id, &handle_id).await?;
    let finished_typed: ShellRunFinishedPayload = serde_json::from_value(finished.clone())?;
    assert_eq!(
        finished_typed.status, "interrupted",
        "interrupt_session must cooperatively interrupt the child: {finished}"
    );
    assert_eq!(
        finished_typed.handle_id.as_deref(),
        Some(handle_id.as_str())
    );
    assert_eq!(
        finished_typed.wakeup_disposition, "inline",
        "drained handle must not enqueue a notify_only wakeup: {finished}"
    );
    assert!(
        finished_typed.stdout_bytes > 0,
        "interrupt_session must preserve the output captured before the interrupt: {finished}"
    );
    assert!(
        app.list_session_shell_runs(session_id).await?.is_empty(),
        "interrupt_session must drain live handles and tombstones"
    );
    for (_, kind, payload) in all_runtime_events(app, session_id).await? {
        assert!(!payload.contains("StartAmbiguous"), "{kind}: {payload}");
        assert!(!payload.contains("start_ambiguous"), "{kind}: {payload}");
    }
    Ok(())
}

async fn scenario4_shutdown_drains_background_runs(app: &ZenAgentApp) -> Result<()> {
    // Fresh session: the previous one was interrupted.
    let session_id = app.session().start_session().await?.session_id;
    let ingress = local_ingress();
    let long_command = if cfg!(windows) {
        "echo shutdown-line & ping -n 31 127.0.0.1 >nul"
    } else {
        "echo shutdown-line; sleep 30"
    };
    let started = run_tool(
        app,
        &session_id,
        ingress.clone(),
        "native.shell.run",
        json!({ "command": long_command, "wait_secs": 0 }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(
        started.error.is_empty(),
        "long shell failed to start: {}",
        started.text()
    );
    let started_out = started.output();
    assert_eq!(
        started_out["contract_kind"], "shell_async_handle/v1",
        "{started_out}"
    );
    let handle_id = started_out["handle_id"]
        .as_str()
        .context("handle_id")?
        .to_owned();
    wait_for_shell_progress_line(app, &session_id, &handle_id, "shutdown-line").await?;

    // Service shutdown reaps every in-flight background shell; failure to
    // terminate within the drain grace surfaces as an error.
    app.shutdown_shell_async_runs().await?;

    let finished = wait_for_shell_finished(app, &session_id, &handle_id).await?;
    let finished_typed: ShellRunFinishedPayload = serde_json::from_value(finished.clone())?;
    assert_eq!(
        finished_typed.status, "interrupted",
        "shutdown must cooperatively interrupt the child: {finished}"
    );
    assert_eq!(
        finished_typed.handle_id.as_deref(),
        Some(handle_id.as_str())
    );
    assert!(
        finished_typed.stdout_bytes > 0,
        "shutdown must preserve the output captured before the interrupt: {finished}"
    );
    assert!(
        app.list_session_shell_runs(&session_id).await?.is_empty(),
        "shutdown must drain every live handle"
    );
    for (_, kind, payload) in all_runtime_events(app, &session_id).await? {
        assert!(!payload.contains("StartAmbiguous"), "{kind}: {payload}");
        assert!(!payload.contains("start_ambiguous"), "{kind}: {payload}");
    }
    Ok(())
}
