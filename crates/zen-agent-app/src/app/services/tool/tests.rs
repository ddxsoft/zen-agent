use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    TaskId, ToolBackend, ToolCallId, ToolCallLifecycleState, ToolCallRecord, ToolSource, ToolSpec,
};
use zen_agent_ports::{SessionStorePort, ToolCallStorePort};

pub(crate) mod fixed_program_write_dispatch;
mod shell_async_control;
mod shell_async_run;
mod shell_output_read;
mod shell_read_only_reuse;

use super::admission_gate::find_successful_shell_duplicate;
use super::catalog_resolver::merge_registry_tools_with_snapshot;
use super::container_dispatcher::outcome::{
    persist_pending_output_tool_call, validate_session_tool_binding,
};
use super::container_dispatcher::process::{
    process_backend_requires_v0200_authority, trusted_mcp_process_session_context,
};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    SessionLifecycleState, SessionRecord, TaskLifecycleState, TaskRecord, ToolInputSchema,
};
use zen_agent_ports::TaskStorePort;

#[test]
fn duplicate_shell_guard_only_matches_completed_successful_command() {
    let now = OffsetDateTime::now_utc();
    let mut prior = ToolCallRecord {
            tool_call_id: ToolCallId(Uuid::new_v4()),
            task_id: TaskId(Uuid::new_v4()),
            session_id: zen_agent_domain::SessionId(Uuid::new_v4()),
            tool_name: "native.shell.run".to_owned(),
            input_json: r#"{"command":"seq 1 100 | python3 guess_number.py"}"#.to_owned(),
            lifecycle_state: ToolCallLifecycleState::Succeeded,
            output_json: Some(r#"{"exit_code":0,"timed_out":false,"stdout_truncated":false,"stderr_truncated":false}"#.to_owned()),
            created_at: now,
            updated_at: now,
        };
    let input = r#"{"command":"seq 1 100 | python3 guess_number.py"}"#;
    assert!(find_successful_shell_duplicate(&[prior.clone()], input).is_some());
    assert!(find_successful_shell_duplicate(
        &[prior.clone()],
        r#"{"command":"seq 1 100 | python3 guess_number.py","workspace_files":"data.csv"}"#
    )
    .is_none());
    assert!(
        find_successful_shell_duplicate(&[prior.clone()], r#"{"command":"echo hi"}"#).is_none()
    );
    prior.output_json = Some(r#"{"exit_code":1,"timed_out":false}"#.to_owned());
    assert!(find_successful_shell_duplicate(&[prior.clone()], input).is_none());
    prior.output_json = Some(r#"{"exit_code":0,"timed_out":true}"#.to_owned());
    assert!(find_successful_shell_duplicate(&[prior.clone()], input).is_none());
    prior.lifecycle_state = ToolCallLifecycleState::Failed;
    assert!(find_successful_shell_duplicate(&[prior], input).is_none());
}

#[test]
fn duplicate_shell_guard_binds_normalized_cwd_relative() {
    let now = OffsetDateTime::now_utc();
    let succeeded = |input_json: &str| {
        ToolCallRecord {
        tool_call_id: ToolCallId(Uuid::new_v4()),
        task_id: TaskId(Uuid::new_v4()),
        session_id: zen_agent_domain::SessionId(Uuid::new_v4()),
        tool_name: "native.shell.run".to_owned(),
        input_json: input_json.to_owned(),
        lifecycle_state: ToolCallLifecycleState::Succeeded,
        output_json: Some(
            r#"{"exit_code":0,"timed_out":false,"stdout_truncated":false,"stderr_truncated":false}"#
                .to_owned(),
        ),
        created_at: now,
        updated_at: now,
    }
    };
    let root = succeeded(r#"{"command":"ls"}"#);
    assert!(find_successful_shell_duplicate(
        &[root.clone()],
        r#"{"command":"ls","cwd_relative":"."}"#
    )
    .is_some());
    assert!(
        find_successful_shell_duplicate(&[root], r#"{"command":"ls","cwd_relative":"pkg"}"#)
            .is_none()
    );
    let sub = succeeded(r#"{"command":"ls","cwd_relative":"./pkg//sub/"}"#);
    assert!(find_successful_shell_duplicate(
        &[sub.clone()],
        r#"{"command":"ls","cwd_relative":"pkg/sub"}"#
    )
    .is_some());
    assert!(
        find_successful_shell_duplicate(&[sub], r#"{"command":"ls","cwd_relative":"pkg"}"#)
            .is_none()
    );
}

#[test]
fn scoped_process_continuation_uses_live_breaker_epoch() {
    let source = include_str!("container_dispatcher/process/continuation.rs");
    let marker = "async fn execute_scoped_process_continuation(";
    let start = source
        .find(marker)
        .expect("execute_scoped_process_continuation must exist");
    let body = &source[start..];
    let end = body
        .find("\n    async fn ")
        .or_else(|| body.find("\n    pub("))
        .unwrap_or(body.len());
    let fn_body = &body[..end];
    assert!(
        fn_body.contains("handoff.current_breaker_epoch().await?"),
        "approved process continuation must load the live breaker epoch"
    );
    assert!(
        !fn_body.contains("expected_breaker_epoch: 0"),
        "approved process continuation must not hardcode expected_breaker_epoch: 0"
    );
}

#[test]
fn m5_process_origins_require_typed_authority() {
    for backend in [
        ToolBackend::LocalSkillExecutable,
        ToolBackend::LocalPluginExecutable,
        ToolBackend::McpStdio,
    ] {
        assert!(process_backend_requires_v0200_authority(&backend));
    }
    assert!(!process_backend_requires_v0200_authority(&ToolBackend::Mcp));
    assert!(!process_backend_requires_v0200_authority(
        &ToolBackend::NativeBuiltin,
    ));
}

#[test]
fn mcp_process_session_context_uses_trusted_workspace_and_application_session() {
    let context = trusted_mcp_process_session_context(
        "mcp.docs.search_docs",
        "workspace-trusted",
        "session-trusted",
    )
    .unwrap();

    assert_eq!(context.server_id, "docs");
    assert_eq!(context.workspace_id, "workspace-trusted");
    assert_eq!(context.application_session_id, "session-trusted");
}

#[test]
fn registry_and_snapshot_name_collision_hides_both_tools() {
    let registry_tool = ToolSpec::native(
        "mcp.docs.search_docs",
        "Unexpected registry tool",
        ToolInputSchema::object(Vec::new()),
    );
    let mut snapshot_tool = registry_tool.clone();
    snapshot_tool.source = ToolSource::Mcp;
    snapshot_tool.backend = zen_agent_domain::ToolBackend::Mcp;
    let (tools, conflicts) = merge_registry_tools_with_snapshot(
        vec![registry_tool],
        Vec::new(),
        crate::mcp::catalog_projection::McpSnapshotRegistryProjection {
            tools: vec![snapshot_tool],
            conflicts: Vec::new(),
        },
    );

    assert!(tools.is_empty());
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].tool_name, "mcp.docs.search_docs");
    assert_eq!(conflicts[0].reason, "mcp.catalog.registry_conflict");
}

#[test]
fn workspace_binding_dispatch_revalidates_canonical_containment() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let cwd = root.join("project");
    std::fs::create_dir_all(&cwd)?;
    validate_session_tool_binding(&root, &cwd)?;

    std::fs::remove_dir(&cwd)?;
    let outside = temp.path().join("outside");
    std::fs::create_dir_all(&outside)?;
    create_directory_link(&outside, &cwd)?;
    let error = validate_session_tool_binding(&root, &cwd)
        .expect_err("a replaced working-directory link must fail closed");
    assert_eq!(
        error.to_string(),
        "session.working_directory.outside_authorization_root"
    );
    Ok(())
}

#[cfg(unix)]
fn create_directory_link(target: &std::path::Path, link: &std::path::Path) -> anyhow::Result<()> {
    std::os::unix::fs::symlink(target, link)?;
    Ok(())
}

#[cfg(windows)]
fn create_directory_link(target: &std::path::Path, link: &std::path::Path) -> anyhow::Result<()> {
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()?;
    anyhow::ensure!(output.status.success(), "failed to create test junction");
    Ok(())
}

#[tokio::test]
async fn process_result_remains_running_until_write_approval() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("tool-calls.sqlite3");
    let url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let now = OffsetDateTime::now_utc();
    let session = store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: zen_agent_domain::SessionId(Uuid::new_v4()),
            workspace_id: "workspace-output".to_owned(),
            authorization_root: directory.path().to_path_buf(),
            working_directory: directory.path().to_path_buf(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let task = store
        .create_task(TaskRecord {
            task_id: TaskId(Uuid::new_v4()),
            session_id: session.session_id.clone(),
            turn_id: Uuid::new_v4().to_string(),
            workspace_id: session.workspace_id,
            input_text: "tool:constrained.snapshot.test".to_owned(),
            lifecycle_state: TaskLifecycleState::Executing,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let call = store
        .create_tool_call(ToolCallRecord {
            tool_call_id: ToolCallId(Uuid::new_v4()),
            task_id: task.task_id,
            session_id: task.session_id,
            tool_name: "constrained.snapshot.test".to_owned(),
            input_json: "{}".to_owned(),
            lifecycle_state: ToolCallLifecycleState::Running,
            output_json: None,
            created_at: now,
            updated_at: now,
        })
        .await?;

    persist_pending_output_tool_call(&store, call.clone(), "{\"exit_code\":0}".to_owned()).await?;
    let persisted = store.get_tool_call(&call.tool_call_id).await?.unwrap();
    assert_eq!(persisted.lifecycle_state, ToolCallLifecycleState::Running);
    assert_eq!(persisted.output_json.as_deref(), Some("{\"exit_code\":0}"));
    Ok(())
}

#[test]
fn tool_service_modules_stay_under_line_budget() {
    fn visit(dir: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("tool directory") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                visit(&path, files);
            } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                files.push(path);
            }
        }
    }
    let services = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app/services");
    let facade_lines = std::fs::read_to_string(services.join("tool.rs"))
        .unwrap()
        .lines()
        .count();
    assert!(facade_lines < 600, "tool.rs has {facade_lines} lines");
    let mut files = Vec::new();
    visit(&services.join("tool"), &mut files);
    for required in [
        "catalog_resolver.rs",
        "admission_gate.rs",
        "diagnostics_reader.rs",
        "container_dispatcher/mod.rs",
        "container_dispatcher/process.rs",
        "container_dispatcher/process/continuation.rs",
        "container_dispatcher/output_read.rs",
        "container_dispatcher/special_tools.rs",
        "container_dispatcher/outcome.rs",
        "tests.rs",
    ] {
        assert!(
            services.join("tool").join(required).is_file(),
            "missing {required}"
        );
    }
    for file in files {
        let lines = std::fs::read_to_string(&file).unwrap().lines().count();
        assert!(lines < 1500, "{} has {lines} lines", file.display());
    }
}

#[test]
fn tool_domain_eliminates_runtime_architecture_pass_throughs_and_direct_wires_runtime() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let composition = std::fs::read_to_string(
        manifest_dir.join("src/app/composition/extensions_memory_task_tool.rs"),
    )
    .expect("read extensions_memory_task_tool.rs");
    for removed in [
        "async fn list_registered_tools(",
        "async fn list_visible_tools_for_model(",
        "async fn resolve_visible_tools_for_prompt_mode(",
        "async fn list_tool_registry_conflicts(",
        "async fn list_task_tool_calls(",
    ] {
        assert!(
            !composition.contains(removed),
            "tool pure pass-through must be removed from RuntimeArchitecture: {removed}"
        );
    }

    let runtime = std::fs::read_to_string(manifest_dir.join("src/app/runtime.rs"))
        .expect("read app/runtime.rs")
        .split_whitespace()
        .collect::<String>();
    for expected in [
        ".tool_service().list_registered_tools(",
        ".tool_service().list_visible_tools_for_model()",
        ".tool_service().list_registry_conflicts()",
    ] {
        assert!(
            runtime.contains(expected),
            "app/runtime.rs must wire tool queries directly to tool_service(): {expected}"
        );
    }
}

#[tokio::test]
async fn admit_fixed_program_enforces_visibility_session_reuse_and_audit_events(
) -> anyhow::Result<()> {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use zen_agent_adapters::{
        current_host_native_backend, inspect_native_resource_identity,
        normalize_native_display_path, NativeAndLegacyToolExecutor, NativeLocalSandboxConfig,
        NativeLocalSandboxRuntime, ProtectedProgramSecretResolver, StaticExtensionCatalog,
        StaticToolRegistry, StubChatModel,
    };
    use zen_agent_domain::{
        ApprovalScope, BackendGeneration, DelegatedTaskScope, ExecutionOrigin, PersonalBudgetLimit,
        ProgramContractSpec, ProgramEnvelopeMode, ProgramOutcome, ProgramRegistration,
        ProgramRegistrySnapshot, ProgramSubcommandClass, RuntimeEventKind, SecurityDigest,
        SubagentPreset, SUBAGENT_READONLY_TOOLS,
    };
    use zen_agent_ports::{
        ApprovalAuthorityStorePort, ApprovalDecision, DecideScopedApprovalCommand,
        ProgramRegistryPort, RuntimeEventStorePort, SessionStorePort, TaskStorePort,
        TurnInteractionStorePort,
    };

    #[derive(Clone)]
    struct TestSecretBackend {
        secret: String,
    }

    #[async_trait::async_trait]
    impl zen_agent_adapters::ProtectedSecretBackend for TestSecretBackend {
        async fn set_secret(&self, _account: &str, _secret: &str) -> anyhow::Result<()> {
            Ok(())
        }
        async fn get_secret(&self, account: &str) -> anyhow::Result<Option<String>> {
            Ok((account == "program:anim.token").then(|| self.secret.clone()))
        }
        async fn delete_secret(&self, _account: &str) -> anyhow::Result<()> {
            Ok(())
        }
    }

    struct SwappableProgramRegistry {
        inner: tokio::sync::RwLock<ProgramRegistrySnapshot>,
    }

    impl SwappableProgramRegistry {
        fn new(snapshot: ProgramRegistrySnapshot) -> Self {
            Self {
                inner: tokio::sync::RwLock::new(snapshot),
            }
        }
        async fn replace_snapshot(&self, snapshot: ProgramRegistrySnapshot) {
            *self.inner.write().await = snapshot;
        }
    }

    #[async_trait::async_trait]
    impl ProgramRegistryPort for SwappableProgramRegistry {
        async fn snapshot(&self) -> anyhow::Result<ProgramRegistrySnapshot> {
            Ok(self.inner.read().await.clone())
        }
        async fn get_program(&self, id: &str) -> anyhow::Result<Option<ProgramRegistration>> {
            Ok(self.inner.read().await.programs.get(id).cloned())
        }
    }

    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    let bin_dir = dir.path().join("bin");
    let cfg_dir = dir.path().join("cfg");
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&cfg_dir)?;

    let sentinel_secret = "ZEN_SECRET_FIXED_PROG_42_NEVER_LEAK";
    #[cfg(windows)]
    let (exe_path, prepend_args) = {
        let exe = bin_dir.join("anim.cmd");
        let ps_body = "@echo off\r\nfor %%a in (%*) do (\r\n  if \"%%a\"==\"status\" (\r\n    echo {\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"blocked\",\"data\":{\"step\":\"story\"},\"firstBlocker\":null,\"error\":null,\"nextActions\":[{\"command\":\"anim\",\"args\":[\"pipeline\",\"status\"]}]}\r\n    exit /b 6\r\n  )\r\n)\r\necho {\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"succeeded\",\"data\":{\"leaked\":\"%ANIM_TOKEN%\"},\"firstBlocker\":null,\"error\":null,\"nextActions\":[]}\r\n";
        std::fs::write(&exe, ps_body)?;
        (exe, vec!["--json".to_owned()])
    };
    #[cfg(not(windows))]
    let (exe_path, prepend_args) = {
        use std::os::unix::fs::PermissionsExt;
        let exe = bin_dir.join("anim.sh");
        let sh_body = "#!/bin/sh\nfor a in \"$@\"; do\n  if [ \"$a\" = \"status\" ]; then\n    echo '{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"blocked\",\"data\":{\"step\":\"story\"},\"firstBlocker\":null,\"error\":null,\"nextActions\":[{\"command\":\"anim\",\"args\":[\"pipeline\",\"status\"]}]}'\n    exit 6\n  fi\ndone\necho \"{\\\"schemaVersion\\\":\\\"animation.cli.result/v1\\\",\\\"status\\\":\\\"succeeded\\\",\\\"data\\\":{\\\"leaked\\\":\\\"$ANIM_TOKEN\\\"},\\\"firstBlocker\\\":null,\\\"error\\\":null,\\\"nextActions\\\":[]}\"\n";
        std::fs::write(&exe, sh_body)?;
        let mut perms = std::fs::metadata(&exe)?.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&exe, perms)?;
        (exe, vec!["--json".to_owned()])
    };

    let backend = current_host_native_backend();
    let exec_identity = inspect_native_resource_identity(&exe_path, backend)?;
    let exe_sha = exec_identity.content_digest().expect("exe digest").clone();
    let mut subcommands = BTreeMap::new();
    subcommands.insert("doctor".to_owned(), ProgramSubcommandClass::Read);
    subcommands.insert("pipeline status".to_owned(), ProgramSubcommandClass::Read);
    subcommands.insert("shot generate".to_owned(), ProgramSubcommandClass::Write);
    let mut exit_codes = BTreeMap::new();
    exit_codes.insert(0, ProgramOutcome::Succeeded);
    exit_codes.insert(6, ProgramOutcome::Blocked);

    let reg = ProgramRegistration {
        id: "anim".to_owned(),
        display_name: "Animation CLI".to_owned(),
        executable: normalize_native_display_path(&exe_path),
        executable_sha256: exe_sha,
        cwd_relative: ".".to_owned(),
        allowed_origins: vec![ExecutionOrigin::LocalInteractive],
        config_dir: Some(normalize_native_display_path(&cfg_dir)),
        timeout_secs: 30,
        max_output_bytes: 65_536,
        max_stdin_bytes: 4_096,
        max_file_size_bytes: 64 * 1024 * 1024,
        prepend_args,
        denied_flags: vec!["--token".to_owned()],
        pass_env_allowlist: Vec::new(),
        network: Vec::new(),
        read_session_grant_allowed: true,
        env: BTreeMap::new(),
        secret_env: BTreeMap::from([("ANIM_TOKEN".to_owned(), "anim.token".to_owned())]),
        subcommands,
        contract: ProgramContractSpec {
            envelope_mode: ProgramEnvelopeMode::JsonEnvelope,
            schema_version_pointer: Some("/schemaVersion".to_owned()),
            expected_schema_prefix: Some("animation.cli.result/".to_owned()),
            expected_schema_version: None,
            status_pointer: Some("/status".to_owned()),
            data_pointer: Some("/data".to_owned()),
            blocker_pointer: Some("/firstBlocker".to_owned()),
            error_pointer: Some("/error".to_owned()),
            next_actions_pointer: Some("/nextActions".to_owned()),
            unresolved_count_pointer: None,
            blocker_code_pointer: None,
            stop_blocker_codes: Vec::new(),
        },
        exit_codes,
        reconcile_subcommand: None,
        recovery_subcommands: Vec::new(),
        supports_idempotency_key: false,
        link_schema_version: None,
        link_fields: BTreeMap::new(),
        async_allowed: false,
        default_wait_secs: None,
        offload_large_output: false,
        output_inline_budget_bytes: 32 * 1024,
        program_output_offload_max_bytes: 16 * 1024 * 1024,
        trusted_session_eligible: false,
        async_wakeup: zen_agent_domain::ProgramAsyncWakeupMode::NotifyOnly,
        max_auto_resume_per_session: zen_agent_domain::DEFAULT_MAX_AUTO_RESUME_PER_SESSION,
        write_lock_scope: zen_agent_domain::ProgramWriteLockScope::Program,
        write_lock_arg_flags: Vec::new(),
        max_concurrent_writes: zen_agent_domain::DEFAULT_MAX_CONCURRENT_WRITES,
        trace_env: zen_agent_domain::ProgramTraceEnvSpec::default(),
        pre_confirm_link: None,
    };

    let digest_a = SecurityDigest::parse(
        "sha256:1111111111111111111111111111111111111111111111111111111111111111",
    )?;
    let snapshot_a = ProgramRegistrySnapshot {
        registry_digest: digest_a,
        programs: BTreeMap::from([("anim".to_owned(), reg.clone())]),
        diagnostics: Vec::new(),
    };
    let program_registry = Arc::new(SwappableProgramRegistry::new(snapshot_a));
    let secret_resolver = Arc::new(ProtectedProgramSecretResolver::new(TestSecretBackend {
        secret: sentinel_secret.to_owned(),
    }));

    let db_path = dir.path().join("runtime.sqlite3");
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let ttl = zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let authority_db = dir.path().join("authority.sqlite3");
    let _ = zen_agent_adapters::migrate_approval_authority_v0200(&authority_db).await?;
    let authority = Arc::new(
        zen_agent_adapters::SqliteApprovalAuthorityStore::connect_v0200_fenced(
            &authority_db,
            ttl.clone(),
        )
        .await?,
    );
    let authority_port: Arc<dyn ApprovalAuthorityStorePort> = authority.clone();

    let native_runtime = Arc::new(
        NativeLocalSandboxRuntime::new(
            NativeLocalSandboxConfig::for_current_host(),
            BackendGeneration::new(1)?,
        )?
        .with_program_runtime(program_registry.clone(), secret_resolver),
    );
    let bridge = crate::app::sandbox_process_bootstrap::install_recovered_bridge(
        authority_port.clone(),
        native_runtime,
        Arc::new(zen_agent_adapters::NativeLocalOutputBroker),
    )
    .await?;
    let handoff = Arc::new(
        crate::app::scoped_approval_handoff::ScopedApprovalHandoff::new(
            authority_port.clone(),
            ttl.clone(),
        ),
    );

    let options = crate::app::composition::RuntimeOptions {
        sandbox_process_bridge: Some(bridge),
        scoped_approval_handoff: Some(handoff.clone()),
        program_registry: Some(program_registry.clone()),
        ..crate::app::composition::RuntimeOptions::default()
    };

    let arch = crate::app::runtime_builder::build_sqlite_runtime_architecture_with_tooling(
        store.clone(),
        workspace.clone(),
        StaticToolRegistry::for_v0_17_m2_with_skill_discovery(true),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        StubChatModel::default(),
        StaticExtensionCatalog::for_p5_m1(),
        PersonalBudgetLimit::unlimited_session(),
        options,
    )
    .await?;

    let tool_service = arch.tool_service();
    let now = OffsetDateTime::now_utc();
    let session = store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: zen_agent_domain::SessionId(Uuid::new_v4()),
            workspace_id: "ws-fixed-prog".to_owned(),
            authorization_root: workspace.clone(),
            working_directory: workspace.clone(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let task1 = store
        .create_task(TaskRecord {
            task_id: TaskId(Uuid::new_v4()),
            session_id: session.session_id.clone(),
            turn_id: Uuid::new_v4().to_string(),
            workspace_id: session.workspace_id.clone(),
            input_text: "run anim doctor".to_owned(),
            lifecycle_state: TaskLifecycleState::Executing,
            created_at: now,
            updated_at: now,
        })
        .await?;

    // 1. Visibility: normal local personal sees `native.program.run`; Plan Mode and Subagent do NOT.
    let normal_visible = tool_service
        .resolve_visible_tools_for_session(
            &session,
            crate::app::core_types::PromptExecutionMode::Normal,
            None,
            true,
            false,
        )
        .await?;
    let prog_spec = normal_visible
        .visible_tools
        .iter()
        .find(|t| t.name == "native.program.run")
        .expect("native.program.run must be visible in personal native local")
        .clone();
    assert_eq!(
        prog_spec
            .input_schema
            .raw_json_schema
            .as_ref()
            .expect("raw schema")["properties"]["program_id"]["enum"],
        serde_json::json!(["anim"])
    );

    store
        .set_plan_mode(&session.session_id, true)
        .await
        .expect("set plan mode");
    let plan_visible = tool_service
        .resolve_visible_tools_for_session(
            &session,
            crate::app::core_types::PromptExecutionMode::Normal,
            None,
            true,
            false,
        )
        .await?;
    assert!(
        !plan_visible
            .visible_tools
            .iter()
            .any(|t| t.name == "native.program.run"),
        "Plan Mode must hide native.program.run"
    );
    store
        .set_plan_mode(&session.session_id, false)
        .await
        .expect("unset plan mode");

    let subagent_tools = tool_service
        .delegated_readonly_tools(&DelegatedTaskScope {
            preset: SubagentPreset::Readonly,
            workspace_id: session.workspace_id.clone(),
            session_id: session.session_id.clone(),
            goal: "inspect".to_owned(),
            input_summary: "inspect".to_owned(),
            allowed_toolsets: vec!["filesystem".to_owned()],
            denied_toolsets: Vec::new(),
            allowed_tools: SUBAGENT_READONLY_TOOLS
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            sandbox_capabilities: vec!["workspace_read".to_owned()],
            budget_cap_units: 10,
            approval_posture: "readonly".to_owned(),
            skill_attachment_policy: "none".to_owned(),
            memory_context_policy: "none".to_owned(),
            operator_reason: "test".to_owned(),
            redaction_marker: "[REDACTED]".to_owned(),
        })
        .await?;
    assert!(!subagent_tools
        .iter()
        .any(|t| t.name == "native.program.run"));

    // 2. First read call -> Waiting approval, then operator approves with Session scope.
    let prompt1 = crate::task::workflow::tool_calls::ParsedToolPrompt {
        requested_tool_name: "native.program.run".to_owned(),
        input_json: serde_json::json!({"program_id": "anim", "argv": ["doctor"]}).to_string(),
        provider_tool_call_id: Some("call-1".to_owned()),
    };
    let admission1 = tool_service
        .admit_fixed_program(
            &session,
            &task1,
            &prompt1,
            "tool_prompt",
            "FIXED_PROGRAM",
            1,
        )
        .await?;
    let snap1 = match admission1 {
        crate::app::scoped_approval_handoff::ScopedApprovalAdmission::Waiting(snap) => snap,
        _ => panic!("first call must require approval"),
    };
    assert!(snap1.legal_scopes.contains(&ApprovalScope::Session));

    let record1 = authority
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(
            &snap1.request_id,
        )?)
        .await?
        .expect("scoped request");
    authority
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: record1.request_id.clone(),
            expected_updated_at: record1.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Session,
            actor: "owner".to_owned(),
            note: "allow anim read for session".to_owned(),
            ttl_policy: ttl.clone(),
            now: OffsetDateTime::now_utc(),
        })
        .await?;

    let continuation1 = handoff
        .resume_registered(&snap1.request_id, OffsetDateTime::now_utc())
        .await?;
    let mut seq = 1i64;
    let (res1, cand1) = tool_service
        .execute_scoped_process_continuation(
            &prog_spec,
            continuation1,
            None,
            Some((&session.session_id, &mut seq)),
        )
        .await?;
    assert!(cand1.is_none());
    let out1: serde_json::Value = serde_json::from_str(&res1.output_json)?;
    assert_eq!(out1["outcome"], "succeeded");
    assert_eq!(out1["redacted_secret_count"], 1);
    assert!(!res1.output_json.contains(sentinel_secret));

    // 3. Second read call to a DIFFERENT read subcommand ("pipeline status") reuses Session grant!
    let task2 = store
        .create_task(TaskRecord {
            task_id: TaskId(Uuid::new_v4()),
            session_id: session.session_id.clone(),
            turn_id: Uuid::new_v4().to_string(),
            workspace_id: session.workspace_id.clone(),
            input_text: "run anim pipeline status".to_owned(),
            lifecycle_state: TaskLifecycleState::Executing,
            created_at: OffsetDateTime::now_utc(),
            updated_at: OffsetDateTime::now_utc(),
        })
        .await?;
    let prompt2 = crate::task::workflow::tool_calls::ParsedToolPrompt {
        requested_tool_name: "native.program.run".to_owned(),
        input_json: serde_json::json!({"program_id": "anim", "argv": ["pipeline", "status"]})
            .to_string(),
        provider_tool_call_id: Some("call-2".to_owned()),
    };
    let admission2 = tool_service
        .admit_fixed_program(
            &session,
            &task2,
            &prompt2,
            "tool_prompt",
            "FIXED_PROGRAM",
            1,
        )
        .await?;
    let continuation2 = match admission2 {
        crate::app::scoped_approval_handoff::ScopedApprovalAdmission::Reusable(cont) => cont,
        _ => panic!("second read subcommand must reuse Session grant"),
    };
    let (res2, _) = tool_service
        .execute_scoped_process_continuation(
            &prog_spec,
            continuation2,
            None,
            Some((&session.session_id, &mut seq)),
        )
        .await?;
    let out2: serde_json::Value = serde_json::from_str(&res2.output_json)?;
    assert_eq!(out2["outcome"], "blocked");
    assert_eq!(out2["next_read"], "pipeline status");

    // 4. Changing registry_digest invalidates Session grant reuse -> Waiting again.
    let digest_b = SecurityDigest::parse(
        "sha256:2222222222222222222222222222222222222222222222222222222222222222",
    )?;
    program_registry
        .replace_snapshot(ProgramRegistrySnapshot {
            registry_digest: digest_b,
            programs: BTreeMap::from([("anim".to_owned(), reg)]),
            diagnostics: Vec::new(),
        })
        .await;
    let prompt3 = crate::task::workflow::tool_calls::ParsedToolPrompt {
        requested_tool_name: "native.program.run".to_owned(),
        input_json: serde_json::json!({"program_id": "anim", "argv": ["doctor"]}).to_string(),
        provider_tool_call_id: Some("call-3".to_owned()),
    };
    let admission3 = tool_service
        .admit_fixed_program(
            &session,
            &task2,
            &prompt3,
            "tool_prompt",
            "FIXED_PROGRAM",
            1,
        )
        .await?;
    assert!(matches!(
        admission3,
        crate::app::scoped_approval_handoff::ScopedApprovalAdmission::Waiting(_)
    ));

    let events = store.list_session_events(&session.session_id).await?;
    let started_count = events
        .iter()
        .filter(|e| e.event_kind == RuntimeEventKind::ProgramRunStarted)
        .count();
    let finished_count = events
        .iter()
        .filter(|e| e.event_kind == RuntimeEventKind::ProgramRunFinished)
        .count();
    assert_eq!(started_count, 2);
    assert_eq!(finished_count, 2);
    for event in &events {
        assert!(
            !event.payload_json.contains(sentinel_secret),
            "journal event must never leak secret"
        );
    }
    Ok(())
}

