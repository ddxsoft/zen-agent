//! v0.31.2 Task 6: `native.shell.run` sync/async dual-path, `ShellRun*`
//! runtime events, `wait_secs` promotion, redacted offload, and notify-only
//! model-boundary injection.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{ensure, Result};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{
    migrate_approval_authority_v0200, LocalProgramOutputArtifactStore, NativeAndLegacyToolExecutor,
    NativeLocalOutputBroker, NativeLocalSandboxConfig, NativeLocalSandboxRuntime,
    ProgramExecutionObserverHub, SqliteApprovalAuthorityStore, SqliteRuntimeStateStore,
    StaticExtensionCatalog, StaticToolRegistry, StubChatModel,
};
use zen_agent_domain::{
    ApprovalScope, ApprovalTtlPolicy, BackendGeneration, BackendHealth, ExecPolicy,
    PersonalBudgetLimit, SessionId, SessionLifecycleState, SessionRecord,
    TaskId, TaskLifecycleState, TaskRecord, UserId,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ApprovalDecision, DecideScopedApprovalCommand,
    ProgramOutputArtifactPort, SessionStorePort, TaskStorePort,
};

use crate::memory::workflow::retrieval::CapturedMessagesPort;
use crate::app::scoped_approval_handoff::{ScopedApprovalAdmission, ScopedApprovalHandoff};
use crate::app::services::tool::ToolService;
use crate::task::workflow::tool_calls::ParsedToolPrompt;

struct ShellContinuationFixture {
    _dir: tempfile::TempDir,
    store: SqliteRuntimeStateStore,
    authority: Arc<SqliteApprovalAuthorityStore>,
    ttl: ApprovalTtlPolicy,
    arch: crate::app::composition::RuntimeArchitecture,
    service: ToolService,
    session: SessionRecord,
}

async fn build_shell_continuation_fixture() -> Result<ShellContinuationFixture> {
    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&db_dir)?;
    let artifacts = Arc::new(LocalProgramOutputArtifactStore::new(profile_dir.clone())?);
    let db_url = format!(
        "sqlite://{}",
        db_dir.join("runtime.sqlite3").to_string_lossy().replace('\\', "/")
    );
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let ttl = ApprovalTtlPolicy::new(600, 3600, 3600)?;
    let authority_db = db_dir.join("authority.sqlite3");
    let _ = migrate_approval_authority_v0200(&authority_db).await?;
    let authority = Arc::new(
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&authority_db, ttl.clone()).await?,
    );
    let authority_port: Arc<dyn zen_agent_ports::ApprovalAuthorityStorePort> = authority.clone();
    let observer_hub = Arc::new(ProgramExecutionObserverHub::new());
    let native_runtime = Arc::new(
        NativeLocalSandboxRuntime::new(
            NativeLocalSandboxConfig::for_current_host(),
            BackendGeneration::new(1)?,
        )?
        .with_program_observer_hub(observer_hub.clone()),
    );
    let bridge = crate::app::sandbox_process_bootstrap::install_recovered_bridge(
        authority_port,
        native_runtime,
        Arc::new(NativeLocalOutputBroker),
    )
    .await?;
    match bridge.backend_health().await {
        BackendHealth::Ready(_attestation) => {}
        BackendHealth::Unavailable(reason) => anyhow::bail!("sandbox unavailable: {reason}"),
    }
    let handoff = Arc::new(ScopedApprovalHandoff::new(authority.clone(), ttl.clone()));
    let output_artifacts: Option<Arc<dyn ProgramOutputArtifactPort>> = Some(artifacts);
    let arch = crate::app::runtime_builder::build_sqlite_runtime_architecture_with_tooling(
        store.clone(),
        workspace.clone(),
        StaticToolRegistry::for_v0_17_m2_with_skill_discovery(true),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        StubChatModel::default(),
        StaticExtensionCatalog::for_p5_m1(),
        PersonalBudgetLimit::unlimited_session(),
        crate::app::composition::RuntimeOptions {
            sandbox_process_bridge: Some(bridge),
            scoped_approval_handoff: Some(handoff.clone()),
            program_observer_hub: observer_hub.clone(),
            program_output_artifacts: output_artifacts,
            execpolicy: Some(Arc::new(ExecPolicy::builtin())),
            ..crate::app::composition::RuntimeOptions::default()
        },
    )
    .await?;
    let service = arch.tool_service().clone();
    let now = OffsetDateTime::now_utc();
    let session = store
        .create_session(SessionRecord {
            owner_id: UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "ws-shell-async".to_owned(),
            authorization_root: workspace.clone(),
            working_directory: workspace.clone(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    Ok(ShellContinuationFixture {
        _dir: dir,
        store,
        authority,
        ttl,
        arch,
        service,
        session,
    })
}

fn tool_prompt(input_json: &str, call_id: &str) -> ParsedToolPrompt {
    ParsedToolPrompt {
        requested_tool_name: "native.shell.run".to_owned(),
        input_json: input_json.to_owned(),
        provider_tool_call_id: Some(call_id.to_owned()),
    }
}

async fn new_task(fixture: &ShellContinuationFixture) -> Result<TaskRecord> {
    let now = OffsetDateTime::now_utc();
    Ok(fixture
        .store
        .create_task(TaskRecord {
            task_id: TaskId(Uuid::new_v4()),
            session_id: fixture.session.session_id.clone(),
            turn_id: Uuid::new_v4().to_string(),
            workspace_id: fixture.session.workspace_id.clone(),
            input_text: "shell".to_owned(),
            lifecycle_state: TaskLifecycleState::Executing,
            created_at: now,
            updated_at: now,
        })
        .await?)
}

async fn shell_spec(fixture: &ShellContinuationFixture) -> Result<zen_agent_domain::ToolSpec> {
    Ok(fixture
        .service
        .resolve_registered_tool(&fixture.session, "native.shell.run", None)
        .await?
        .expect("native.shell.run registration"))
}

async fn admit_shell(
    fixture: &ShellContinuationFixture,
    task: &TaskRecord,
    input_json: &str,
    call_id: &str,
) -> Result<String> {
    let (admission, _display) = fixture
        .service
        .admit_opaque_shell(
            &fixture.session,
            task,
            &tool_prompt(input_json, call_id),
            "tool_prompt",
            "WORKSPACE_SHELL",
            1,
        )
        .await?;
    match admission {
        ScopedApprovalAdmission::Waiting(snapshot) => Ok(snapshot.request_id),
        _ => panic!("expected pending shell approval for {input_json}"),
    }
}

async fn approve_shell_once(
    fixture: &ShellContinuationFixture,
    request_id: &str,
) -> Result<()> {
    let record = fixture
        .authority
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(request_id)?)
        .await?
        .expect("scoped request");
    fixture
        .authority
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: record.request_id.clone(),
            expected_updated_at: record.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Once,
            actor: "owner".to_owned(),
            note: "approve for v0312 shell async test".to_owned(),
            ttl_policy: fixture.ttl.clone(),
            now: OffsetDateTime::now_utc(),
        })
        .await?;
    Ok(())
}

