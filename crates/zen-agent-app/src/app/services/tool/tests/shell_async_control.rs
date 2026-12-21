//! v0.31.2 Task 8: `native.shell.poll` / `native.shell.cancel` catalog + hook
//! defense-in-depth and dispatch executor coverage.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{ensure, Result};
use serde_json::{json, Value};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{
    migrate_approval_authority_v0200, LocalProgramOutputArtifactStore, NativeAndLegacyToolExecutor,
    NativeLocalOutputBroker, NativeLocalSandboxConfig, NativeLocalSandboxRuntime,
    ProgramExecutionObserverHub, SqliteApprovalAuthorityStore, SqliteRuntimeStateStore,
    StaticExtensionCatalog, StaticToolRegistry, StubChatModel,
};
use zen_agent_domain::{
    ApprovalScope, ApprovalTtlPolicy, BackendGeneration, BackendHealth, CapabilitySet,
    ExecutionOrigin, ModelToolCall, PersonalBudgetLimit, SandboxAttestation, SessionId,
    SessionLifecycleState, SessionRecord, TaskId, TaskLifecycleState, TaskRecord,
    ToolPermissionLevel, UserId,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ApprovalDecision, DecideScopedApprovalCommand,
    ProgramOutputArtifactPort, SessionStorePort, TaskStorePort, TurnInteractionStorePort,
};

use crate::app::core_types::{
    ExecuteToolCallInput, RegisteredToolCallAppOutcome, ToolCallExecutionOutcome,
};
use crate::app::scoped_approval_handoff::ScopedApprovalAdmission;
use crate::app::services::tool::ToolService;
use crate::app::shell_async_manager::{ShellRunSpec, ShellRunTerminal};
use crate::session::cancellation::{TurnCancellationRegistry, TurnKey};
use crate::app::tool_hooks::{
    is_plan_mode_allowed_tool, PlanModeGuardInterceptor, PreToolUseDecision, PreToolUseHookInput,
    ToolUseInterceptor,
};
use crate::task::workflow::tool_calls::ParsedToolPrompt;

struct ShellAsyncControlFixture {
    _dir: tempfile::TempDir,
    workspace: std::path::PathBuf,
    profile_dir: std::path::PathBuf,
    store: SqliteRuntimeStateStore,
    authority: Arc<SqliteApprovalAuthorityStore>,
    ttl: ApprovalTtlPolicy,
    arch: crate::app::composition::RuntimeArchitecture,
    service: ToolService,
    session: SessionRecord,
}

async fn build_fixture() -> Result<ShellAsyncControlFixture> {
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
        db_dir
            .join("runtime.sqlite3")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let ttl = ApprovalTtlPolicy::new(600, 3600, 3600)?;
    let authority_db = db_dir.join("authority.sqlite3");
    let _ = migrate_approval_authority_v0200(&authority_db).await?;
    let authority = Arc::new(
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&authority_db, ttl.clone()).await?,
    );
    let authority_port: Arc<dyn ApprovalAuthorityStorePort> = authority.clone();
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
    let handoff = Arc::new(
        crate::app::scoped_approval_handoff::ScopedApprovalHandoff::new(
            authority.clone(),
            ttl.clone(),
        ),
    );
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
            scoped_approval_handoff: Some(handoff),
            program_observer_hub: observer_hub,
            program_output_artifacts: output_artifacts,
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
            workspace_id: "ws-shell-async-control".to_owned(),
            authorization_root: workspace.clone(),
            working_directory: workspace.clone(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    Ok(ShellAsyncControlFixture {
        _dir: dir,
        workspace,
        profile_dir,
        store,
        authority,
        ttl,
        arch,
        service,
        session,
    })
}

async fn new_task(fixture: &ShellAsyncControlFixture) -> Result<TaskRecord> {
    let now = OffsetDateTime::now_utc();
    Ok(fixture
        .store
        .create_task(TaskRecord {
            task_id: TaskId(Uuid::new_v4()),
            session_id: fixture.session.session_id.clone(),
            turn_id: Uuid::new_v4().to_string(),
            workspace_id: fixture.session.workspace_id.clone(),
            input_text: "shell async control".to_owned(),
            lifecycle_state: TaskLifecycleState::Executing,
            created_at: now,
            updated_at: now,
        })
        .await?)
}

/// Admits, approves, and dispatches one `native.shell.run` continuation, returning
/// the promoted `shell_async_handle/v1` payload.
async fn promote_shell(
    fixture: &ShellAsyncControlFixture,
    input_json: &str,
    call_id: &str,
) -> Result<Value> {
    let task = new_task(fixture).await?;
    let prompt = ParsedToolPrompt {
        requested_tool_name: "native.shell.run".to_owned(),
        input_json: input_json.to_owned(),
        provider_tool_call_id: Some(call_id.to_owned()),
    };
    let (admission, _display) = fixture
        .service
        .admit_opaque_shell(
            &fixture.session,
            &task,
            &prompt,
            "tool_prompt",
            "WORKSPACE_SHELL",
            1,
        )
        .await?;
    let snapshot = match admission {
        ScopedApprovalAdmission::Waiting(snapshot) => snapshot,
        _ => panic!("expected pending shell approval for {input_json}"),
    };
    let record = fixture
        .authority
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(
            &snapshot.request_id,
        )?)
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
            note: "approve for v0312 shell poll/cancel test".to_owned(),
            ttl_policy: fixture.ttl.clone(),
            now: OffsetDateTime::now_utc(),
        })
        .await?;
    let spec = fixture
        .service
        .resolve_registered_tool(&fixture.session, "native.shell.run", None)
        .await?
        .expect("native.shell.run registration");
    let continuation = fixture
        .service
        .resume_registered_for_test(&snapshot.request_id)
        .await?;
    let (result, candidate) = fixture
        .service
        .execute_scoped_process_continuation_for_test(&spec, continuation, None)
        .await?;
    ensure!(
        candidate.is_none(),
        "shell continuation has no output candidate"
    );
    Ok(serde_json::from_str(&result.output_json)?)
}