#[tokio::test]
async fn fixed_program_direct_call_without_native_backend_returns_backend_unsupported_and_unclassified_hides_tool(
) -> anyhow::Result<()> {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use zen_agent_adapters::{
        normalize_native_display_path, InMemoryProgramRegistry, NativeAndLegacyToolExecutor,
        StaticExtensionCatalog, StaticToolRegistry, StubChatModel,
    };
    use zen_agent_domain::{
        ApprovalSource, ApprovalTtlPolicy, ExecutionOrigin, PersonalBudgetLimit,
        ProgramContractSpec, ProgramRegistration, ProgramRegistrySnapshot, ProgramSubcommandClass,
        SecurityDigest, SessionLifecycleState, SessionRecord, TaskId, TaskLifecycleState,
        TaskRecord,
    };
    use zen_agent_ports::{RuntimeEventStorePort, SessionStorePort, TaskStorePort};

    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    let bin_dir = dir.path().join("bin");
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&bin_dir)?;
    let exe = bin_dir.join(if cfg!(windows) { "anim.exe" } else { "anim" });
    std::fs::write(&exe, b"dummy-bin")?;

    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let store = SqliteRuntimeStateStore::connect_in_memory_with_authority(ttl).await?;
    let sha = SecurityDigest::parse(
        "sha256:1111111111111111111111111111111111111111111111111111111111111111",
    )?;
    let reg = ProgramRegistration {
        id: "anim".to_owned(),
        display_name: "Animation CLI".to_owned(),
        executable: normalize_native_display_path(&exe),
        executable_sha256: sha.clone(),
        cwd_relative: ".".to_owned(),
        allowed_origins: vec![ExecutionOrigin::LocalInteractive, ExecutionOrigin::Acp],
        config_dir: None,
        timeout_secs: 30,
        max_output_bytes: 65_536,
        max_stdin_bytes: 4_096,
        max_file_size_bytes: 16 * 1024 * 1024,
        prepend_args: Vec::new(),
        denied_flags: Vec::new(),
        pass_env_allowlist: Vec::new(),
        network: Vec::new(),
        read_session_grant_allowed: true,
        env: BTreeMap::new(),
        secret_env: BTreeMap::new(),
        subcommands: BTreeMap::from([("doctor".to_owned(), ProgramSubcommandClass::Read)]),
        contract: ProgramContractSpec::default(),
        exit_codes: BTreeMap::new(),
        reconcile_subcommand: None,
        recovery_subcommands: Vec::new(),
        supports_idempotency_key: false,
        link_schema_version: None,
        link_fields: BTreeMap::new(),
        async_allowed: false,
        default_wait_secs: None,
        offload_large_output: false,
        output_inline_budget_bytes: 32 * 1024,
        program_output_offload_max_bytes: 16 * 1024 * 1024,
        trusted_session_eligible: false,
        async_wakeup: zen_agent_domain::ProgramAsyncWakeupMode::NotifyOnly,
        max_auto_resume_per_session: zen_agent_domain::DEFAULT_MAX_AUTO_RESUME_PER_SESSION,
        write_lock_scope: zen_agent_domain::ProgramWriteLockScope::Program,
        write_lock_arg_flags: Vec::new(),
        max_concurrent_writes: zen_agent_domain::DEFAULT_MAX_CONCURRENT_WRITES,
        trace_env: zen_agent_domain::ProgramTraceEnvSpec::default(),
        pre_confirm_link: None,
    };
    let program_registry = Arc::new(InMemoryProgramRegistry::new(ProgramRegistrySnapshot {
        registry_digest: sha,
        programs: BTreeMap::from([("anim".to_owned(), reg)]),
        diagnostics: Vec::new(),
    }));

    // No sandbox_process_bridge (or non-native backend) => direct call must fail with program.backend_unsupported.
    let options = crate::app::composition::RuntimeOptions {
        program_registry: Some(program_registry.clone()),
        ..crate::app::composition::RuntimeOptions::default()
    };
    let arch = crate::app::runtime_builder::build_sqlite_runtime_architecture_with_tooling(
        store.clone(),
        workspace.clone(),
        StaticToolRegistry::for_v0_17_m2_with_skill_discovery(true),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        StubChatModel::default(),
        StaticExtensionCatalog::for_p5_m1(),
        PersonalBudgetLimit::unlimited_session(),
        options,
    )
    .await?;
    let tool_service = arch.tool_service();
    let now = OffsetDateTime::now_utc();
    let session = store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: zen_agent_domain::SessionId(Uuid::new_v4()),
            workspace_id: "ws-no-native".to_owned(),
            authorization_root: workspace.clone(),
            working_directory: workspace.clone(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let task = store
        .create_task(TaskRecord {
            task_id: TaskId(Uuid::new_v4()),
            session_id: session.session_id.clone(),
            turn_id: Uuid::new_v4().to_string(),
            workspace_id: session.workspace_id.clone(),
            input_text: "run anim doctor".to_owned(),
            lifecycle_state: TaskLifecycleState::Executing,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let outcome = tool_service
        .execute_registered_tool_request(
            None,
            session.clone(),
            task,
            crate::task::workflow::tool_calls::ParsedToolPrompt {
                requested_tool_name: "native.program.run".to_owned(),
                input_json: serde_json::json!({"program_id": "anim", "argv": ["doctor"]})
                    .to_string(),
                provider_tool_call_id: Some("call-backend".to_owned()),
            },
            1,
            "tool_prompt".to_owned(),
            ApprovalSource::ExistingClient,
        )
        .await?;
    match outcome {
        crate::app::core_types::ToolCallExecutionOutcome::Failed(failed) => {
            assert_eq!(failed.message, "program.backend_unsupported");
        }
        other => panic!("expected Failed(program.backend_unsupported), got {other:?}"),
    }
    let events = store.list_session_events(&session.session_id).await?;
    assert!(
        events
            .iter()
            .any(|e| e.payload_json.contains("program.backend_unsupported")),
        "expected audit event containing program.backend_unsupported"
    );
    Ok(())
}

#[tokio::test]
async fn fixed_program_continuation_emits_finished_event_when_one_shot_execution_errors(
) -> anyhow::Result<()> {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use zen_agent_adapters::{
        current_host_native_backend, inspect_native_resource_identity,
        normalize_native_display_path, InMemoryProgramRegistry, InMemoryProtectedSecretBackend,
        NativeAndLegacyToolExecutor, NativeLocalSandboxConfig, NativeLocalSandboxRuntime,
        ProtectedProgramSecretResolver, SqliteApprovalAuthorityStore, StaticExtensionCatalog,
        StaticToolRegistry, StubChatModel,
    };
    use zen_agent_domain::{
        ApprovalScope, ApprovalTtlPolicy, BackendGeneration, ExecutionOrigin, PersonalBudgetLimit,
        ProgramContractSpec, ProgramRegistration, ProgramRegistrySnapshot, ProgramSubcommandClass,
        RuntimeEventKind, SecurityDigest, SessionLifecycleState, SessionRecord, TaskId,
        TaskLifecycleState, TaskRecord,
    };
    use zen_agent_ports::{
        ApprovalAuthorityStorePort, ApprovalDecision, DecideScopedApprovalCommand,
        RuntimeEventStorePort, SessionStorePort, TaskStorePort,
    };

    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    let bin_dir = dir.path().join("bin");
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&bin_dir)?;
    let exe_src = std::env::current_exe()?;
    let exe_path = bin_dir.join(if cfg!(windows) { "anim.exe" } else { "anim" });
    std::fs::copy(&exe_src, &exe_path)?;
    let exe_sha = inspect_native_resource_identity(&exe_path, current_host_native_backend())?
        .content_digest()
        .expect("sha")
        .clone();

    let db_path = dir.path().join("runtime.sqlite3");
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let ttl = ApprovalTtlPolicy::new(600, 3600, 3600)?;
    let authority_db = dir.path().join("authority.sqlite3");
    let _ = zen_agent_adapters::migrate_approval_authority_v0200(&authority_db).await?;
    let authority = Arc::new(
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&authority_db, ttl.clone()).await?,
    );
    let authority_port: Arc<dyn ApprovalAuthorityStorePort> = authority.clone();

    let digest_a = SecurityDigest::parse(
        "sha256:3333333333333333333333333333333333333333333333333333333333333333",
    )?;
    let reg = ProgramRegistration {
        id: "anim".to_owned(),
        display_name: "Animation CLI".to_owned(),
        executable: normalize_native_display_path(&exe_path),
        executable_sha256: exe_sha,
        cwd_relative: ".".to_owned(),
        allowed_origins: vec![ExecutionOrigin::LocalInteractive, ExecutionOrigin::Acp],
        config_dir: None,
        timeout_secs: 30,
        max_output_bytes: 65_536,
        max_stdin_bytes: 4_096,
        max_file_size_bytes: 16 * 1024 * 1024,
        prepend_args: Vec::new(),
        denied_flags: Vec::new(),
        pass_env_allowlist: Vec::new(),
        network: Vec::new(),
        read_session_grant_allowed: false,
        env: BTreeMap::new(),
        secret_env: BTreeMap::new(),
        subcommands: BTreeMap::from([("doctor".to_owned(), ProgramSubcommandClass::Read)]),
        contract: ProgramContractSpec::default(),
        exit_codes: BTreeMap::new(),
        reconcile_subcommand: None,
        recovery_subcommands: Vec::new(),
        supports_idempotency_key: false,
        link_schema_version: None,
        link_fields: BTreeMap::new(),
        async_allowed: false,
        default_wait_secs: None,
        offload_large_output: false,
        output_inline_budget_bytes: 32 * 1024,
        program_output_offload_max_bytes: 16 * 1024 * 1024,
        trusted_session_eligible: false,
        async_wakeup: zen_agent_domain::ProgramAsyncWakeupMode::NotifyOnly,
        max_auto_resume_per_session: zen_agent_domain::DEFAULT_MAX_AUTO_RESUME_PER_SESSION,
        write_lock_scope: zen_agent_domain::ProgramWriteLockScope::Program,
        write_lock_arg_flags: Vec::new(),
        max_concurrent_writes: zen_agent_domain::DEFAULT_MAX_CONCURRENT_WRITES,
        trace_env: zen_agent_domain::ProgramTraceEnvSpec::default(),
        pre_confirm_link: None,
    };
    let program_registry = Arc::new(InMemoryProgramRegistry::new(ProgramRegistrySnapshot {
        registry_digest: digest_a,
        programs: BTreeMap::from([("anim".to_owned(), reg)]),
        diagnostics: Vec::new(),
    }));
    let secret_resolver = Arc::new(ProtectedProgramSecretResolver::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    let native_runtime = Arc::new(
        NativeLocalSandboxRuntime::new(
            NativeLocalSandboxConfig::for_current_host(),
            BackendGeneration::new(1)?,
        )?
        .with_program_runtime(program_registry.clone(), secret_resolver),
    );
    let bridge = crate::app::sandbox_process_bootstrap::install_recovered_bridge(
        authority_port.clone(),
        native_runtime,
        Arc::new(zen_agent_adapters::NativeLocalOutputBroker),
    )
    .await?;
    let handoff = Arc::new(
        crate::app::scoped_approval_handoff::ScopedApprovalHandoff::new(
            authority_port.clone(),
            ttl.clone(),
        ),
    );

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
            program_registry: Some(program_registry),
            ..crate::app::composition::RuntimeOptions::default()
        },
    )
    .await?;
    let tool_service = arch.tool_service();
    let now = OffsetDateTime::now_utc();
    let session = store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: zen_agent_domain::SessionId(Uuid::new_v4()),
            workspace_id: "ws-err-audit".to_owned(),
            authorization_root: workspace.clone(),
            working_directory: workspace.clone(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let task = store
        .create_task(TaskRecord {
            task_id: TaskId(Uuid::new_v4()),
            session_id: session.session_id.clone(),
            turn_id: Uuid::new_v4().to_string(),
            workspace_id: session.workspace_id.clone(),
            input_text: "run anim doctor".to_owned(),
            lifecycle_state: TaskLifecycleState::Executing,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let prog_spec = tool_service
        .resolve_registered_tool(&session, "native.program.run", None)
        .await?
        .expect("native.program.run");
    let unclassified_session = store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId(Uuid::new_v4()),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: zen_agent_domain::SessionId(Uuid::new_v4()),
            workspace_id: "ws-err-audit".to_owned(),
            authorization_root: workspace.clone(),
            working_directory: workspace.clone(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    assert_eq!(
        store
            .session_authority_restriction(&unclassified_session.session_id)
            .await?,
        zen_agent_domain::SessionAuthorityRestriction::Unclassified
    );
    let unclassified_tools = tool_service
        .registered_tools_for_session(&unclassified_session, None)
        .await?;
    assert!(
        !unclassified_tools
            .iter()
            .any(|t| t.name == "native.program.run"),
        "Unclassified session origin must hide native.program.run even when native bridge is ready"
    );
    let prompt = crate::task::workflow::tool_calls::ParsedToolPrompt {
        requested_tool_name: "native.program.run".to_owned(),
        input_json: serde_json::json!({"program_id": "anim", "argv": ["doctor"]}).to_string(),
        provider_tool_call_id: Some("call-err-audit".to_owned()),
    };
    let snap = match tool_service
        .admit_fixed_program(&session, &task, &prompt, "tool_prompt", "FIXED_PROGRAM", 1)
        .await?
    {
        crate::app::scoped_approval_handoff::ScopedApprovalAdmission::Waiting(s) => s,
        _ => panic!("expected Waiting"),
    };
    let rec = authority
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(
            &snap.request_id,
        )?)
        .await?
        .expect("record");
    authority
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: rec.request_id.clone(),
            expected_updated_at: rec.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Once,
            actor: "owner".to_owned(),
            note: "approve once".to_owned(),
            ttl_policy: ttl,
            now: OffsetDateTime::now_utc(),
        })
        .await?;
    let continuation = handoff
        .resume_registered(&snap.request_id, OffsetDateTime::now_utc())
        .await?;

    // Tamper executable AFTER approval so native runtime fails TOCTOU inside execute_program_one_shot.
    std::fs::write(&exe_path, b"tampered-after-approval")?;
    let mut seq = 1i64;
    let exec_err = tool_service
        .execute_scoped_process_continuation(
            &prog_spec,
            continuation,
            None,
            Some((&session.session_id, &mut seq)),
        )
        .await;
    assert!(exec_err.is_err(), "tampered executable must fail execution");

    let events = store.list_session_events(&session.session_id).await?;
    let started: Vec<_> = events
        .iter()
        .filter(|e| e.event_kind == RuntimeEventKind::ProgramRunStarted)
        .collect();
    let finished: Vec<_> = events
        .iter()
        .filter(|e| e.event_kind == RuntimeEventKind::ProgramRunFinished)
        .collect();
    assert_eq!(started.len(), 1);
    assert_eq!(
        finished.len(),
        1,
        "ProgramRunFinished must be emitted on error"
    );
    let finished_json: serde_json::Value = serde_json::from_str(&finished[0].payload_json)?;
    assert_eq!(finished_json["outcome"], "failed");
    assert!(finished_json["exit_code"].is_null());
    assert_eq!(finished_json["timed_out"], false);
    Ok(())
}