async fn runtime_events(
    fixture: &ShellContinuationFixture,
) -> Result<Vec<crate::session::snapshot::RuntimeEventDeltaSnapshot>> {
    fixture
        .arch
        .session_service()
        .list_runtime_events_after(fixture.session.session_id.0.to_string(), 0)
        .await
}

fn parse_shell_events(events: &[crate::session::snapshot::RuntimeEventDeltaSnapshot], kind: &str) -> Result<Vec<Value>> {
    events
        .iter()
        .filter(|event| event.event_kind == kind)
        .map(|event| Ok(serde_json::from_str(&event.payload_json)?))
        .collect()
}

#[tokio::test]
async fn shell_sync_run_emits_started_progress_and_finished_events_without_creating_handle() -> Result<()> {
    let fixture = build_shell_continuation_fixture().await?;
    let task = new_task(&fixture).await?;
    let command = if cfg!(windows) {
        "echo out-line & echo err-line 1>&2"
    } else {
        "printf 'out-line\\n'; printf 'err-line\\n' >&2"
    };
    let input_json = serde_json::json!({ "command": command }).to_string();
    let request_id = admit_shell(&fixture, &task, &input_json, "call-sync").await?;
    approve_shell_once(&fixture, &request_id).await?;
    let spec = shell_spec(&fixture).await?;
    let continuation = fixture.service.resume_registered_for_test(&request_id).await?;
    let (result, candidate) = fixture
        .service
        .execute_scoped_process_continuation_for_test(&spec, continuation, None)
        .await?;
    ensure!(candidate.is_none(), "shell continuation has no output candidate");
    let output: Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["exit_code"], 0, "{output}");
    assert_eq!(output["content_trust"], "untrusted_external_tool_output");
    assert!(!output["contract_kind"]
        .as_str()
        .is_some_and(|kind| kind == "shell_async_handle/v1"));

    let events = runtime_events(&fixture).await?;
    let started = parse_shell_events(&events, "shell.run.started")?;
    assert_eq!(started.len(), 1, "sync run must emit one started event: {events:?}");
    assert!(started[0]["handle_id"].is_null(), "sync run must not carry a handle: {}", started[0]);
    assert_eq!(started[0]["promoted_async"], false, "{}", started[0]);
    assert_eq!(started[0]["timeout_secs"], 120, "{}", started[0]);
    assert_eq!(started[0]["cwd_relative"], ".", "{}", started[0]);
    assert!(
        matches!(
            started[0]["classification"].as_str(),
            Some("read" | "write" | "opaque")
        ),
        "classification must use the pinned vocabulary: {}",
        started[0]
    );
    assert!(
        started[0]["command_preview"]
            .as_str()
            .unwrap_or("")
            .contains("out-line"),
        "{}",
        started[0]
    );

    let progress = parse_shell_events(&events, "shell.run.progress")?;
    assert!(
        progress.iter().any(|event| {
            event["stream"] == "stdout"
                && event["line"].as_str().unwrap_or("").contains("out-line")
        }),
        "stdout progress event missing: {progress:?}"
    );
    assert!(
        progress.iter().any(|event| {
            event["stream"] == "stderr"
                && event["line"].as_str().unwrap_or("").contains("err-line")
        }),
        "stderr progress event missing: {progress:?}"
    );

    let finished = parse_shell_events(&events, "shell.run.finished")?;
    assert_eq!(finished.len(), 1, "sync run must emit one finished event: {events:?}");
    assert_eq!(finished[0]["wakeup_disposition"], "inline", "{}", finished[0]);
    assert!(finished[0]["handle_id"].is_null(), "{}", finished[0]);
    assert_eq!(finished[0]["status"], "completed", "{}", finished[0]);
    assert_eq!(finished[0]["exit_code"], 0, "{}", finished[0]);

    let manager = fixture.service.shell_async_manager_for_test();
    let workspace_id = fixture.session.workspace_id.clone();
    let session_id = fixture.session.session_id.0.to_string();
    assert!(
        manager.list_session_handles(&workspace_id, &session_id).is_empty(),
        "sync path must not leave a handle"
    );
    assert_eq!(manager.active_handle_count(&workspace_id, &session_id), 0);
    assert!(manager
        .drain_pending_wakeups(&workspace_id, &session_id)
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn shell_async_run_completing_within_wait_secs_returns_inline_without_handle() -> Result<()> {
    let fixture = build_shell_continuation_fixture().await?;
    let task = new_task(&fixture).await?;
    let input_json = serde_json::json!({ "command": "echo instant", "wait_secs": 10 }).to_string();
    let request_id = admit_shell(&fixture, &task, &input_json, "call-inline").await?;
    approve_shell_once(&fixture, &request_id).await?;
    let spec = shell_spec(&fixture).await?;
    let continuation = fixture.service.resume_registered_for_test(&request_id).await?;
    let (result, candidate) = fixture
        .service
        .execute_scoped_process_continuation_for_test(&spec, continuation, None)
        .await?;
    ensure!(candidate.is_none(), "shell continuation has no output candidate");
    let output: Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["exit_code"], 0, "{output}");
    assert_eq!(output["content_trust"], "untrusted_external_tool_output");
    assert!(
        !output["contract_kind"]
            .as_str()
            .is_some_and(|kind| kind == "shell_async_handle/v1"),
        "instant run completing inside wait_secs must return inline: {output}"
    );
    assert!(output["stdout"].as_str().unwrap_or("").contains("instant"), "{output}");

    let manager = fixture.service.shell_async_manager_for_test();
    let workspace_id = fixture.session.workspace_id.clone();
    let session_id = fixture.session.session_id.0.to_string();
    assert!(
        manager.list_session_handles(&workspace_id, &session_id).is_empty(),
        "inline completion must release the reservation and leave no handle"
    );
    assert_eq!(manager.active_handle_count(&workspace_id, &session_id), 0);
    assert_eq!(manager.completed_handle_count(&workspace_id, &session_id), 0);
    assert!(manager
        .drain_pending_wakeups(&workspace_id, &session_id)
        .is_empty());

    let events = runtime_events(&fixture).await?;
    let finished = parse_shell_events(&events, "shell.run.finished")?;
    assert_eq!(finished.len(), 1, "{events:?}");
    assert_eq!(finished[0]["wakeup_disposition"], "inline", "{}", finished[0]);
    let started = parse_shell_events(&events, "shell.run.started")?;
    assert_eq!(started.len(), 1, "{events:?}");
    assert!(started[0]["handle_id"]
        .as_str()
        .is_some_and(|id| id.starts_with("sh_")), "{}", started[0]);
    assert_eq!(
        finished[0]["handle_id"], started[0]["handle_id"],
        "inline async-capable run must echo started handle_id: {} vs {}",
        finished[0], started[0]
    );
    let progress = parse_shell_events(&events, "shell.run.progress")?;
    assert!(
        !progress.is_empty(),
        "inline async-capable run must stream progress: {events:?}"
    );
    for event in &progress {
        assert_eq!(
            event["handle_id"], started[0]["handle_id"],
            "progress must carry the deterministic handle_id from the first line even without promotion: {event}"
        );
    }
    assert!(
        matches!(
            started[0]["classification"].as_str(),
            Some("read" | "write" | "opaque")
        ),
        "classification must use the pinned vocabulary: {}",
        started[0]
    );
    Ok(())
}

