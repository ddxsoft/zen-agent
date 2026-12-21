use std::path::PathBuf;
use std::sync::Arc;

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
    ApprovalScope, ApprovalTtlPolicy, BackendGeneration, BackendHealth, ExecutionOrigin, ExecPolicy,
    PersonalBudgetLimit, SandboxAttestation, SessionAuthorityRestriction, SessionId,
    SessionLifecycleState, SessionRecord, TaskId, TaskLifecycleState, TaskRecord, ToolCallId,
    ToolCallLifecycleState, ToolCallRecord, ToolSpec, UserId,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ApprovalDecision, DecideScopedApprovalCommand,
    ProgramOutputArtifactPort, SessionStorePort, TaskStorePort, ToolCallStorePort,
};

use crate::app::opaque_shell_admission::{
    prepare_opaque_shell, shell_approval_display_command, OpaqueShellBuildContext,
};
use crate::app::scoped_approval_handoff::{
    ScopedApprovalAdmission, ScopedApprovalHandoff, ScopedApprovalHandoffInput,
};
use crate::app::services::tool::container_dispatcher::process::shell_continuation_admission_ok;
use crate::app::services::tool::ToolService;
use crate::task::workflow::tool_calls::ParsedToolPrompt;

struct Fixture {
    _dir: tempfile::TempDir,
    workspace: PathBuf,
    profile_dir: PathBuf,
    store: SqliteRuntimeStateStore,
    authority: Arc<SqliteApprovalAuthorityStore>,
    handoff: Arc<ScopedApprovalHandoff>,
    ttl: ApprovalTtlPolicy,
    attestation: SandboxAttestation,
    observer_hub: Arc<ProgramExecutionObserverHub>,
    service: ToolService,
    session: SessionRecord,
}

async fn build_fixture(policy: ExecPolicy, with_artifacts: bool) -> Result<Fixture> {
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
    let attestation = match bridge.backend_health().await {
        BackendHealth::Ready(attestation) => attestation,
        BackendHealth::Unavailable(reason) => anyhow::bail!("sandbox unavailable: {reason}"),
    };
    let handoff = Arc::new(ScopedApprovalHandoff::new(authority.clone(), ttl.clone()));
    let output_artifacts: Option<Arc<dyn ProgramOutputArtifactPort>> = with_artifacts
        .then(|| artifacts.clone() as Arc<dyn ProgramOutputArtifactPort>);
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
            execpolicy: Some(Arc::new(policy)),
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
            workspace_id: "ws-reuse".to_owned(),
            authorization_root: workspace.clone(),
            working_directory: workspace.clone(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    Ok(Fixture {
        _dir: dir,
        workspace,
        profile_dir,
        store,
        authority,
        handoff,
        ttl,
        attestation,
        observer_hub,
        service,
        session,
    })
}

fn prompt(input_json: &str, call_id: &str) -> ParsedToolPrompt {
    ParsedToolPrompt {
        requested_tool_name: "native.shell.run".to_owned(),
        input_json: input_json.to_owned(),
        provider_tool_call_id: Some(call_id.to_owned()),
    }
}

async fn new_task(fixture: &Fixture) -> Result<TaskRecord> {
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

async fn shell_spec(fixture: &Fixture) -> Result<ToolSpec> {
    Ok(fixture
        .service
        .resolve_registered_tool(&fixture.session, "native.shell.run", None)
        .await?
        .expect("native.shell.run registration"))
}

async fn approve(fixture: &Fixture, request_id: &str, scope: ApprovalScope) -> Result<()> {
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
            selected_scope: scope,
            actor: "owner".to_owned(),
            note: "approve for v0310 test".to_owned(),
            ttl_policy: fixture.ttl.clone(),
            now: OffsetDateTime::now_utc(),
        })
        .await?;
    Ok(())
}

async fn execute_continuation(fixture: &Fixture, request_id: &str) -> Result<Value> {
    let spec = shell_spec(fixture).await?;
    let continuation = fixture.service.resume_registered_for_test(request_id).await?;
    let (result, candidate) = fixture
        .service
        .execute_scoped_process_continuation_for_test(&spec, continuation, None)
        .await?;
    ensure!(candidate.is_none(), "shell continuation has no output candidate");
    Ok(serde_json::from_str(&result.output_json)?)
}