async fn poll_tool(fixture: &ShellAsyncControlFixture, input: &Value) -> Result<Value> {
    let result = fixture
        .service
        .execute_shell_poll_for_test(&fixture.session, &input.to_string())
        .await?;
    Ok(serde_json::from_str(&result.output_json)?)
}

async fn cancel_tool(fixture: &ShellAsyncControlFixture, input: &Value) -> Result<Value> {
    let result = fixture
        .service
        .execute_shell_cancel_for_test(&fixture.session, &input.to_string())
        .await?;
    Ok(serde_json::from_str(&result.output_json)?)
}

fn visible_tool_names(
    resolution: &crate::task::workflow::visible_tools::VisibleToolResolution,
) -> Vec<String> {
    resolution
        .visible_tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect()
}

#[tokio::test]
async fn catalog_and_hooks_gate_shell_poll_cancel_by_backend_edition_origin_and_plan_mode(
) -> Result<()> {
    let fixture = build_fixture().await?;
    let normal = fixture
        .service
        .resolve_visible_tools_for_session(
            &fixture.session,
            crate::app::core_types::PromptExecutionMode::Normal,
            None,
            true,
            false,
        )
        .await?;
    let normal_names = visible_tool_names(&normal);
    assert!(
        normal_names.iter().any(|name| name == "native.shell.poll"),
        "local personal native session must see native.shell.poll: {normal_names:?}"
    );
    assert!(
        normal_names
            .iter()
            .any(|name| name == "native.shell.cancel"),
        "local personal native session must see native.shell.cancel: {normal_names:?}"
    );

    // Plan Mode catalog: read-only poll stays visible, mutating cancel is hidden.
    fixture
        .store
        .set_plan_mode(&fixture.session.session_id, true)
        .await?;
    let plan = fixture
        .service
        .resolve_visible_tools_for_session(
            &fixture.session,
            crate::app::core_types::PromptExecutionMode::Normal,
            None,
            true,
            false,
        )
        .await?;
    let plan_names = visible_tool_names(&plan);
    assert!(
        plan_names.iter().any(|name| name == "native.shell.poll"),
        "Plan Mode must keep read-only native.shell.poll visible: {plan_names:?}"
    );
    assert!(
        !plan_names.iter().any(|name| name == "native.shell.cancel"),
        "Plan Mode must hide native.shell.cancel: {plan_names:?}"
    );
    fixture
        .store
        .set_plan_mode(&fixture.session.session_id, false)
        .await?;

    // Plan Mode hook defense-in-depth: direct cancel is blocked, poll allowed.
    assert!(!is_plan_mode_allowed_tool(
        "native.shell.cancel",
        &ToolPermissionLevel::Execute
    ));
    assert!(is_plan_mode_allowed_tool(
        "native.shell.poll",
        &ToolPermissionLevel::Read
    ));
    let interceptor = PlanModeGuardInterceptor;
    let cancel_hook = PreToolUseHookInput {
        session_id: fixture.session.session_id.0.to_string(),
        task_id: "task-plan".to_owned(),
        tool_name: "native.shell.cancel".to_owned(),
        input_json: r#"{"handle_id":"sh_plan_denied"}"#.to_owned(),
        permission_level: ToolPermissionLevel::Execute,
        plan_mode: true,
    };
    match interceptor.pre_tool_use(&cancel_hook).await? {
        PreToolUseDecision::Block { reason_code, .. } => {
            assert_eq!(reason_code, "plan_mode.mutation_blocked");
        }
        other => panic!("PlanModeGuardInterceptor must block native.shell.cancel: {other:?}"),
    }
    let poll_hook = PreToolUseHookInput {
        tool_name: "native.shell.poll".to_owned(),
        permission_level: ToolPermissionLevel::Read,
        ..cancel_hook
    };
    assert_eq!(
        interceptor.pre_tool_use(&poll_hook).await?,
        PreToolUseDecision::Allow
    );

    // zen-team: hidden from the catalog and rejected at dispatch by name.
    let team_service = fixture.service.clone().with_team_enforced_for_test(true);
    let team_tools = team_service
        .registered_tools_for_session(&fixture.session, None)
        .await?;
    assert!(
        !team_tools
            .iter()
            .any(|tool| tool.name == "native.shell.poll" || tool.name == "native.shell.cancel"),
        "team edition must hide native.shell.poll/cancel"
    );
    let poll_input = json!({"handle_id": "sh_team_denied", "wait_secs": 0}).to_string();
    let team_poll_error = team_service
        .execute_shell_poll_for_test(&fixture.session, &poll_input)
        .await
        .expect_err("team edition must deny native.shell.poll at dispatch");
    assert!(
        team_poll_error.to_string().contains("team_edition_denied"),
        "{team_poll_error}"
    );
    let team_cancel_error = team_service
        .execute_shell_cancel_for_test(&fixture.session, &poll_input)
        .await
        .expect_err("team edition must deny native.shell.cancel at dispatch");
    assert!(
        team_cancel_error
            .to_string()
            .contains("team_edition_denied"),
        "{team_cancel_error}"
    );

    // Docker backend: even with `native.shell.run` available, both controls hide.
    let docker_attestation = SandboxAttestation::new(
        zen_agent_domain::BackendKind::Docker,
        "docker-test".to_owned(),
        CapabilitySet::new([]),
        None,
        BackendGeneration::new(1)?,
        Vec::new(),
    )
    .map_err(|_| anyhow::anyhow!("docker test attestation"))?;
    let docker_runtime = crate::sandbox_execution::tests::support::ScriptedSandboxRuntime::new(
        vec![],
        vec![],
        vec![],
        vec![],
    )
    .with_health(BackendHealth::Ready(docker_attestation));
    let docker_gate = Arc::new(crate::sandbox_execution::EffectAdmissionGate::new());
    docker_gate.mark_startup_complete_after_empty_recovery();
    let docker_authority: Arc<dyn ApprovalAuthorityStorePort> = fixture.authority.clone();
    let docker_bridge = Arc::new(
        crate::app::sandbox_process_bridge::SandboxProcessBridge::new(
            docker_authority,
            docker_runtime,
            docker_gate,
        ),
    );
    let mut docker_deps = fixture.service.deps.clone();
    docker_deps.sandbox_process_bridge = Some(docker_bridge);
    let docker_service = ToolService::new(docker_deps);
    let docker_tools = docker_service
        .registered_tools_for_session(&fixture.session, None)
        .await?;
    assert!(
        docker_tools.iter().any(|tool| {
            tool.name == "native.shell.run"
                && tool.availability == zen_agent_domain::ToolAvailability::Available
        }),
        "docker fixture must still keep native.shell.run available so backend gating is isolated"
    );
    assert!(
        !docker_tools
            .iter()
            .any(|tool| tool.name == "native.shell.poll" || tool.name == "native.shell.cancel"),
        "Docker backend must hide native.shell.poll/cancel"
    );
    let docker_poll_error = docker_service
        .execute_shell_poll_for_test(&fixture.session, &poll_input)
        .await
        .expect_err("Docker backend must deny native.shell.poll at dispatch");
    assert_eq!(
        docker_poll_error.to_string(),
        "shell.backend_unsupported",
        "{docker_poll_error:#}"
    );
    let docker_cancel_input =
        json!({"handle_id": "sh_docker_denied", "wait_secs": 0}).to_string();
    let docker_cancel_error = docker_service
        .execute_shell_cancel_for_test(&fixture.session, &docker_cancel_input)
        .await
        .expect_err("Docker backend must deny native.shell.cancel at dispatch");
    assert_eq!(
        docker_cancel_error.to_string(),
        "shell.backend_unsupported",
        "{docker_cancel_error:#}"
    );

    // Non-interactive origin: hidden from the catalog and denied at dispatch.
    fixture
        .store
        .restrict_session_ingress(
            &fixture.session.session_id,
            Some(ExecutionOrigin::RemoteHttp),
        )
        .await?;
    let restricted_tools = fixture
        .service
        .registered_tools_for_session(&fixture.session, None)
        .await?;
    assert!(
        !restricted_tools
            .iter()
            .any(|tool| tool.name == "native.shell.poll" || tool.name == "native.shell.cancel"),
        "non-interactive origin must hide native.shell.poll/cancel"
    );
    let origin_poll_error = fixture
        .service
        .execute_shell_poll_for_test(&fixture.session, &poll_input)
        .await
        .expect_err("non-interactive origin must deny native.shell.poll at dispatch");
    assert!(
        origin_poll_error.to_string().contains("origin_denied"),
        "{origin_poll_error}"
    );
    let origin_cancel_error = fixture
        .service
        .execute_shell_cancel_for_test(&fixture.session, &poll_input)
        .await
        .expect_err("non-interactive origin must deny native.shell.cancel at dispatch");
    assert!(
        origin_cancel_error.to_string().contains("origin_denied"),
        "{origin_cancel_error}"
    );
    let _ = &fixture.arch;
    Ok(())
}