#[tokio::test]
async fn shell_async_pre_spawn_cancel_never_promotes_and_settles_inline_interrupted() -> Result<()> {
    use crate::session::cancellation::{TurnCancellationRegistry, TurnKey};

    let fixture = build_shell_continuation_fixture().await?;
    let task = new_task(&fixture).await?;
    let input_json = serde_json::json!({ "command": "echo never-runs", "wait_secs": 0 }).to_string();
    let request_id = admit_shell(&fixture, &task, &input_json, "call-pre-spawn").await?;
    approve_shell_once(&fixture, &request_id).await?;
    let spec = shell_spec(&fixture).await?;
    let continuation = fixture.service.resume_registered_for_test(&request_id).await?;

    let registry = TurnCancellationRegistry::new(4);
    let context = registry.register(
        TurnKey {
            session_id: fixture.session.session_id.0.to_string(),
            turn_id: "turn-shell-pre-spawn".to_owned(),
        },
        task.task_id.0.to_string(),
    )?;
    context.cancellation_token().cancel();

    // Deterministic under any scheduler: whether the cancelled task finishes
    // before or after the foreground arbitration, the turn is cancelled so no
    // handle is ever promoted and the run settles inline as cancelled.
    let error = fixture
        .service
        .execute_scoped_process_continuation_for_test(&spec, continuation, Some(&context))
        .await
        .expect_err("pre-spawn cancelled turn must not return a background handle");
    assert!(
        error.to_string().contains("execution.cancelled"),
        "unexpected error: {error:#}"
    );

    let manager = fixture.service.shell_async_manager_for_test();
    let workspace_id = fixture.session.workspace_id.clone();
    let session_id = fixture.session.session_id.0.to_string();
    assert!(
        manager.list_session_handles(&workspace_id, &session_id).is_empty(),
        "pre-spawn cancel must not register a handle or tombstone"
    );
    assert_eq!(manager.active_handle_count(&workspace_id, &session_id), 0);
    assert_eq!(manager.completed_handle_count(&workspace_id, &session_id), 0);
    assert!(manager
        .drain_pending_wakeups(&workspace_id, &session_id)
        .is_empty());

    let events = runtime_events(&fixture).await?;
    let started = parse_shell_events(&events, "shell.run.started")?;
    let finished = parse_shell_events(&events, "shell.run.finished")?;
    assert_eq!(finished.len(), 1, "pre-spawn cancel must emit one finished event: {events:?}");
    assert_eq!(finished[0]["status"], "interrupted", "{}", finished[0]);
    assert_eq!(finished[0]["wakeup_disposition"], "inline", "{}", finished[0]);
    assert_eq!(finished[0]["exit_code"].is_null(), true, "{}", finished[0]);
    assert!(finished[0]["handle_id"]
        .as_str()
        .is_some_and(|id| id.starts_with("sh_")), "{}", finished[0]);
    assert_eq!(
        finished[0]["handle_id"], started[0]["handle_id"],
        "finished must echo started handle_id: {} vs {}",
        finished[0], started[0]
    );
    Ok(())
}