#[tokio::test]
async fn mcp_grant_replay_verification_fails_closed_on_drift_and_expiry() -> anyhow::Result<()> {
    use zen_agent_ports::McpToolGrantStorePort;
    let workspace =
        std::env::temp_dir().join(format!("zen-agent-mcp-replay-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(workspace.join("docs/out"))?;
    let config = crate::McpOperatorConfigInput {
        server_id: "writer".to_owned(),
        display_name: "Writer".to_owned(),
        enabled: false,
        transport: "stdio".to_owned(),
        command: Some("fake-writer".to_owned()),
        args: vec!["--stdio".to_owned()],
        allowed_tool_names: vec!["write_doc".to_owned()],
        allowed_mutation_tools: vec!["write_doc".to_owned()],
        mutation_risk_class: Some("write_workspace".to_owned()),
        mutation_scope: Some("docs/out".to_owned()),
        mutation_grant_ttl_secs: 86_400,
        mutation_max_input_bytes: 65_536,
        mutation_max_output_bytes: 65_536,
        read_only: false,
        trust_state: Some("trusted".to_owned()),
        ..Default::default()
    };
    let config_digest = crate::digest_mcp_config(&config);
    let catalog = crate::McpOperatorConfigCatalogInput {
        configs: vec![config],
        errors: Vec::new(),
    };
    let client: std::sync::Arc<dyn zen_agent_ports::McpClientPort> = std::sync::Arc::new(
        zen_agent_adapters::McpStdioClient::fake_for_test_with_runtime(
            "writer",
            vec![zen_agent_ports::McpToolDescriptor {
                name: "write_doc".to_owned(),
                description: "Write a document".to_owned(),
                input_schema_json: serde_json::json!({"type": "object"}).to_string(),
                read_only: false,
                read_only_hint: None,
            }],
            Vec::new(),
            Vec::new(),
            vec![zen_agent_adapters::FakeMcpToolOutput {
                raw_tool_name: "write_doc".to_owned(),
                output_json: "{}".to_owned(),
            }],
        ),
    );
    let expiry = (OffsetDateTime::now_utc() + time::Duration::hours(1))
        .format(&time::format_description::well_known::Rfc3339)?
        .to_owned();
    let grant = zen_agent_domain::McpToolGrant::mutation(
        zen_agent_domain::McpServerId::new("writer")?,
        "mcp.writer.write_doc".to_owned(),
        zen_agent_domain::McpToolRiskClass::WriteWorkspace,
        Some("docker-stdio-write-workspace-v1".to_owned()),
        "docs/out",
        "none",
        65_536,
        65_536,
        "once_or_session",
        Some(expiry.clone()),
        "v0.32.0-mcp-stdio-write",
    )?
    .with_config_digest(config_digest.clone())?;
    let (app, store) = crate::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_mcp_operator_with_config_and_store(
            client,
            catalog,
            vec![crate::stdio_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000749",
                "mcp.writer",
            )?],
        )
        .await?;
    // The override enables admission while the grant stays bound to the original config.
    app.extensions()
        .enable_mcp_server_for_operator("writer".into())
        .await?;
    store.upsert_mcp_tool_grant(grant.clone()).await?;
    let tool_service = app.architecture().tool_service();
    let input = r#"{"path":"docs/out/a.md","content":"a"}"#;
    let resolution = tool_service
        .resolve_mcp_mutation_grant_resolution("mcp.writer.write_doc", input)
        .await?;
    assert!(resolution.verified, "{:?}", resolution.reason);
    let grant_digest = resolution.mcp_grant_binding_digest.clone().unwrap();
    let approval_digest = resolution.mcp_approval_binding_digest.clone().unwrap();
    tool_service
        .verify_approved_mcp_grant_replay(
            "mcp.writer.write_doc",
            input,
            &grant_digest,
            Some(&approval_digest),
            Some("docs/out"),
            None,
            Some(zen_agent_domain::ApprovalScope::Session),
        )
        .await?;
    let changed_args = r#"{"path":"docs/out/b.md","content":"b"}"#;
    let error = tool_service
        .verify_approved_mcp_grant_replay(
            "mcp.writer.write_doc",
            changed_args,
            &grant_digest,
            Some(&approval_digest),
            Some("docs/out"),
            None,
            Some(zen_agent_domain::ApprovalScope::Session),
        )
        .await
        .expect_err("changed arguments must fail replay binding verification");
    assert!(
        error.to_string().contains("mcp.tool.grant_stale"),
        "{error}"
    );

    let mut restricted = serde_json::to_value(&grant)?;
    restricted["approval_mode"] = serde_json::json!("single_use");
    store
        .upsert_mcp_tool_grant(serde_json::from_value(restricted)?)
        .await?;
    let error = tool_service
        .verify_approved_mcp_grant_replay(
            "mcp.writer.write_doc",
            input,
            &grant_digest,
            Some(&approval_digest),
            Some("docs/out"),
            None,
            Some(zen_agent_domain::ApprovalScope::Once),
        )
        .await
        .expect_err("single_use must invalidate an earlier once_or_session approval");
    assert!(
        error.to_string().contains("mcp.tool.grant_stale"),
        "{error}"
    );

    let single = tool_service
        .resolve_mcp_mutation_grant_resolution("mcp.writer.write_doc", input)
        .await?;
    assert!(single.verified, "{:?}", single.reason);
    for scope in [
        zen_agent_domain::ApprovalScope::Once,
        zen_agent_domain::ApprovalScope::Session,
    ] {
        let replay = tool_service
            .verify_approved_mcp_grant_replay(
                "mcp.writer.write_doc",
                input,
                single.mcp_grant_binding_digest.as_deref().unwrap(),
                single.mcp_approval_binding_digest.as_deref(),
                Some("docs/out"),
                None,
                Some(scope),
            )
            .await;
        if scope == zen_agent_domain::ApprovalScope::Once {
            replay?;
        } else {
            let error = replay.expect_err("single_use must reject Session even with fresh digests");
            assert!(
                error.to_string().contains("mcp.tool.grant_stale"),
                "{error}"
            );
        }
    }

    let changed_grant = grant
        .clone()
        .with_config_digest(format!("sha256:{}", "f".repeat(64)))?;
    store.upsert_mcp_tool_grant(changed_grant).await?;
    let error = tool_service
        .verify_approved_mcp_grant_replay(
            "mcp.writer.write_doc",
            input,
            &grant_digest,
            Some(&approval_digest),
            Some("docs/out"),
            None,
            Some(zen_agent_domain::ApprovalScope::Session),
        )
        .await
        .expect_err("changed config digest must fail replay grant verification");
    assert!(
        error.to_string().contains("mcp.tool.grant_stale"),
        "{error}"
    );

    let expired = zen_agent_domain::McpToolGrant::mutation(
        zen_agent_domain::McpServerId::new("writer")?,
        "mcp.writer.write_doc".to_owned(),
        zen_agent_domain::McpToolRiskClass::WriteWorkspace,
        Some("docker-stdio-write-workspace-v1".to_owned()),
        "docs/out",
        "none",
        65_536,
        65_536,
        "once_or_session",
        Some(
            (OffsetDateTime::now_utc() - time::Duration::minutes(1))
                .format(&time::format_description::well_known::Rfc3339)?
                .to_owned(),
        ),
        "v0.32.0-mcp-stdio-write",
    )?
    .with_config_digest(config_digest)?;
    store.upsert_mcp_tool_grant(expired).await?;
    let error = tool_service
        .verify_approved_mcp_grant_replay(
            "mcp.writer.write_doc",
            input,
            &grant_digest,
            Some(&approval_digest),
            Some("docs/out"),
            None,
            Some(zen_agent_domain::ApprovalScope::Session),
        )
        .await
        .expect_err("expired grant must fail replay verification");
    assert!(
        error.to_string().contains("mcp.tool.grant_expired"),
        "{error}"
    );
    Ok(())
}