#[tokio::test]
async fn shell_poll_tool_validates_handle_id_regex_and_exclusive_batch_args() -> Result<()> {
    let fixture = build_fixture().await?;
    let invalid_poll_inputs = vec![
        json!({"handle_id": "run_123"}),
        json!({"handle_id": "shell_123"}),
        json!({"handle_id": "../x"}),
        json!({"handle_id": "sh_"}),
        json!({"handle_id": format!("sh_{}", "a".repeat(97))}),
        json!({"handle_id": "sh_bad/chars"}),
        json!({"handle_ids": []}),
        json!({"handle_ids": ["sh_dup", "sh_dup"]}),
        json!({"handle_ids": ["sh_1", "sh_2", "sh_3", "sh_4", "sh_5"]}),
        json!({"handle_ids": ["sh_ok", "run_bad"]}),
        json!({"handle_id": "sh_ok", "handle_ids": ["sh_ok"]}),
        json!({}),
        json!({"handle_id": "sh_ok", "wait_secs": 31}),
        json!({"handle_ids": ["sh_ok"], "wait_secs": 31}),
        json!({"handle_id": "sh_ok", "unknown_field": true}),
    ];
    for input in invalid_poll_inputs {
        let error = fixture
            .service
            .execute_shell_poll_for_test(&fixture.session, &input.to_string())
            .await
            .expect_err("invalid poll input must be rejected");
        assert!(
            error.to_string().contains("shell.input_invalid"),
            "{input}: {error:#}"
        );
    }
    let parse_error = fixture
        .service
        .execute_shell_poll_for_test(&fixture.session, "not-json")
        .await
        .expect_err("malformed poll JSON must be rejected");
    assert!(
        parse_error.to_string().contains("shell.input_invalid"),
        "{parse_error:#}"
    );

    let invalid_cancel_inputs = vec![
        json!({"handle_id": "run_123"}),
        json!({"handle_id": "shell_123"}),
        json!({"handle_id": "../x"}),
        json!({"handle_id": "sh_"}),
        json!({}),
        json!({"handle_id": "sh_ok", "wait_secs": 11}),
        json!({"handle_id": "sh_ok", "unknown_field": true}),
    ];
    for input in invalid_cancel_inputs {
        let error = fixture
            .service
            .execute_shell_cancel_for_test(&fixture.session, &input.to_string())
            .await
            .expect_err("invalid cancel input must be rejected");
        assert!(
            error.to_string().contains("shell.input_invalid"),
            "{input}: {error:#}"
        );
    }

    // A well-formed id that is not owned by the session resolves to not-found.
    for input in [
        json!({"handle_id": "sh_missing", "wait_secs": 0}),
        json!({"handle_ids": ["sh_missing"], "wait_secs": 0}),
    ] {
        let error = fixture
            .service
            .execute_shell_poll_for_test(&fixture.session, &input.to_string())
            .await
            .expect_err("unknown handle must not resolve");
        assert!(
            error.to_string().contains("shell.handle_not_found"),
            "{input}: {error:#}"
        );
    }
    let cancel_missing = fixture
        .service
        .execute_shell_cancel_for_test(
            &fixture.session,
            &json!({"handle_id": "sh_missing", "wait_secs": 0}).to_string(),
        )
        .await
        .expect_err("unknown handle must not cancel");
    assert!(
        cancel_missing
            .to_string()
            .contains("shell.handle_not_found"),
        "{cancel_missing:#}"
    );
    Ok(())
}