#[tokio::test]
async fn shell_sync_run_derives_timeout_cwd_and_classification_from_plan() -> Result<()> {
    use crate::app::services::tool::container_dispatcher::process::{
        lock_shell_test_run_hook, set_shell_test_run_hook,
    };

    let _hook_guard = lock_shell_test_run_hook().await;
    set_shell_test_run_hook(None);
    let fixture = build_shell_continuation_fixture().await?;
    std::fs::create_dir_all(fixture._dir.path().join("workspace").join("sub"))?;
    let task = new_task(&fixture).await?;
    let input_json = serde_json::json!({
        "command": "echo plan-values",
        "cwd_relative": "sub",
        "timeout_secs": 45,
    })
    .to_string();
    let request_id = admit_shell(&fixture, &task, &input_json, "call-plan-values").await?;
    approve_shell_once(&fixture, &request_id).await?;
    let spec = shell_spec(&fixture).await?;
    let continuation = fixture.service.resume_registered_for_test(&request_id).await?;
    let (result, candidate) = fixture
        .service
        .execute_scoped_process_continuation_for_test(&spec, continuation, None)
        .await?;
    ensure!(candidate.is_none(), "shell continuation has no output candidate");
    let output: Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["timeout_secs"], 45, "{output}");
    assert_eq!(output["cwd_relative"], "sub", "{output}");

    let events = runtime_events(&fixture).await?;
    let started = parse_shell_events(&events, "shell.run.started")?;
    assert_eq!(started.len(), 1, "{events:?}");
    assert_eq!(started[0]["timeout_secs"], 45, "{}", started[0]);
    assert_eq!(started[0]["cwd_relative"], "sub", "{}", started[0]);
    assert!(
        matches!(
            started[0]["classification"].as_str(),
            Some("read" | "write" | "opaque")
        ),
        "{}",
        started[0]
    );
    let finished = parse_shell_events(&events, "shell.run.finished")?;
    assert_eq!(finished.len(), 1, "{events:?}");
    assert_eq!(finished[0]["wakeup_disposition"], "inline", "{}", finished[0]);
    assert!(finished[0]["handle_id"].is_null(), "{}", finished[0]);
    Ok(())
}