async fn admit(
    fixture: &Fixture,
    task: &TaskRecord,
    input_json: &str,
    call_id: &str,
) -> Result<(ScopedApprovalAdmission, Option<String>)> {
    fixture
        .service
        .admit_opaque_shell(
            &fixture.session,
            task,
            &prompt(input_json, call_id),
            "tool_prompt",
            "WORKSPACE_SHELL",
            1,
        )
        .await
}

#[tokio::test]
async fn shell_read_only_session_grant_is_reused_within_family_only() -> Result<()> {
    let fixture = build_fixture(ExecPolicy::builtin(), false).await?;
    let task1 = new_task(&fixture).await?;
    let (admission, display) = admit(&fixture, &task1, r#"{"command":"git rev-parse --show-toplevel"}"#, "call-1").await?;
    let snapshot = match admission {
        ScopedApprovalAdmission::Waiting(snapshot) => snapshot,
        _ => panic!("expected waiting for first read-only shell approval"),
    };
    assert!(display.as_deref().unwrap_or("").contains("execpolicy: git_read"));
    assert_eq!(
        snapshot.legal_scopes,
        std::collections::BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session])
    );
    let record = fixture
        .authority
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(&snapshot.request_id)?)
        .await?
        .expect("record");
    assert!(record.legal_scopes.contains(&ApprovalScope::Session));
    approve(&fixture, &snapshot.request_id, ApprovalScope::Session).await?;
    let first = execute_continuation(&fixture, &snapshot.request_id).await?;
    assert_eq!(first["content_trust"], "untrusted_external_tool_output");
    assert_eq!(first["execpolicy_family"], "git_read");

    // Same family (git_read) reuses the Session grant without a new prompt.
    let task2 = new_task(&fixture).await?;
    let (second, display2) = admit(&fixture, &task2, r#"{"command":"git rev-parse --is-inside-work-tree"}"#, "call-2").await?;
    let continuation = match second {
        ScopedApprovalAdmission::Reusable(continuation) => continuation,
        ScopedApprovalAdmission::Waiting(_) => panic!("same-family read must reuse the grant"),
    };
    assert!(display2.as_deref().unwrap_or("").contains("execpolicy: git_read"));
    let spec = shell_spec(&fixture).await?;
    let (result, candidate) = fixture
        .service
        .execute_scoped_process_continuation_for_test(&spec, continuation, None)
        .await?;
    assert!(candidate.is_none());
    let reused: Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(reused["content_trust"], "untrusted_external_tool_output");
    assert_eq!(reused["execpolicy_family"], "git_read");

    // A different family still prompts.
    let task3 = new_task(&fixture).await?;
    let (other_family, _) = admit(&fixture, &task3, r#"{"command":"pwd"}"#, "call-3").await?;
    assert!(matches!(other_family, ScopedApprovalAdmission::Waiting(_)));

    // Writes stay OpaqueShell with Once-only approval.
    let task4 = new_task(&fixture).await?;
    let (write, write_display) = admit(
        &fixture,
        &task4,
        r#"{"command":"git commit -m x"}"#,
        "call-4",
    )
    .await?;
    let write_snapshot = match write {
        ScopedApprovalAdmission::Waiting(snapshot) => snapshot,
        _ => panic!("write must wait for approval"),
    };
    assert_eq!(
        write_snapshot.legal_scopes,
        std::collections::BTreeSet::from([ApprovalScope::Once])
    );
    assert!(!write_display
        .as_deref()
        .unwrap_or("")
        .contains("classification: read"));
    Ok(())
}

#[tokio::test]
async fn execpolicy_digest_change_invalidates_session_grant() -> Result<()> {
    let fixture = build_fixture(ExecPolicy::builtin(), false).await?;
    let task1 = new_task(&fixture).await?;
    let (first, _) = admit(&fixture, &task1, r#"{"command":"git rev-parse --show-toplevel"}"#, "call-1").await?;
    let snapshot = match first {
        ScopedApprovalAdmission::Waiting(snapshot) => snapshot,
        _ => panic!("expected waiting"),
    };
    approve(&fixture, &snapshot.request_id, ApprovalScope::Session).await?;

    let mut changed_policy = ExecPolicy::builtin();
    changed_policy.rules.retain(|rule| rule.family != "fs_inspect");
    let task2 = new_task(&fixture).await?;
    let context = OpaqueShellBuildContext {
        workspace_id: fixture.session.workspace_id.clone(),
        session_id: fixture.session.session_id.0.to_string(),
        task_id: task2.task_id.0.to_string(),
        authorization_root: fixture.workspace.clone(),
        origin: ExecutionOrigin::LocalInteractive,
        attestation: fixture.attestation.clone(),
        execpolicy: Some(Arc::new(changed_policy)),
        ttl_policy: fixture.ttl.clone(),
        now: OffsetDateTime::now_utc(),
        path_probe: None,
        team_enforced: false,
    };
    let prepared = prepare_opaque_shell(r#"{"command":"git rev-parse --is-inside-work-tree"}"#, context)?;
    assert!(prepared.execpolicy_family.is_some());
    let ingress = crate::session::api::TrustedIngressContext::from_session_restriction(
        SessionAuthorityRestriction::LocalCapable,
    );
    let admission = fixture
        .handoff
        .admit(ScopedApprovalHandoffInput {
            ingress,
            plan: prepared.plan,
            exec: prepared.exec,
            staging_spec: prepared.staging_spec,
            turn_id: task2.turn_id.clone(),
            tool_call_id: "call-digest".to_owned(),
            input_json: r#"{"command":"git rev-parse --is-inside-work-tree"}"#.to_owned(),
            completion_mode: "tool_prompt".to_owned(),
            sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
            estimated_tool_units: 1,
            execution_summary_override: None,
            reusable_candidate: prepared.reusable_candidate,
            reusable_coverage: prepared.reusable_coverage,
            now: OffsetDateTime::now_utc(),
        })
        .await?;
    assert!(
        matches!(admission, ScopedApprovalAdmission::Waiting(_)),
        "a changed execpolicy digest must require fresh approval"
    );
    Ok(())
}

#[tokio::test]
async fn shell_read_only_repeat_without_repeat_reason_is_allowed_but_opaque_repeat_still_requires_it(
) -> Result<()> {
    let fixture = build_fixture(ExecPolicy::builtin(), false).await?;
    let task_read = new_task(&fixture).await?;
    let task_opaque = new_task(&fixture).await?;
    let now = OffsetDateTime::now_utc();
    for (task, input) in [
        (
            &task_read,
            r#"{"command":"git rev-parse --show-toplevel"}"#,
        ),
        (
            &task_opaque,
            r#"{"command":"cargo build"}"#,
        ),
    ] {
        fixture
            .store
            .create_tool_call(ToolCallRecord {
                tool_call_id: ToolCallId(Uuid::new_v4()),
                task_id: task.task_id.clone(),
                session_id: fixture.session.session_id.clone(),
                tool_name: "native.shell.run".to_owned(),
                input_json: input.to_owned(),
                lifecycle_state: ToolCallLifecycleState::Succeeded,
                output_json: Some(
                    r#"{"exit_code":0,"timed_out":false,"stdout_truncated":false,"stderr_truncated":false}"#
                        .to_owned(),
                ),
                created_at: now,
                updated_at: now,
            })
            .await?;
    }

    let read_outcome = fixture
        .service
        .execute_registered_tool_request(
            None,
            fixture.session.clone(),
            task_read.clone(),
            prompt(r#"{"command":"git rev-parse --show-toplevel"}"#, "call-read"),
            1,
            "tool_prompt".to_owned(),
            zen_agent_domain::ApprovalSource::ExistingClient,
        )
        .await?;
    let debug = format!("{read_outcome:?}");
    assert!(
        debug.contains("WaitingApproval"),
        "read-only repeat must proceed to approval instead of duplicate skip: {debug}"
    );

    let opaque_outcome = fixture
        .service
        .execute_registered_tool_request(
            None,
            fixture.session.clone(),
            task_opaque.clone(),
            prompt(r#"{"command":"cargo build"}"#, "call-opaque"),
            1,
            "tool_prompt".to_owned(),
            zen_agent_domain::ApprovalSource::ExistingClient,
        )
        .await?;
    assert!(matches!(
        opaque_outcome,
        crate::app::core_types::ToolCallExecutionOutcome::Completed(_)
    ));
    let stored = fixture
        .store
        .list_task_tool_calls(&task_opaque.task_id)
        .await?;
    assert!(
        stored
            .iter()
            .any(|record| record
                .output_json
                .as_deref()
                .is_some_and(|output| output.contains("shell.duplicate_successful_command"))),
        "opaque repeat without repeat_reason must still be skipped as duplicate"
    );
    Ok(())
}

#[tokio::test]
async fn shell_file_read_uses_once_only_approval_and_offloads_output() -> Result<()> {
    let fixture = build_fixture(ExecPolicy::builtin(), true).await?;
    let mut payload = String::new();
    while payload.len() < 100 * 1024 {
        payload.push_str("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n");
    }
    std::fs::write(fixture.workspace.join("payload.txt"), payload)?;
    let command = if cfg!(windows) {
        "type payload.txt"
    } else {
        "cat payload.txt"
    };
    let task = new_task(&fixture).await?;
    let input_json = serde_json::json!({ "command": command }).to_string();
    let (admission, display) = admit(&fixture, &task, &input_json, "call-offload").await?;
    let snapshot = match admission {
        ScopedApprovalAdmission::Waiting(snapshot) => snapshot,
        _ => panic!("expected waiting"),
    };
    assert!(!display.as_deref().unwrap_or("").contains("classification: read"));
    approve(&fixture, &snapshot.request_id, ApprovalScope::Once).await?;
    let output = execute_continuation(&fixture, &snapshot.request_id).await?;
    assert_eq!(output["exit_code"], 0, "{output}");
    assert_eq!(output["content_trust"], "untrusted_external_tool_output");
    assert!(output["execpolicy_family"].is_null());
    let artifacts = output["output_artifacts"]
        .as_object()
        .expect("output_artifacts");
    assert!(artifacts["artifact_id"]
        .as_str()
        .unwrap_or("")
        .starts_with("shell_"));
    assert!(artifacts["stdout_bytes"].as_u64().unwrap_or(0) > 32 * 1024);
    let session_id = fixture.session.session_id.0.to_string();
    let artifact_path = fixture
        .profile_dir
        .join("runtime-outputs")
        .join(&fixture.session.workspace_id)
        .join(&session_id)
        .join(format!(
            "{}.stdout",
            artifacts["artifact_id"].as_str().unwrap()
        ));
    assert!(artifact_path.is_file(), "{}", artifact_path.display());
    let stored = std::fs::read_to_string(&artifact_path)?;
    assert!(stored.len() > 32 * 1024);
    assert!(stored.contains("0123456789abcdef"));
    Ok(())
}

/// v0.31.2 review issue 1 regression: the production shell continuation path
/// must register the `ProgramExecutionObserverHub` entry with the turn
/// cancellation token itself (no manual observer setup in the test), so
/// cancelling a running native shell takes the coordinator's cooperative
/// interrupt path and returns the graceful `interrupted` result instead of
/// stalling until the activation grace expires (`StartAmbiguous`).
#[tokio::test]
async fn cancelled_shell_continuation_gracefully_interrupts_without_manual_observer() -> Result<()> {
    use crate::session::cancellation::{TurnCancellationRegistry, TurnKey};

    let fixture = build_fixture(ExecPolicy::builtin(), false).await?;
    let task = new_task(&fixture).await?;
    // The shell runs in the workspace root, so a relative witness path avoids
    // Windows `cmd /C` quoting issues with absolute paths.
    let witness = fixture.workspace.join("cancel-witness.txt");
    let command = if cfg!(windows) {
        "echo PARTIAL-READY & echo ready> cancel-witness.txt & ping -n 30 127.0.0.1 >nul"
            .to_owned()
    } else {
        "printf 'PARTIAL-READY\\n'; printf ready > cancel-witness.txt; sleep 30".to_owned()
    };
    let input_json = serde_json::json!({ "command": command }).to_string();
    let (admission, _) = admit(&fixture, &task, &input_json, "call-cancel").await?;
    let snapshot = match admission {
        ScopedApprovalAdmission::Waiting(snapshot) => snapshot,
        _ => panic!("expected waiting approval for a write shell command"),
    };
    approve(&fixture, &snapshot.request_id, ApprovalScope::Once).await?;
    let spec = shell_spec(&fixture).await?;
    let continuation = fixture.service.resume_registered_for_test(&snapshot.request_id).await?;

    let registry = TurnCancellationRegistry::new(4);
    let context = registry.register(
        TurnKey {
            session_id: fixture.session.session_id.0.to_string(),
            turn_id: "turn-shell-cancel".to_owned(),
        },
        task.task_id.0.to_string(),
    )?;
    let token = context.cancellation_token();

    let dispatch = fixture
        .service
        .execute_scoped_process_continuation_for_test(&spec, continuation, Some(&context));
    tokio::pin!(dispatch);
    let cancel_once_child_started = async {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !witness.is_file() {
            assert!(
                std::time::Instant::now() < deadline,
                "shell child never started"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        token.cancel();
    };
    tokio::select! {
        result = &mut dispatch => {
            panic!(
                "shell continuation finished before cancellation: {:?}",
                result.map(|(output, _)| output.output_json)
            );
        }
        _ = cancel_once_child_started => {}
    }
    let (result, candidate) = tokio::time::timeout(std::time::Duration::from_secs(20), dispatch)
        .await
        .expect("cancelled shell continuation must return within the graceful interrupt window")?;
    assert!(candidate.is_none());
    let output: Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["interrupted"], true, "{output}");
    assert_eq!(output["timed_out"], false, "{output}");
    assert!(
        output["stdout"]
            .as_str()
            .unwrap_or("")
            .contains("PARTIAL-READY"),
        "pre-cancel output was lost during cooperative interrupt: {output}"
    );
    assert!(
        fixture.observer_hub.is_empty(),
        "observer registration must be released after the continuation returns"
    );
    Ok(())
}

#[test]
fn shell_read_only_continuation_rejects_tampered_tool_name_or_operation() {
    use zen_agent_domain::{BackendKind, ProcessOperationKind};
    assert!(shell_continuation_admission_ok(
        "native.shell.run",
        "native.shell.run:git_read:read",
        ProcessOperationKind::ShellReadOnly,
        BackendKind::WindowsNative
    ));
    for (tool_spec, plan_tool_name) in [
        ("native.shell.run", "native.shell.run:git_read"),
        ("native.shell.run", "native.shell.run:git_read:write"),
        ("native.shell.run", "native.shell.run:Bad:read"),
        ("native.shell.run", "native.shell.run::read"),
        ("native.shell.run", "native.shell.run:"),
        ("native.program.run", "native.shell.run:git_read:read"),
    ] {
        assert!(
            !shell_continuation_admission_ok(
                tool_spec,
                plan_tool_name,
                ProcessOperationKind::ShellReadOnly,
                BackendKind::WindowsNative
            ),
            "tampered tool name must be rejected: {tool_spec} / {plan_tool_name}"
        );
    }
    for (operation, tool_spec, plan_tool_name, backend) in [
        (
            ProcessOperationKind::OpaqueShell,
            "native.shell.run",
            "native.shell.run:git_read:read",
            BackendKind::WindowsNative,
        ),
        (
            ProcessOperationKind::ShellReadOnly,
            "native.shell.run",
            "native.shell.run",
            BackendKind::WindowsNative,
        ),
        (
            ProcessOperationKind::ShellReadOnly,
            "native.shell.run",
            "native.shell.run:git_read:read",
            BackendKind::Docker,
        ),
    ] {
        assert!(
            !shell_continuation_admission_ok(tool_spec, plan_tool_name, operation, backend),
            "tampered operation/backend must be rejected: {operation:?} {backend:?}"
        );
    }
    let digest = ExecPolicy::builtin().digest();
    let display = shell_approval_display_command(
        r#"{"command":"git rev-parse --show-toplevel","cwd_relative":"pkg/sub"}"#,
        Some("git_read"),
        Some(&digest),
    )
    .expect("display");
    assert!(display.contains("cwd_relative: pkg/sub"), "{display}");
    assert!(display.contains("execpolicy: git_read"), "{display}");
    let prefix: String = digest.as_str().chars().take(19).collect();
    assert!(display.contains(&prefix), "{display}");
    let opaque = shell_approval_display_command(
        r#"{"command":"git commit -m x"}"#,
        None,
        Some(&digest),
    )
    .expect("opaque display");
    assert!(!opaque.contains("execpolicy:"), "{opaque}");
}