#[tokio::test]
async fn shell_poll_tool_returns_running_then_terminal_with_artifact_refs() -> Result<()> {
    let fixture = build_fixture().await?;
    let mut payload = String::from("head-marker-line\n");
    let mut line_no = 0usize;
    while payload.len() < 100 * 1024 {
        payload.push_str(&format!(
            "payload-line-{line_no:04}: {}\n",
            "abcd".repeat(8)
        ));
        line_no += 1;
    }
    payload.push_str("tail-marker-line\n");
    std::fs::write(fixture.workspace.join("payload.txt"), payload)?;
    let command = if cfg!(windows) {
        "ping -n 4 127.0.0.1 >nul & type payload.txt"
    } else {
        "sleep 1; cat payload.txt"
    };
    let promoted = promote_shell(
        &fixture,
        &json!({"command": command, "wait_secs": 0}).to_string(),
        "call-poll-long",
    )
    .await?;
    assert_eq!(
        promoted["contract_kind"], "shell_async_handle/v1",
        "{promoted}"
    );
    let handle_id = promoted["handle_id"]
        .as_str()
        .expect("handle_id")
        .to_owned();

    let running = poll_tool(&fixture, &json!({"handle_id": handle_id, "wait_secs": 0})).await?;
    assert_eq!(running["contract_kind"], "shell_poll/v1", "{running}");
    assert_eq!(running["status"], "running", "{running}");
    assert_eq!(running["handle_id"], handle_id.as_str(), "{running}");
    assert_eq!(running["content_trust"], "untrusted_external_tool_output");
    assert!(running["command_preview"].as_str().is_some(), "{running}");
    assert_eq!(running["cwd_relative"], ".", "{running}");
    assert!(running["elapsed_ms"].is_u64(), "{running}");
    assert!(running["throttled"].is_boolean(), "{running}");
    assert!(running["progress_tail"].is_array(), "{running}");

    let terminal = poll_tool(&fixture, &json!({"handle_id": handle_id, "wait_secs": 10})).await?;
    assert_eq!(terminal["contract_kind"], "shell_poll/v1", "{terminal}");
    assert_eq!(terminal["status"], "completed", "{terminal}");
    assert_eq!(terminal["handle_id"], handle_id.as_str(), "{terminal}");
    assert_eq!(terminal["exit_code"], 0, "{terminal}");
    assert_eq!(terminal["cwd_relative"], ".", "{terminal}");
    assert_eq!(terminal["content_trust"], "untrusted_external_tool_output");
    assert!(terminal["command_preview"].as_str().is_some(), "{terminal}");
    assert!(terminal["elapsed_ms"].is_u64(), "{terminal}");
    assert!(
        terminal["stdout"]
            .as_str()
            .unwrap_or("")
            .contains("tail-marker-line"),
        "{terminal}"
    );
    assert!(terminal["stderr"].is_string(), "{terminal}");
    let artifact_id = terminal["output_artifacts"]["artifact_id"]
        .as_str()
        .expect("poll terminal must carry output artifact ref")
        .to_owned();
    assert!(artifact_id.starts_with("shell_"), "{terminal}");
    let artifact_path = fixture
        .profile_dir
        .join("runtime-outputs")
        .join(&fixture.session.workspace_id)
        .join(fixture.session.session_id.0.to_string())
        .join(format!("{artifact_id}.stdout"));
    assert!(artifact_path.is_file(), "{}", artifact_path.display());

    // Retained tombstone: repeated poll is idempotent.
    let again = poll_tool(&fixture, &json!({"handle_id": handle_id, "wait_secs": 0})).await?;
    assert_eq!(again["status"], "completed", "{again}");
    assert_eq!(
        again["output_artifacts"]["artifact_id"],
        artifact_id.as_str()
    );

    // Another session in the same workspace must not observe this handle.
    let now = OffsetDateTime::now_utc();
    let other = fixture
        .store
        .create_session(SessionRecord {
            owner_id: UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: fixture.session.workspace_id.clone(),
            authorization_root: fixture.session.authorization_root.clone(),
            working_directory: fixture.session.working_directory.clone(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let cross_poll = fixture
        .service
        .execute_shell_poll_for_test(
            &other,
            &json!({"handle_id": handle_id, "wait_secs": 0}).to_string(),
        )
        .await
        .expect_err("another session must not poll this handle");
    assert!(
        cross_poll.to_string().contains("shell.handle_not_found"),
        "{cross_poll:#}"
    );
    let cross_batch = fixture
        .service
        .execute_shell_poll_for_test(
            &other,
            &json!({"handle_ids": [handle_id], "wait_secs": 0}).to_string(),
        )
        .await
        .expect_err("another session must not batch-poll this handle");
    assert!(
        cross_batch.to_string().contains("shell.handle_not_found"),
        "{cross_batch:#}"
    );
    let cross_cancel = fixture
        .service
        .execute_shell_cancel_for_test(
            &other,
            &json!({"handle_id": handle_id, "wait_secs": 0}).to_string(),
        )
        .await
        .expect_err("another session must not cancel this handle");
    assert!(
        cross_cancel.to_string().contains("shell.handle_not_found"),
        "{cross_cancel:#}"
    );
    Ok(())
}

#[tokio::test]
async fn shell_poll_batch_wait_any_returns_on_first_completion() -> Result<()> {
    let fixture = build_fixture().await?;
    let fast_command = if cfg!(windows) {
        "echo fast-marker"
    } else {
        "printf 'fast-marker\\n'"
    };
    let slow_command = if cfg!(windows) {
        "ping -n 8 127.0.0.1 >nul"
    } else {
        "sleep 5"
    };
    let fast = promote_shell(
        &fixture,
        &json!({"command": fast_command, "wait_secs": 0}).to_string(),
        "call-batch-fast",
    )
    .await?;
    let slow = promote_shell(
        &fixture,
        &json!({"command": slow_command, "wait_secs": 0}).to_string(),
        "call-batch-slow",
    )
    .await?;
    let fast_id = fast["handle_id"]
        .as_str()
        .expect("fast handle_id")
        .to_owned();
    let slow_id = slow["handle_id"]
        .as_str()
        .expect("slow handle_id")
        .to_owned();

    let started = std::time::Instant::now();
    let batch = poll_tool(
        &fixture,
        &json!({"handle_ids": [slow_id, fast_id], "wait_secs": 10}),
    )
    .await?;
    let elapsed = started.elapsed();
    assert_eq!(batch["contract_kind"], "shell_poll_batch/v1", "{batch}");
    assert_eq!(batch["content_trust"], "untrusted_external_tool_output");
    assert!(batch["throttled"].is_boolean(), "{batch}");
    let completed = batch["completed"].as_array().expect("completed array");
    let fast_row = completed
        .iter()
        .find(|row| row["handle_id"] == fast_id.as_str())
        .unwrap_or_else(|| panic!("fast handle must be in completed: {batch}"));
    assert_eq!(fast_row["status"], "completed", "{batch}");
    assert_eq!(fast_row["exit_code"], 0, "{batch}");
    assert!(
        fast_row["stdout"]
            .as_str()
            .unwrap_or("")
            .contains("fast-marker"),
        "{batch}"
    );
    let running = batch["running"].as_array().expect("running array");
    assert!(
        running
            .iter()
            .any(|row| row["handle_id"] == slow_id.as_str()
                && row["progress_tail"].is_array()
                && row["elapsed_ms"].is_u64()),
        "slow handle must still be running in wait_any output: {batch}"
    );
    assert!(
        elapsed < Duration::from_secs(4),
        "wait_any must return on first completion instead of waiting for slow handle, took {elapsed:?}"
    );

    fixture
        .service
        .shell_async_manager_for_test()
        .shutdown()
        .await?;
    Ok(())
}

#[tokio::test]
async fn shell_cancel_tool_interrupts_running_shell_and_preserves_tombstone_for_later_poll(
) -> Result<()> {
    let fixture = build_fixture().await?;
    let command = if cfg!(windows) {
        "ping -n 30 127.0.0.1 >nul"
    } else {
        "sleep 30"
    };
    let promoted = promote_shell(
        &fixture,
        &json!({"command": command, "wait_secs": 0}).to_string(),
        "call-cancel-running",
    )
    .await?;
    assert_eq!(
        promoted["contract_kind"], "shell_async_handle/v1",
        "{promoted}"
    );
    let handle_id = promoted["handle_id"]
        .as_str()
        .expect("handle_id")
        .to_owned();

    let cancelled =
        cancel_tool(&fixture, &json!({"handle_id": handle_id, "wait_secs": 10})).await?;
    assert_eq!(cancelled["contract_kind"], "shell_cancel/v1", "{cancelled}");
    assert_eq!(cancelled["handle_id"], handle_id.as_str(), "{cancelled}");
    assert_eq!(cancelled["status"], "interrupted", "{cancelled}");
    assert_eq!(cancelled["content_trust"], "untrusted_external_tool_output");
    assert!(cancelled["elapsed_ms"].is_u64(), "{cancelled}");

    // The tombstone survives cancellation and stays pollable.
    let polled = poll_tool(&fixture, &json!({"handle_id": handle_id, "wait_secs": 0})).await?;
    assert_eq!(polled["contract_kind"], "shell_poll/v1", "{polled}");
    assert_eq!(polled["handle_id"], handle_id.as_str(), "{polled}");
    assert_eq!(polled["status"], "interrupted", "{polled}");
    assert!(polled["exit_code"].is_null(), "{polled}");
    assert_eq!(polled["content_trust"], "untrusted_external_tool_output");

    let manager = fixture.service.shell_async_manager_for_test();
    let workspace_id = fixture.session.workspace_id.clone();
    let session_id = fixture.session.session_id.0.to_string();
    let summaries = manager.list_session_handles(&workspace_id, &session_id);
    assert!(
        summaries
            .iter()
            .any(|summary| summary.handle_id == handle_id
                && summary.completed
                && summary.status == "interrupted"),
        "cancel must preserve the terminal tombstone: {summaries:?}"
    );
    assert!(manager.completed_handle_count(&workspace_id, &session_id) >= 1);

    // Cancel is idempotent on an already terminal handle.
    let cancelled_again =
        cancel_tool(&fixture, &json!({"handle_id": handle_id, "wait_secs": 0})).await?;
    assert_eq!(
        cancelled_again["contract_kind"], "shell_cancel/v1",
        "{cancelled_again}"
    );
    assert_eq!(
        cancelled_again["status"], "interrupted",
        "{cancelled_again}"
    );
    assert_eq!(cancelled_again["handle_id"], handle_id.as_str());
    Ok(())
}

#[tokio::test]
async fn shell_async_timeout_poll_near_deadline_keeps_native_timed_out_classification(
) -> Result<()> {
    let fixture = build_fixture().await?;
    let command = if cfg!(windows) {
        "ping -n 5 127.0.0.1 >nul"
    } else {
        "sleep 5"
    };
    let promoted = promote_shell(
        &fixture,
        &json!({"command": command, "timeout_secs": 1, "wait_secs": 0}).to_string(),
        "call-timeout-classification",
    )
    .await?;
    assert_eq!(
        promoted["contract_kind"], "shell_async_handle/v1",
        "{promoted}"
    );
    assert_eq!(promoted["timeout_secs"], 1, "{promoted}");
    let handle_id = promoted["handle_id"]
        .as_str()
        .expect("handle_id")
        .to_owned();

    // Poll across the deadline with a bounded wait: the poll-side safety cancel
    // must not fire inside the grace window, so classification stays with the
    // native wall-clock timer (`timed_out` / exit 124, never `interrupted`).
    let first = poll_tool(&fixture, &json!({"handle_id": handle_id, "wait_secs": 1})).await?;
    assert_ne!(
        first["status"], "interrupted",
        "poll near the deadline must not misclassify timeout as interrupted: {first}"
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    let terminal = loop {
        let polled = poll_tool(&fixture, &json!({"handle_id": handle_id, "wait_secs": 10})).await?;
        if polled["status"] != "running" {
            break polled;
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "timed-out handle never reached a terminal state: {polled}"
        );
    };
    assert_eq!(terminal["status"], "timed_out", "{terminal}");
    assert_eq!(terminal["exit_code"], 124, "{terminal}");
    fixture
        .service
        .shell_async_manager_for_test()
        .shutdown()
        .await?;
    Ok(())
}

#[tokio::test]
async fn team_session_workspace_hides_and_denies_shell_poll_cancel() -> Result<()> {
    let fixture = build_fixture().await?;
    let workspace_service = crate::workspace::WorkspaceService::new(
        zen_agent_ports::TeamWorkspaceStoreBundle::from_store(Arc::new(fixture.store.clone())),
        fixture._dir.path().join("team-data"),
    )?;
    let team_service = fixture
        .service
        .clone()
        .with_session_workspace(Some(Arc::new(workspace_service)));

    let tools = team_service
        .registered_tools_for_session(&fixture.session, None)
        .await?;
    assert!(
        !tools
            .iter()
            .any(|tool| tool.name == "native.shell.poll" || tool.name == "native.shell.cancel"),
        "team session workspace must hide native.shell.poll/cancel: {tools:?}"
    );

    let poll_input = json!({"handle_id": "sh_team_ws_denied", "wait_secs": 0}).to_string();
    let poll_error = team_service
        .execute_shell_poll_for_test(&fixture.session, &poll_input)
        .await
        .expect_err("team session workspace must deny native.shell.poll at dispatch");
    assert_eq!(
        poll_error.to_string(),
        "shell.team_edition_denied",
        "{poll_error:#}"
    );
    let cancel_error = team_service
        .execute_shell_cancel_for_test(&fixture.session, &poll_input)
        .await
        .expect_err("team session workspace must deny native.shell.cancel at dispatch");
    assert_eq!(
        cancel_error.to_string(),
        "shell.team_edition_denied",
        "{cancel_error:#}"
    );
    Ok(())
}

#[tokio::test]
async fn session_workspace_rejects_shell_async_options_at_admission() -> Result<()> {
    let fixture = build_fixture().await?;
    let workspace_service = crate::workspace::WorkspaceService::new(
        zen_agent_ports::TeamWorkspaceStoreBundle::from_store(Arc::new(fixture.store.clone())),
        fixture._dir.path().join("team-data"),
    )?;
    let team_service = fixture
        .service
        .clone()
        .with_session_workspace(Some(Arc::new(workspace_service)));
    let task = new_task(&fixture).await?;

    for input in [
        json!({"command": "echo hello", "wait_secs": 5}),
        json!({"command": "echo hello", "wait_secs": 0}),
        json!({"command": "echo hello", "timeout_secs": 180}),
        json!({"command": "echo hello", "timeout_secs": 180, "wait_secs": 5}),
    ] {
        let prompt = ParsedToolPrompt {
            requested_tool_name: "native.shell.run".to_owned(),
            input_json: input.to_string(),
            provider_tool_call_id: Some("call-session-workspace-async".to_owned()),
        };
        let error = team_service
            .admit_opaque_shell(
                &fixture.session,
                &task,
                &prompt,
                "tool_prompt",
                "WORKSPACE_SHELL",
                1,
            )
            .await
            .err()
            .unwrap_or_else(|| panic!("session workspace must reject {input}"));
        assert_eq!(
            error.to_string(),
            "opaque_shell.async_unsupported",
            "session workspace async options must fail closed: {error:#}"
        );
    }

    // A sync shell without async options still admits in a session workspace.
    let prompt = ParsedToolPrompt {
        requested_tool_name: "native.shell.run".to_owned(),
        input_json: r#"{"command":"echo hello"}"#.to_owned(),
        provider_tool_call_id: Some("call-session-workspace-sync".to_owned()),
    };
    team_service
        .admit_opaque_shell(
            &fixture.session,
            &task,
            &prompt,
            "tool_prompt",
            "WORKSPACE_SHELL",
            1,
        )
        .await?;
    Ok(())
}

#[tokio::test]
async fn shell_poll_batch_reports_lost_handle_rows_without_failing_healthy_rows() -> Result<()> {
    let fixture = build_fixture().await?;
    let manager = fixture.service.shell_async_manager_for_test();
    let workspace_id = fixture.session.workspace_id.clone();
    let session_id = fixture.session.session_id.0.to_string();
    let spec = |handle_id: &str, command_preview: &str| ShellRunSpec {
        workspace_id: workspace_id.clone(),
        session_id: session_id.clone(),
        handle_id: handle_id.to_owned(),
        command_preview: command_preview.to_owned(),
        cwd_relative: ".".to_owned(),
        started_at: Instant::now(),
        timeout: None,
    };

    let lost_id = "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6l";
    let healthy_id = "sh_exec_01hq7y3k9m2p4r6t8v0x2z4b6h";
    let lost_reservation = manager.try_reserve_slot(&workspace_id, &session_id)?;
    let lost_runtime = manager.register_handle(lost_reservation, spec(lost_id, "sleep 30"))?;
    let abandon_guard = lost_runtime.abandon_guard();
    drop(abandon_guard);
    drop(lost_runtime);

    let healthy_reservation = manager.try_reserve_slot(&workspace_id, &session_id)?;
    let healthy_runtime =
        manager.register_handle(healthy_reservation, spec(healthy_id, "echo healthy"))?;
    healthy_runtime.complete(ShellRunTerminal {
        status: "completed".to_owned(),
        exit_code: Some(0),
        elapsed_ms: 12,
        stdout: "healthy-marker\n".to_owned(),
        stderr: String::new(),
        artifact_id: None,
        output_artifacts: None,
        output_artifacts_unavailable: false,
        execpolicy_family: None,
        error: None,
    });
    drop(healthy_runtime);

    let batch = poll_tool(
        &fixture,
        &json!({"handle_ids": [lost_id, healthy_id], "wait_secs": 0}),
    )
    .await?;
    assert_eq!(batch["contract_kind"], "shell_poll_batch/v1", "{batch}");
    let completed = batch["completed"].as_array().expect("completed array");
    let healthy_row = completed
        .iter()
        .find(|row| row["handle_id"] == healthy_id)
        .unwrap_or_else(|| panic!("healthy handle must stay observable: {batch}"));
    assert_eq!(healthy_row["status"], "completed", "{batch}");
    assert_eq!(healthy_row["exit_code"], 0, "{batch}");
    assert!(
        healthy_row["stdout"]
            .as_str()
            .unwrap_or("")
            .contains("healthy-marker"),
        "{batch}"
    );
    let lost = batch["lost"].as_array().expect("lost rows array");
    assert_eq!(lost.len(), 1, "{batch}");
    assert_eq!(lost[0]["handle_id"], lost_id, "{batch}");
    assert_eq!(lost[0]["error"], "shell.async_handle_lost", "{batch}");
    assert!(
        batch["running"].as_array().is_some_and(|rows| rows.is_empty()),
        "abandoned handle must be reported as lost, not running: {batch}"
    );
    manager.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn plan_mode_blocks_shell_cancel_through_model_requested_tool_call() -> Result<()> {
    let fixture = build_fixture().await?;
    fixture
        .store
        .set_plan_mode(&fixture.session.session_id, true)
        .await?;
    let task = new_task(&fixture).await?;
    let registry = TurnCancellationRegistry::new(4);
    let turn_context = registry.register(
        TurnKey {
            session_id: fixture.session.session_id.0.to_string(),
            turn_id: task.turn_id.clone(),
        },
        task.task_id.0.to_string(),
    )?;
    let outcome = fixture
        .service
        .execute_model_requested_tool_call(ExecuteToolCallInput {
            turn_context,
            session: fixture.session.clone(),
            task,
            tool_call: ModelToolCall {
                tool_call_id: "call-plan-cancel".to_owned(),
                tool_name: "native.shell.cancel".to_owned(),
                arguments_json: json!({"handle_id": "sh_plan_denied", "wait_secs": 0})
                    .to_string(),
            },
            sequence_start: 1,
            completion_mode: "tool_prompt".to_owned(),
            approval_source: zen_agent_domain::ApprovalSource::ExistingClient,
            visible_tool_names: None,
            provider_callable_tool_names: None,
        })
        .await?;
    let executed = match outcome {
        ToolCallExecutionOutcome::Completed(RegisteredToolCallAppOutcome::Executed(executed)) => {
            executed
        }
        other => panic!("Plan Mode cancel must produce a non-executed tool outcome: {other:?}"),
    };
    assert!(
        executed
            .tool_result_message
            .content
            .contains("plan_mode.mutation_blocked"),
        "Plan Mode must block native.shell.cancel on the production dispatch path: {}",
        executed.tool_result_message.content
    );
    Ok(())
}

#[tokio::test]
async fn shell_poll_and_cancel_preserve_execpolicy_family_full_artifacts_and_unavailable() -> Result<()>
{
    let fixture = build_fixture().await?;
    let manager = fixture.service.shell_async_manager_for_test();
    let workspace_id = fixture.session.workspace_id.clone();
    let session_id = fixture.session.session_id.0.to_string();
    let spec = |handle_id: &str, command: &str| ShellRunSpec {
        workspace_id: workspace_id.clone(),
        session_id: session_id.clone(),
        handle_id: handle_id.to_owned(),
        command_preview: command.to_owned(),
        cwd_relative: ".".to_owned(),
        started_at: std::time::Instant::now(),
        timeout: None,
    };

    let full_id = "sh_exec_01hq7y3k9m2p4r6t8v0x2z4f1";
    let unavail_id = "sh_exec_01hq7y3k9m2p4r6t8v0x2z4u1";
    let full_artifacts = zen_agent_domain::ProgramOutputArtifacts {
        artifact_id: "shell_exec_full".to_owned(),
        stdout_path: "runtime-outputs/stdout.log".to_owned(),
        stderr_path: "runtime-outputs/stderr.log".to_owned(),
        stdout_bytes: 120_000,
        stderr_bytes: 512,
        redacted_secret_count: 3,
        artifact_truncated: false,
    };
    let r1 = manager.try_reserve_slot(&workspace_id, &session_id)?;
    let rt1 = manager.register_handle(r1, spec(full_id, "git status"))?;
    rt1.complete(ShellRunTerminal {
        status: "completed".to_owned(),
        exit_code: Some(0),
        elapsed_ms: 88,
        stdout: "preview".to_owned(),
        stderr: String::new(),
        artifact_id: Some("shell_exec_full".to_owned()),
        output_artifacts: Some(full_artifacts.clone()),
        output_artifacts_unavailable: false,
        execpolicy_family: Some("git_read".to_owned()),
        error: None,
    });
    drop(rt1);

    let r2 = manager.try_reserve_slot(&workspace_id, &session_id)?;
    let rt2 = manager.register_handle(r2, spec(unavail_id, "echo big"))?;
    rt2.complete(ShellRunTerminal {
        status: "completed".to_owned(),
        exit_code: Some(0),
        elapsed_ms: 33,
        stdout: "truncated".to_owned(),
        stderr: String::new(),
        artifact_id: None,
        output_artifacts: None,
        output_artifacts_unavailable: true,
        execpolicy_family: None,
        error: None,
    });
    drop(rt2);

    let polled_full = poll_tool(&fixture, &json!({"handle_id": full_id, "wait_secs": 0})).await?;
    assert_eq!(polled_full["execpolicy_family"], "git_read", "{polled_full}");
    assert_eq!(
        polled_full["output_artifacts"]["stdout_path"],
        "runtime-outputs/stdout.log",
        "{polled_full}"
    );
    assert_eq!(
        polled_full["output_artifacts"]["stdout_bytes"], 120_000,
        "{polled_full}"
    );
    assert_eq!(
        polled_full["output_artifacts"]["redacted_secret_count"], 3,
        "{polled_full}"
    );
    assert!(polled_full.get("output_artifacts_unavailable").is_none());

    let cancelled_full =
        cancel_tool(&fixture, &json!({"handle_id": full_id, "wait_secs": 0})).await?;
    assert_eq!(
        cancelled_full["output_artifacts"]["stdout_path"],
        "runtime-outputs/stdout.log",
        "{cancelled_full}"
    );

    let polled_unavail =
        poll_tool(&fixture, &json!({"handle_id": unavail_id, "wait_secs": 0})).await?;
    assert_eq!(
        polled_unavail["output_artifacts_unavailable"], true,
        "{polled_unavail}"
    );
    assert!(polled_unavail.get("output_artifacts").is_none());

    let cancelled_unavail =
        cancel_tool(&fixture, &json!({"handle_id": unavail_id, "wait_secs": 0})).await?;
    assert_eq!(
        cancelled_unavail["output_artifacts_unavailable"], true,
        "{cancelled_unavail}"
    );
    Ok(())
}

#[tokio::test]
async fn shell_poll_and_cancel_respect_turn_cancellation() -> Result<()> {
    let fixture = build_fixture().await?;
    let manager = fixture.service.shell_async_manager_for_test();
    let workspace_id = fixture.session.workspace_id.clone();
    let session_id = fixture.session.session_id.0.to_string();
    let handle_id = "sh_exec_01hq7y3k9m2p4r6t8v0x2z4tc";
    let reservation = manager.try_reserve_slot(&workspace_id, &session_id)?;
    let runtime = manager.register_handle(
        reservation,
        ShellRunSpec {
            workspace_id: workspace_id.clone(),
            session_id: session_id.clone(),
            handle_id: handle_id.to_owned(),
            command_preview: "sleep 30".to_owned(),
            cwd_relative: ".".to_owned(),
            started_at: std::time::Instant::now(),
            timeout: None,
        },
    )?;

    // 1. native.shell.poll(wait_secs=30) must yield promptly when turn cancels.
    let task_poll = new_task(&fixture).await?;
    let registry = TurnCancellationRegistry::new(4);
    let poll_turn = registry.register(
        TurnKey {
            session_id: session_id.clone(),
            turn_id: task_poll.turn_id.clone(),
        },
        task_poll.task_id.0.to_string(),
    )?;
    let poll_turn_cancel = poll_turn.cancellation_token();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        poll_turn_cancel.cancel();
    });
    let poll_started = std::time::Instant::now();
    let poll_outcome = fixture
        .service
        .execute_model_requested_tool_call(ExecuteToolCallInput {
            turn_context: poll_turn,
            session: fixture.session.clone(),
            task: task_poll,
            tool_call: ModelToolCall {
                tool_call_id: "call-poll-turn-cancel".to_owned(),
                tool_name: "native.shell.poll".to_owned(),
                arguments_json: json!({"handle_id": handle_id, "wait_secs": 30}).to_string(),
            },
            sequence_start: 1,
            completion_mode: "tool_prompt".to_owned(),
            approval_source: zen_agent_domain::ApprovalSource::ExistingClient,
            visible_tool_names: None,
            provider_callable_tool_names: None,
        })
        .await;
    assert!(
        poll_started.elapsed() < Duration::from_secs(2),
        "poll blocked past turn cancellation: {:?}",
        poll_started.elapsed()
    );
    match poll_outcome {
        Err(error) => assert!(
            error.to_string().contains("turn.cancelled")
                || error.to_string().contains("cancelled"),
            "unexpected poll error: {error:#}"
        ),
        Ok(ToolCallExecutionOutcome::Completed(RegisteredToolCallAppOutcome::Executed(
            executed,
        ))) => assert!(
            executed.tool_result_message.content.contains("cancelled"),
            "unexpected poll outcome: {}",
            executed.tool_result_message.content
        ),
        Ok(other) => panic!("unexpected poll outcome: {other:?}"),
    }

    // 2. native.shell.cancel(wait_secs=10) must still trigger the child cancel
    //    token AND yield promptly when the turn cancels during the wait window.
    let cancel_registry = TurnCancellationRegistry::new(4);
    let task_cancel = new_task(&fixture).await?;
    let cancel_turn = cancel_registry.register(
        TurnKey {
            session_id: session_id.clone(),
            turn_id: task_cancel.turn_id.clone(),
        },
        task_cancel.task_id.0.to_string(),
    )?;
    let cancel_turn_token = cancel_turn.cancellation_token();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        cancel_turn_token.cancel();
    });
    let cancel_started = std::time::Instant::now();
    let cancel_outcome = fixture
        .service
        .execute_model_requested_tool_call(ExecuteToolCallInput {
            turn_context: cancel_turn,
            session: fixture.session.clone(),
            task: task_cancel,
            tool_call: ModelToolCall {
                tool_call_id: "call-cancel-turn-cancel".to_owned(),
                tool_name: "native.shell.cancel".to_owned(),
                arguments_json: json!({"handle_id": handle_id, "wait_secs": 10}).to_string(),
            },
            sequence_start: 1,
            completion_mode: "tool_prompt".to_owned(),
            approval_source: zen_agent_domain::ApprovalSource::ExistingClient,
            visible_tool_names: None,
            provider_callable_tool_names: None,
        })
        .await;
    assert!(
        runtime.cancel_token().is_cancelled(),
        "cancel tool must still signal the handle cancel token even when the turn cancels"
    );
    assert!(
        cancel_started.elapsed() < Duration::from_secs(2),
        "cancel blocked past turn cancellation: {:?}",
        cancel_started.elapsed()
    );
    match cancel_outcome {
        Err(error) => assert!(
            error.to_string().contains("turn.cancelled")
                || error.to_string().contains("cancelled"),
            "unexpected cancel error: {error:#}"
        ),
        Ok(ToolCallExecutionOutcome::Completed(RegisteredToolCallAppOutcome::Executed(
            executed,
        ))) => assert!(
            executed.tool_result_message.content.contains("cancelled"),
            "unexpected cancel outcome: {}",
            executed.tool_result_message.content
        ),
        Ok(other) => panic!("unexpected cancel outcome: {other:?}"),
    }
    Ok(())
}