#[tokio::test]
async fn shell_async_task_panic_before_promotion_fails_fast_without_handle() -> Result<()> {
    use crate::app::services::tool::container_dispatcher::process::{
        lock_shell_test_run_hook, set_shell_test_run_hook, ShellTestRunHook,
    };

    let _hook_guard = lock_shell_test_run_hook().await;
    let fixture = build_shell_continuation_fixture().await?;
    let task = new_task(&fixture).await?;
    let marker = "panic-marker-pre-u6f2";
    let input_json =
        serde_json::json!({ "command": format!("echo {marker}"), "wait_secs": 5 }).to_string();
    let request_id = admit_shell(&fixture, &task, &input_json, "call-panic-pre").await?;
    approve_shell_once(&fixture, &request_id).await?;
    let spec = shell_spec(&fixture).await?;
    let continuation = fixture.service.resume_registered_for_test(&request_id).await?;

    set_shell_test_run_hook(Some(ShellTestRunHook {
        command_substring: marker.to_owned(),
        gate: None,
        panic_after_gate: true,
    }));
    let started = std::time::Instant::now();
    let result = fixture
        .service
        .execute_scoped_process_continuation_for_test(&spec, continuation, None)
        .await;
    let elapsed = started.elapsed();
    set_shell_test_run_hook(None);

    let error = result.expect_err("panicking task must not promote a running handle");
    assert!(
        error.to_string().contains("shell.async_task_panicked"),
        "unexpected error: {error:#}"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "panic must wake the foreground promptly instead of waiting wait_secs, took {elapsed:?}"
    );

    let manager = fixture.service.shell_async_manager_for_test();
    let workspace_id = fixture.session.workspace_id.clone();
    let session_id = fixture.session.session_id.0.to_string();
    assert!(manager
        .list_session_handles(&workspace_id, &session_id)
        .is_empty());
    assert_eq!(manager.active_handle_count(&workspace_id, &session_id), 0);
    assert!(manager
        .drain_pending_wakeups(&workspace_id, &session_id)
        .is_empty());
    // The quota slot was released.
    let mut reservations = Vec::new();
    for _ in 0..4 {
        reservations.push(
            manager
                .try_reserve_slot(&workspace_id, &session_id)
                .expect("quota restored after pre-promotion panic"),
        );
    }
    drop(reservations);
    Ok(())
}

#[tokio::test]
async fn shell_async_task_panic_after_promotion_marks_handle_lost_and_frees_quota() -> Result<()> {
    use crate::app::services::tool::container_dispatcher::process::{
        lock_shell_test_run_hook, set_shell_test_run_hook, ShellTestRunHook,
    };

    let _hook_guard = lock_shell_test_run_hook().await;
    let fixture = build_shell_continuation_fixture().await?;
    let task = new_task(&fixture).await?;
    let marker = "panic-marker-promo-7x9";
    let input_json =
        serde_json::json!({ "command": format!("echo {marker}"), "wait_secs": 0 }).to_string();
    let request_id = admit_shell(&fixture, &task, &input_json, "call-panic-promo").await?;
    approve_shell_once(&fixture, &request_id).await?;
    let spec = shell_spec(&fixture).await?;
    let continuation = fixture.service.resume_registered_for_test(&request_id).await?;
    let gate = Arc::new(tokio::sync::Notify::new());

    set_shell_test_run_hook(Some(ShellTestRunHook {
        command_substring: marker.to_owned(),
        gate: Some(gate.clone()),
        panic_after_gate: true,
    }));
    let (result, _) = fixture
        .service
        .execute_scoped_process_continuation_for_test(&spec, continuation, None)
        .await?;
    let output: Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["contract_kind"], "shell_async_handle/v1", "{output}");
    let handle_id = output["handle_id"].as_str().expect("handle_id").to_owned();
    gate.notify_one();

    let manager = fixture.service.shell_async_manager_for_test();
    let workspace_id = fixture.session.workspace_id.clone();
    let session_id = fixture.session.session_id.0.to_string();
    let error = manager
        .poll_handle(&workspace_id, &session_id, &handle_id, 5)
        .await
        .expect_err("panicking promoted handle must report lost");
    set_shell_test_run_hook(None);
    assert!(
        error.to_string().contains("shell.async_handle_lost"),
        "unexpected error: {error:#}"
    );
    assert_eq!(manager.active_handle_count(&workspace_id, &session_id), 0);
    assert!(manager
        .list_session_handles(&workspace_id, &session_id)
        .is_empty());
    assert!(manager
        .drain_pending_wakeups(&workspace_id, &session_id)
        .is_empty());
    let mut reservations = Vec::new();
    for _ in 0..4 {
        reservations.push(
            manager
                .try_reserve_slot(&workspace_id, &session_id)
                .expect("quota restored after post-promotion panic"),
        );
    }
    drop(reservations);
    Ok(())
}

#[tokio::test]
async fn shell_async_drain_during_promoted_run_suppresses_notify_only_wakeup() -> Result<()> {
    use crate::app::services::tool::container_dispatcher::process::{
        lock_shell_test_run_hook, set_shell_test_run_hook, ShellTestRunHook,
    };

    let _hook_guard = lock_shell_test_run_hook().await;
    let fixture = build_shell_continuation_fixture().await?;
    let task = new_task(&fixture).await?;
    let marker = "drain-marker-3q7";
    let input_json =
        serde_json::json!({ "command": format!("echo {marker}"), "wait_secs": 0 }).to_string();
    let request_id = admit_shell(&fixture, &task, &input_json, "call-drain").await?;
    approve_shell_once(&fixture, &request_id).await?;
    let spec = shell_spec(&fixture).await?;
    let continuation = fixture.service.resume_registered_for_test(&request_id).await?;
    let gate = Arc::new(tokio::sync::Notify::new());

    set_shell_test_run_hook(Some(ShellTestRunHook {
        command_substring: marker.to_owned(),
        gate: Some(gate.clone()),
        panic_after_gate: false,
    }));
    let (result, _) = fixture
        .service
        .execute_scoped_process_continuation_for_test(&spec, continuation, None)
        .await?;
    let output: Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["contract_kind"], "shell_async_handle/v1", "{output}");
    let handle_id = output["handle_id"].as_str().expect("handle_id").to_owned();

    let manager = fixture.service.shell_async_manager_for_test();
    let workspace_id = fixture.session.workspace_id.clone();
    let session_id = fixture.session.session_id.0.to_string();
    let releaser = {
        let gate = gate.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            gate.notify_one();
        })
    };
    let drained = manager
        .drain_session_handles(&workspace_id, &session_id)
        .await?;
    set_shell_test_run_hook(None);
    releaser.await.ok();
    assert_eq!(drained, 1, "the promoted handle was live when drained");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let finished = loop {
        let events = runtime_events(&fixture).await?;
        if let Some(event) = parse_shell_events(&events, "shell.run.finished")?
            .into_iter()
            .next()
        {
            break event;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "drained run never wrote shell.run.finished"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(finished["handle_id"], handle_id.as_str(), "{finished}");
    assert_eq!(
        finished["wakeup_disposition"], "inline",
        "drained handle must not claim a notified wakeup: {finished}"
    );
    assert_eq!(manager.pending_wakeup_count(&workspace_id, &session_id), 0);
    assert!(manager
        .drain_pending_wakeups(&workspace_id, &session_id)
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn dropped_foreground_wait_cancels_run_token_and_interrupts_background_run() -> Result<()> {
    use crate::app::services::tool::container_dispatcher::process::{
        lock_shell_test_run_hook, set_shell_test_run_hook, ShellTestRunHook,
    };

    let _hook_guard = lock_shell_test_run_hook().await;
    let fixture = build_shell_continuation_fixture().await?;
    let task = new_task(&fixture).await?;
    let marker = "drop-foreground-marker-9k4";
    let input_json =
        serde_json::json!({ "command": format!("echo {marker}"), "wait_secs": 5 }).to_string();
    let request_id = admit_shell(&fixture, &task, &input_json, "call-drop-foreground").await?;
    approve_shell_once(&fixture, &request_id).await?;
    let spec = shell_spec(&fixture).await?;
    let continuation = fixture.service.resume_registered_for_test(&request_id).await?;
    let gate = Arc::new(tokio::sync::Notify::new());
    set_shell_test_run_hook(Some(ShellTestRunHook {
        command_substring: marker.to_owned(),
        gate: Some(gate.clone()),
        panic_after_gate: false,
    }));

    // The gated background run cannot finish, so the foreground waiter stays in
    // its `wait_secs` select until it is dropped here.
    let foreground = fixture
        .service
        .execute_scoped_process_continuation_for_test(&spec, continuation, None);
    let timed = tokio::time::timeout(Duration::from_millis(200), foreground).await;
    assert!(
        timed.is_err(),
        "gated run must still be waiting in the foreground before it is dropped"
    );
    // Dropping the foreground future must cancel the run token; releasing the
    // gate then lets the spawned background task finish as interrupted instead
    // of completing the echo normally.
    gate.notify_one();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let finished = loop {
        let events = runtime_events(&fixture).await?;
        if let Some(event) = parse_shell_events(&events, "shell.run.finished")?
            .into_iter()
            .next()
        {
            break event;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "dropped foreground run never wrote shell.run.finished"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    set_shell_test_run_hook(None);
    assert_eq!(
        finished["status"], "interrupted",
        "dropping the foreground must cancel the run token: {finished}"
    );
    assert_eq!(finished["wakeup_disposition"], "inline", "{finished}");
    assert!(
        finished["handle_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("sh_")),
        "async-capable run keeps its deterministic handle id: {finished}"
    );

    let manager = fixture.service.shell_async_manager_for_test();
    let workspace_id = fixture.session.workspace_id.clone();
    let session_id = fixture.session.session_id.0.to_string();
    assert!(manager
        .list_session_handles(&workspace_id, &session_id)
        .is_empty());
    assert_eq!(manager.active_handle_count(&workspace_id, &session_id), 0);
    assert!(manager
        .drain_pending_wakeups(&workspace_id, &session_id)
        .is_empty());
    Ok(())
}

// --- Full-runtime fixture for the promotion + offload + model-boundary test ---

fn local_ingress() -> crate::TrustedIngressContext {
    crate::TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:50051".parse().unwrap(),
        Some("127.0.0.1:50052".parse().unwrap()),
    )
    .unwrap()
}

async fn build_full_app(
    db_path: &std::path::Path,
    profile_dir: &std::path::Path,
    workspace_root: &std::path::Path,
) -> Result<(
    crate::ZenAgentApp,
    crate::memory::workflow::retrieval::RecordingChatModel,
)> {
    std::fs::create_dir_all(profile_dir)?;
    std::fs::create_dir_all(workspace_root)?;
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(db_path, ttl).await?;
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let model = crate::memory::workflow::retrieval::RecordingChatModel::default();
    let app = crate::RuntimeBuilder::sqlite_defaults()
        .with_database_url(db_url)
        .with_sqlite_runtime_state_store(store)
        .with_workspace_root(workspace_root.to_path_buf())
        .with_skill_discovery_tools_enabled(false)
        .with_sandbox_runtime_bootstrap(crate::SandboxRuntimeBootstrapConfig {
            profile_dir: profile_dir.to_path_buf(),
            sandbox: zen_agent_core::SandboxProfileConfig::default_personal_native(),
            approval: zen_agent_core::ApprovalProfileConfig::default_personal_supervised(),
        })
        .build_with_chat_model(model.clone())
        .await?;
    Ok((app, model))
}

async fn latest_shell_tool_output(app: &crate::ZenAgentApp, session_id: &str) -> Result<Value> {
    let events = app
        .session()
        .list_runtime_events_after(session_id.to_owned(), 0)
        .await?;
    let event = events
        .into_iter()
        .rev()
        .find(|event| {
            event.event_kind == "ToolCallCompleted"
                && serde_json::from_str::<Value>(&event.payload_json).is_ok_and(|payload| {
                    payload["tool_name"]
                        .as_str()
                        .is_some_and(|name| name.starts_with("native.shell.run"))
                })
        })
        .expect("native.shell.run ToolCallCompleted event");
    let payload: Value = serde_json::from_str(&event.payload_json)?;
    let output_json = payload["output_json"]
        .as_str()
        .expect("tool completed output_json");
    Ok(serde_json::from_str(output_json)?)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shell_async_run_exceeding_wait_secs_promotes_handle_offloads_output_and_injects_notify_only_in_model_context() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&db_dir)?;

    let mut payload = String::from("prefix sk-secret trailing\n");
    let mut line = 0usize;
    while payload.len() < 100 * 1024 {
        payload.push_str(&format!("line-{line:05}: {}\n", "abcd".repeat(16)));
        line += 1;
    }
    payload.push_str("tail-marker-line\n");
    std::fs::write(workspace.join("payload.txt"), payload)?;

    let (app, model) = build_full_app(
        &db_dir.join("runtime.sqlite3"),
        &profile_dir,
        &workspace,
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
    let command = if cfg!(windows) {
        "ping -n 4 127.0.0.1 >nul & type payload.txt"
    } else {
        "sleep 2; cat payload.txt"
    };
    let input_json = serde_json::json!({ "command": command, "wait_secs": 1 }).to_string();
    let prompt_text = format!("tool:native.shell.run {input_json}");

    let submitted = Box::pin(app.session().submit_prompt_from_ingress(
        crate::SubmitPromptInput {
            session_id: session_id.clone(),
            turn_id: None,
            prompt_text,
            skill_names: vec![],
        },
        ingress.clone(),
    ))
    .await?;
    let request_id = submitted
        .approval_request_id
        .clone()
        .expect("shell write must request approval");
    Box::pin(app.task().respond_approval_from_ingress(
        request_id,
        "approve".to_owned(),
        "v0312 async shell test approve".to_owned(),
        crate::RespondApprovalOptions {
            requested_scope: Some(ApprovalScope::Once),
            ..Default::default()
        },
        ingress,
    ))
    .await?;

    let output = latest_shell_tool_output(&app, &session_id).await?;
    assert_eq!(output["contract_kind"], "shell_async_handle/v1", "{output}");
    assert_eq!(output["status"], "running", "{output}");
    let handle_id = output["handle_id"].as_str().expect("handle_id").to_owned();
    assert!(handle_id.starts_with("sh_"), "{handle_id}");
    assert_eq!(output["timeout_secs"], 120, "{output}");
    assert_eq!(output["wait_secs"], 1, "{output}");
    assert_eq!(output["content_trust"], "untrusted_external_tool_output", "{output}");
    assert_eq!(output["cwd_relative"], ".", "{output}");
    assert!(output["progress_tail"].is_array(), "{output}");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let finished = loop {
        let events = app
            .session()
            .list_runtime_events_after(session_id.clone(), 0)
            .await?;
        if let Some(event) = events
            .iter()
            .find(|event| event.event_kind == "shell.run.finished")
        {
            break serde_json::from_str::<Value>(&event.payload_json)?;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "shell.run.finished never arrived for handle {handle_id}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(finished["handle_id"], handle_id.as_str(), "{finished}");
    assert_eq!(finished["status"], "completed", "{finished}");
    assert_eq!(finished["exit_code"], 0, "{finished}");
    assert_eq!(finished["wakeup_disposition"], "notified", "{finished}");
    let artifact_id = finished["artifact_id"]
        .as_str()
        .expect("finished must carry the offload artifact_id")
        .to_owned();
    assert!(artifact_id.starts_with("shell_"), "{artifact_id}");
    assert!(
        finished["stdout_bytes"].as_u64().unwrap_or(0) >= 100 * 1024,
        "{finished}"
    );

    let events = app
        .session()
        .list_runtime_events_after(session_id.clone(), 0)
        .await?;
    for event in &events {
        assert!(
            !event.payload_json.contains("sk-secret"),
            "plaintext secret leaked into runtime event {}: {}",
            event.event_kind,
            event.payload_json
        );
    }
    let progress_events: Vec<&crate::session::snapshot::RuntimeEventDeltaSnapshot> = events
        .iter()
        .filter(|event| event.event_kind == "shell.run.progress")
        .collect();
    assert!(
        !progress_events.is_empty(),
        "async run must stream shell.run.progress events"
    );
    for event in progress_events {
        let payload: Value = serde_json::from_str(&event.payload_json)?;
        assert_eq!(
            payload["handle_id"], handle_id.as_str(),
            "every progress event must carry the deterministic handle_id: {payload}"
        );
    }

    let artifact_path = profile_dir
        .join("runtime-outputs")
        .join(&workspace_id)
        .join(&session_id)
        .join(format!("{artifact_id}.stdout"));
    let artifact_bytes = std::fs::read(&artifact_path)?;
    assert!(
        artifact_bytes.len() >= 100 * 1024,
        "artifact {} is too small: {} bytes",
        artifact_path.display(),
        artifact_bytes.len()
    );
    let artifact_text = String::from_utf8_lossy(&artifact_bytes);
    assert!(
        !artifact_text.contains("sk-secret"),
        "plaintext secret leaked into {}",
        artifact_path.display()
    );
    assert!(artifact_text.contains("[REDACTED]"), "artifact must contain redaction");
    assert!(artifact_text.contains("tail-marker-line"));

    assert!(
        model.captured_requests().is_empty(),
        "background shell completion must never trigger an automatic model turn"
    );
    let manager = app.architecture().shell_async_manager();
    assert_eq!(
        manager.pending_wakeup_count(&workspace_id, &session_id),
        1,
        "promoted completion must queue exactly one notify_only wakeup notice"
    );

    let session_app = app.session();
    let next_prompt = "summarize the background shell";
    let messages = app
        .architecture()
        .submit_prompt_and_capture_messages(
            session_app.submit_prompt(session_id.clone(), next_prompt.to_owned()),
            &model,
            Some(next_prompt),
        )
        .await?;
    let summary = messages
        .iter()
        .find(|message| {
            message.role == zen_agent_domain::ModelMessageRole::System
                && message.content.contains("shell_wakeup_summary/v1")
        })
        .expect("next user message model context must carry the shell wakeup summary block");
    assert!(
        summary.content.contains("untrusted_external_tool_output"),
        "summary must be marked untrusted: {}",
        summary.content
    );
    assert!(summary.content.contains(&handle_id), "{}", summary.content);
    assert!(summary.content.contains("notified") || summary.content.contains("completed"));
    assert!(summary.content.contains(&artifact_id), "{}", summary.content);
    assert!(!summary.content.contains("sk-secret"));
    assert_eq!(
        model.captured_requests().len(),
        1,
        "next user message must perform exactly one model call with no automatic charged turn"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shell_async_shutdown_cancels_and_drains_run_inside_wait_secs_window() -> Result<()> {
    let fixture = build_shell_continuation_fixture().await?;
    let task = new_task(&fixture).await?;
    let marker = fixture._dir.path().join("workspace").join("started.txt");
    let command = if cfg!(windows) {
        "echo started> started.txt & ping -n 30 127.0.0.1 >nul".to_owned()
    } else {
        "echo started > started.txt && sleep 30".to_owned()
    };
    let input_json = serde_json::json!({
        "command": command,
        "wait_secs": 30,
        "timeout_secs": 60,
    })
    .to_string();
    let request_id = admit_shell(&fixture, &task, &input_json, "call-shutdown-wait").await?;
    approve_shell_once(&fixture, &request_id).await?;
    let spec = shell_spec(&fixture).await?;
    let continuation = fixture.service.resume_registered_for_test(&request_id).await?;
    let manager = fixture.service.shell_async_manager_for_test();
    let service = fixture.service.clone();

    let mut run_task = tokio::spawn(async move {
        service
            .execute_scoped_process_continuation_for_test(&spec, continuation, None)
            .await
    });

    // Wait until the real child process has started (still inside the 30s
    // foreground `wait_secs` window, not yet promoted into `handles`).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !marker.exists() && tokio::time::Instant::now() < deadline {
        if run_task.is_finished() {
            let early = run_task.await?;
            panic!("child task ended early before marker appeared: {early:?}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(marker.exists(), "child process did not start within 5s");
    let workspace_id = fixture.session.workspace_id.clone();
    let session_id = fixture.session.session_id.0.to_string();
    assert_eq!(
        manager.active_handle_count(&workspace_id, &session_id),
        0,
        "run must still be in its pre-promotion wait_secs window"
    );

    let shutdown_started = tokio::time::Instant::now();
    manager.shutdown().await?;
    let run_outcome = tokio::time::timeout(Duration::from_secs(5), &mut run_task)
        .await
        .expect("shutdown must cancel and wake the foreground wait_secs run promptly")?;
    let elapsed = shutdown_started.elapsed();
    assert!(elapsed < Duration::from_secs(10), "shutdown took too long: {elapsed:?}");
    match run_outcome {
        Ok((result, _)) => {
            let output: Value = serde_json::from_str(&result.output_json)?;
            assert_eq!(
                output["interrupted"], true,
                "expected interrupted inline outcome: {output}"
            );
        }
        Err(error) => {
            let msg = error.to_string();
            assert!(
                msg.contains("execution.cancelled") || msg.contains("shell.async_drained"),
                "unexpected error after shutdown: {msg}"
            );
        }
    }
    Ok(())
}
