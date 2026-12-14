//! Task 10 integration coverage: the recovery guard closed loop, `STARTED`-before-spawn
//! write dispatch, progress forwarding, and prior-link backfill.
//!
//! Every case drives the production dispatch path
//! (`ToolService::admit_fixed_program` -> approved continuation ->
//! `execute_scoped_process_continuation` -> `execute_fixed_program_continuation`)
//! against a real SQLite ledger, a real approval authority, the real
//! `ProgramWriteLockTable`, and a real native-local sandbox runtime. The fixture
//! `anim` only appends a line to the workspace witness file when dispatch actually
//! reaches a spawned child, so "the write never ran" is proven by that file
//! rather than by a mock.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{
    current_host_native_backend, inspect_native_resource_identity, normalize_native_display_path,
    InMemoryProtectedSecretBackend, NativeAndLegacyToolExecutor, NativeLocalSandboxConfig,
    NativeLocalSandboxRuntime, ProtectedProgramSecretResolver, ProtectedSecretBackend,
    ProgramExecutionObserverHub, SqliteApprovalAuthorityStore, SqliteRuntimeStateStore,
    StaticExtensionCatalog, StaticToolRegistry, StubChatModel,
};
use zen_agent_domain::{
    ApprovalScope, ApprovalTtlPolicy, BackendGeneration, ExecutionOrigin, PersonalBudgetLimit,
    ProgramContractSpec, ProgramEnvelopeMode, ProgramOutcome, ProgramRegistration,
    ProgramRegistrySnapshot, ProgramRunRecord, ProgramRunState, ProgramSubcommandClass,
    RuntimeEventKind, SecurityDigest, SessionLifecycleState, SessionRecord, TaskId,
    TaskLifecycleState, TaskRecord, ToolSpec,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ApprovalDecision, DecideScopedApprovalCommand,
    MarkProgramRunFinished, ProgramRegistryPort, ProgramRunListFilter, ProgramRunStorePort,
    RuntimeEventStorePort, SessionStorePort, TaskStorePort, ToolSpecQuery,
};

use crate::task::workflow::tool_calls::ParsedToolPrompt;
use crate::{
    app::{
        composition::{RuntimeArchitecture, RuntimeOptions},
        runtime_builder::build_sqlite_runtime_architecture_with_tooling,
        scoped_approval_handoff::{
            PreparedSandboxContinuation, ScopedApprovalAdmission, ScopedApprovalRequestSnapshot,
        },
        services::tool::ToolService,
    },
    session::cancellation::{TurnCancellationRegistry, TurnKey},
};

const WITNESS_ENV: &str = "ZEN_T10_WITNESS";
/// Sentinel secret echoed on `stderr` by the progress fixture. It is registered
/// as a program secret so the runtime must redact it before the app forwards the
/// line to the journal.
const PROGRESS_SENTINEL: &str = "ZEN_T10_PROGRESS_SECRET_NEVER_LEAK";

fn toml_str(raw: &str) -> String {
    serde_json::to_string(raw).expect("TOML string literal")
}

/// Redirected fixture: one line per child argv token. Every fixed-program
/// execution receives the server-prepended `--json`, so an empty witness file
/// proves that no child process was spawned.
#[cfg(windows)]
fn go_script(state_file: &Path, exit_code: i32, next_actions: &str, extra_lines: &str) -> String {
    let witness = toml_str(&state_file.to_string_lossy());
    format!(
        "@echo off\r\nset \"{WITNESS_ENV}={witness}\"\r\nfor %%a in (%*) do (echo %%a >> \"%{WITNESS_ENV}%\")\r\n{extra_lines}\r\necho {{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"succeeded\",\"data\":{{\"pipelineId\":\"pipe_7\"}},\"firstBlocker\":null,\"error\":null,\"nextActions\":{next_actions}}}\r\nexit /b {exit_code}\r\n"
    )
}

#[cfg(unix)]
fn go_script(state_file: &Path, exit_code: i32, next_actions: &str, extra_lines: &str) -> String {
    let witness = state_file.to_string_lossy().replace('\'', "'\\''");
    format!(
        "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> '{witness}'; done\n{extra_lines}\nprintf '%s\\n' '{{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"succeeded\",\"data\":{{\"pipelineId\":\"pipe_7\"}},\"firstBlocker\":null,\"error\":null,\"nextActions\":{next_actions}}}'\nexit {exit_code}\n"
    )
}

fn script_exe_name() -> &'static str {
    if cfg!(windows) {
        "anim.cmd"
    } else {
        "anim.sh"
    }
}

fn stderr_secret_line() -> &'static str {
    if cfg!(windows) {
        "echo %ANIM_TOKEN% 1>&2\r\n"
    } else {
        "printf '%s\\n' \"$ANIM_TOKEN\" >&2\n"
    }
}

fn hang_line() -> &'static str {
    if cfg!(windows) {
        "%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe -NoProfile -NonInteractive -Command \"Start-Sleep -Seconds 15\"\r\n"
    } else {
        "trap 'exit 130' INT TERM\nsleep 60\n"
    }
}

fn default_script(state_file: &Path) -> String {
    go_script(
        state_file,
        0,
        "[{\"command\":\"anim\",\"args\":[\"pipeline\",\"reconcile\"]}]",
        "",
    )
}

fn programs_toml(exe_path: &Path) -> String {
    let exe = toml_str(&exe_path.to_string_lossy());
    format!(
        r#"
[programs.anim]
display_name = "Fake Animation CLI"
executable = {exe}
cwd_relative = "."
timeout_secs = 5
max_output_bytes = 65536
max_stdin_bytes = 4096
max_file_size_bytes = 16777216
prepend_args = ["--json"]
supports_idempotency_key = false
reconcile_subcommand = "pipeline reconcile"
recovery_subcommands = ["pipeline resume"]
link_schema_version = "animation.zen.link/v1"

[programs.anim.subcommands]
"doctor" = "read"
"pipeline status" = "read"
"pipeline reconcile" = "read"
"shot generate" = "write"
"pipeline resume" = "write"

[programs.anim.contract]
envelope_mode = "json_envelope"
schema_version_pointer = "/schemaVersion"
expected_schema_prefix = "animation.cli.result/"
status_pointer = "/status"
data_pointer = "/data"
blocker_pointer = "/firstBlocker"
error_pointer = "/error"
next_actions_pointer = "/nextActions"

[programs.anim.link_fields]
pipelineId = "/data/pipelineId"

[programs.anim.exit_codes]
"0" = "succeeded"
"6" = "blocked"
"7" = "service_unavailable"
"8" = "outcome_unknown"
"9" = "local_timeout"
"130" = "interrupted"
"#
    )
}

fn registration(exe_path: &Path) -> Result<ProgramRegistration> {
    Ok(ProgramRegistration {
        id: "anim".to_owned(),
        display_name: "Fake Animation CLI".to_owned(),
        executable: normalize_native_display_path(exe_path),
        executable_sha256: inspect_native_resource_identity(exe_path, current_host_native_backend())?
            .content_digest()
            .expect("executable digest")
            .clone(),
        cwd_relative: ".".to_owned(),
        allowed_origins: vec![ExecutionOrigin::LocalInteractive, ExecutionOrigin::Acp],
        config_dir: None,
        timeout_secs: 5,
        max_output_bytes: 65_536,
        max_stdin_bytes: 4_096,
        max_file_size_bytes: 16 * 1024 * 1024,
        prepend_args: vec!["--json".to_owned()],
        denied_flags: Vec::new(),
        pass_env_allowlist: Vec::new(),
        network: Vec::new(),
        read_session_grant_allowed: true,
        env: BTreeMap::new(),
        secret_env: BTreeMap::from([("ANIM_TOKEN".to_owned(), "anim.token".to_owned())]),
        subcommands: BTreeMap::from([
            ("doctor".to_owned(), ProgramSubcommandClass::Read),
            ("pipeline status".to_owned(), ProgramSubcommandClass::Read),
            ("pipeline reconcile".to_owned(), ProgramSubcommandClass::Read),
            ("shot generate".to_owned(), ProgramSubcommandClass::Write),
            ("pipeline resume".to_owned(), ProgramSubcommandClass::Write),
        ]),
        contract: ProgramContractSpec {
            envelope_mode: ProgramEnvelopeMode::JsonEnvelope,
            schema_version_pointer: Some("/schemaVersion".to_owned()),
            expected_schema_prefix: Some("animation.cli.result/".to_owned()),
            status_pointer: Some("/status".to_owned()),
            data_pointer: Some("/data".to_owned()),
            blocker_pointer: Some("/firstBlocker".to_owned()),
            error_pointer: Some("/error".to_owned()),
            next_actions_pointer: Some("/nextActions".to_owned()),
        },
        exit_codes: BTreeMap::from([
            (0, ProgramOutcome::Succeeded),
            (6, ProgramOutcome::Blocked),
            (7, ProgramOutcome::ServiceUnavailable),
            (8, ProgramOutcome::OutcomeUnknown),
            (9, ProgramOutcome::LocalTimeout),
            (130, ProgramOutcome::Interrupted),
        ]),
        reconcile_subcommand: Some("pipeline reconcile".to_owned()),
        recovery_subcommands: vec!["pipeline resume".to_owned()],
        supports_idempotency_key: false,
        link_schema_version: Some("animation.zen.link/v1".to_owned()),
        link_fields: BTreeMap::from([("pipelineId".to_owned(), "/data/pipelineId".to_owned())]),
        async_allowed: false,
        default_wait_secs: None,
        offload_large_output: false,
        output_inline_budget_bytes: 32 * 1024,
        program_output_offload_max_bytes: 16 * 1024 * 1024,
        trusted_session_eligible: false,
    })
}

/// Registry wrapper whose snapshot can be swapped, so a test can drift the
/// registry between approval and dispatch and prove `program.approval_stale`.
struct SwappableProgramRegistry {
    inner: tokio::sync::RwLock<ProgramRegistrySnapshot>,
    accesses: AtomicUsize,
}

#[async_trait]
impl ProgramRegistryPort for SwappableProgramRegistry {
    async fn snapshot(&self) -> Result<ProgramRegistrySnapshot> {
        self.accesses.fetch_add(1, Ordering::SeqCst);
        Ok(self.inner.read().await.clone())
    }
    async fn get_program(&self, id: &str) -> Result<Option<ProgramRegistration>> {
        Ok(self.inner.read().await.programs.get(id).cloned())
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    witness_file: PathBuf,
    store: SqliteRuntimeStateStore,
    program_run_store: Arc<dyn ProgramRunStorePort>,
    program_registry: Arc<SwappableProgramRegistry>,
    observer_hub: Arc<ProgramExecutionObserverHub>,
    authority: Arc<SqliteApprovalAuthorityStore>,
    session: SessionRecord,
    task: TaskRecord,
    registry_digest: SecurityDigest,
}

struct Harness {
    architecture: RuntimeArchitecture,
    fixture: Fixture,
}

impl Harness {
    fn service(&self) -> &ToolService {
        self.architecture.tool_service()
    }

    async fn program_spec(&self) -> Result<ToolSpec> {
        Ok(self
            .service()
            .list_registered_tools(ToolSpecQuery::all())
            .await?
            .into_iter()
            .find(|tool| tool.name == "native.program.run")
            .expect("native.program.run registration"))
    }

    async fn new_task(&self) -> Result<TaskRecord> {
        let now = OffsetDateTime::now_utc();
        Ok(self
            .fixture
            .store
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: self.fixture.session.session_id.clone(),
                turn_id: Uuid::new_v4().to_string(),
                workspace_id: self.fixture.session.workspace_id.clone(),
                input_text: "run anim".to_owned(),
                lifecycle_state: TaskLifecycleState::Executing,
                created_at: now,
                updated_at: now,
            })
            .await?)
    }

    fn witness_lines(&self) -> Vec<String> {
        std::fs::read_to_string(&self.fixture.witness_file)
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    async fn runs(&self) -> Result<Vec<ProgramRunRecord>> {
        Ok(self
            .fixture
            .program_run_store
            .list_runs(ProgramRunListFilter {
                workspace_id: Some(self.fixture.session.workspace_id.clone()),
                session_id: Some(self.fixture.session.session_id.0.to_string()),
                program_id: Some("anim".to_owned()),
                limit: 50,
                ..ProgramRunListFilter::default()
            })
            .await?)
    }

    async fn events(&self) -> Result<Vec<zen_agent_domain::RuntimeEventRecord>> {
        Ok(self
            .fixture
            .store
            .list_session_events(&self.fixture.session.session_id)
            .await?)
    }

    async fn approve(&self, snapshot: &ScopedApprovalRequestSnapshot) -> Result<()> {
        self.approve_request(&snapshot.request_id).await
    }

    async fn approve_request(&self, request_id: &str) -> Result<()> {
        let record = self
            .fixture
            .authority
            .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(
                request_id,
            )?)
            .await?
            .expect("scoped request");
        // Reads are approved with the reusable Session scope so read polling and
        // the reconcile subcommand can be reused without re-prompting; writes
        // only ever offer Once and therefore stay Once.
        let selected_scope = if record.legal_scopes.contains(&ApprovalScope::Session) {
            ApprovalScope::Session
        } else {
            ApprovalScope::Once
        };
        self.fixture
            .authority
            .decide_scoped_request(DecideScopedApprovalCommand {
                trusted_actor: None,
                request_id: record.request_id.clone(),
                expected_updated_at: record.updated_at,
                decision: ApprovalDecision::Approve,
                selected_scope,
                actor: "owner".to_owned(),
                note: "approve for task 10 test".to_owned(),
                ttl_policy: ApprovalTtlPolicy::new(600, 3600, 3600)?,
                now: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(())
    }

    async fn resume_and_dispatch(&self, request_id: &str) -> Result<serde_json::Value> {
        let continuation = self
            .service()
            .resume_registered_for_test(request_id)
            .await?;
        self.dispatch(continuation).await
    }

    async fn dispatch(
        &self,
        continuation: PreparedSandboxContinuation,
    ) -> Result<serde_json::Value> {
        self.dispatch_with_turn_context(continuation, None).await
    }

    async fn dispatch_with_turn_context(
        &self,
        continuation: PreparedSandboxContinuation,
        turn_context: Option<&crate::session::cancellation::TurnExecutionContext>,
    ) -> Result<serde_json::Value> {
        let spec = self.program_spec().await?;
        let (result, candidate) = self
            .service()
            .execute_scoped_process_continuation_for_test(&spec, continuation, turn_context)
            .await?;
        anyhow::ensure!(candidate.is_none(), "approval.output.path_retired");
        Ok(serde_json::from_str(&result.output_json)?)
    }

    /// Submits one managed call through the production admission path and, when
    /// it requires approval, optionally approves and dispatches it.
    async fn call(
        &self,
        argv: &[&str],
        extra_input: serde_json::Value,
        approve: bool,
    ) -> Result<CallResult> {
        let mut input = serde_json::json!({"program_id": "anim", "argv": argv});
        if let serde_json::Value::Object(extra) = extra_input {
            for (key, value) in extra {
                input[key] = value;
            }
        }
        let task = self.new_task().await?;
        let prompt = ParsedToolPrompt {
            requested_tool_name: "native.program.run".to_owned(),
            input_json: input.to_string(),
            provider_tool_call_id: Some(format!("call-{}", Uuid::new_v4())),
        };
        let admission = match self
            .service()
            .admit_fixed_program(&self.fixture.session, &task, &prompt, "tool_prompt", "FIXED_PROGRAM", 1)
            .await
        {
            Ok(admission) => admission,
            Err(error) => {
                return Ok(CallResult {
                    admission: "rejected".to_owned(),
                    error: Some(error.to_string()),
                    output: None,
                    request_id: None,
                });
            }
        };
        match admission {
            ScopedApprovalAdmission::Reusable(continuation) => {
                let dispatch = self.dispatch(continuation).await;
                Ok(CallResult {
                    admission: "reusable".to_owned(),
                    error: dispatch.as_ref().err().map(|error| error.to_string()),
                    output: dispatch.ok(),
                    request_id: None,
                })
            }
            ScopedApprovalAdmission::Waiting(snapshot) => {
                if !approve {
                    return Ok(CallResult {
                        admission: "waiting".to_owned(),
                        error: None,
                        output: None,
                        request_id: Some(snapshot.request_id),
                    });
                }
                self.approve(&snapshot).await?;
                let dispatch = self.resume_and_dispatch(&snapshot.request_id).await;
                Ok(CallResult {
                    admission: "approved".to_owned(),
                    error: dispatch.as_ref().err().map(|error| error.to_string()),
                    output: dispatch.ok(),
                    request_id: Some(snapshot.request_id),
                })
            }
        }
    }

    /// Seeds a `FINISHED / outcome_unknown` write run with an unresolved link, i.e.
    /// exactly the state a crashed managed write leaves behind.
    async fn seed_unknown_write(&self, intent_id: &str) -> Result<ProgramRunRecord> {
        let record = ProgramRunRecord {
            run_id: format!("run_{}", Uuid::new_v4().simple()),
            workspace_id: self.fixture.session.workspace_id.clone(),
            session_id: self.fixture.session.session_id.0.to_string(),
            task_id: self.fixture.task.task_id.0.to_string(),
            program_id: "anim".to_owned(),
            registry_digest: self.fixture.registry_digest.clone(),
            subcommand: "shot generate".to_owned(),
            classification: ProgramSubcommandClass::Write,
            argv_json: "[\"shot\",\"generate\"]".to_owned(),
            argv_digest: zen_agent_domain::canonical_argv_digest(&[
                "shot".to_owned(),
                "generate".to_owned(),
            ]),
            intent_id: intent_id.to_owned(),
            recovery_of: None,
            state: ProgramRunState::Started,
            outcome: None,
            exit_code: None,
            elapsed_ms: None,
            link_json: None,
            handle_id: None,
            artifact_refs_json: None,
            started_at: "2026-12-14T00:00:00Z".to_owned(),
            finished_at: None,
        };
        self.fixture
            .program_run_store
            .insert_started(record.clone())
            .await?;
        self.fixture
            .program_run_store
            .mark_finished(MarkProgramRunFinished {
                run_id: record.run_id.clone(),
                outcome: ProgramOutcome::OutcomeUnknown,
                exit_code: Some(8),
                elapsed_ms: 10,
                link_json: Some(
                    serde_json::json!({
                        "schemaVersion": "animation.zen.link/v1",
                        "intentId": intent_id,
                        "zenSessionId": self.fixture.session.session_id.0.to_string(),
                        "workspaceRef": self.fixture.session.workspace_id,
                        "fields": {"pipelineId": "pipe_7"},
                        "lastObservation": "outcome_unknown",
                        "nextRead": "pipeline reconcile",
                    })
                    .to_string(),
                ),
                artifact_refs_json: None,
                finished_at: "2026-12-14T00:00:01Z".to_owned(),
            })
            .await?;
        Ok(record)
    }
}

struct CallResult {
    admission: String,
    error: Option<String>,
    output: Option<serde_json::Value>,
    request_id: Option<String>,
}

async fn build_harness(script: impl FnOnce(&Path, &Path) -> String) -> Result<Harness> {
    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("workspace");
    let bin_dir = dir.path().join("bin");
    let profile_dir = dir.path().join("profile");
    let witness_file = workspace.join(".fake-anim-state.json");
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe_path = bin_dir.join(script_exe_name());
    std::fs::write(&exe_path, script(&exe_path, &witness_file))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe_path, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::write(profile_dir.join("programs.toml"), programs_toml(&exe_path))?;
    let registry_digest = SecurityDigest::parse(format!("sha256:{}", "5".repeat(64)))?;
    let snapshot = ProgramRegistrySnapshot {
        registry_digest: registry_digest.clone(),
        programs: BTreeMap::from([("anim".to_owned(), registration(&exe_path)?)]),
        diagnostics: Vec::new(),
    };
    let program_registry = Arc::new(SwappableProgramRegistry {
        inner: tokio::sync::RwLock::new(snapshot),
        accesses: AtomicUsize::new(0),
    });
    let db_path = dir.path().join("runtime.sqlite3");
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let program_run_store: Arc<dyn ProgramRunStorePort> = Arc::new(store.clone());
    let ttl = ApprovalTtlPolicy::new(600, 3600, 3600)?;
    let authority_db = dir.path().join("authority.sqlite3");
    let _ = zen_agent_adapters::migrate_approval_authority_v0200(&authority_db).await?;
    let authority = Arc::new(
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&authority_db, ttl.clone()).await?,
    );
    let authority_port: Arc<dyn ApprovalAuthorityStorePort> = authority.clone();
    let observer_hub = Arc::new(ProgramExecutionObserverHub::new());
    let secret_backend = InMemoryProtectedSecretBackend::default();
    secret_backend
        .set_secret("program:anim.token", PROGRESS_SENTINEL)
        .await?;
    let secret_resolver: Arc<dyn zen_agent_ports::SecretResolutionPort> =
        Arc::new(ProtectedProgramSecretResolver::new(secret_backend));
    let native_runtime = Arc::new(
        NativeLocalSandboxRuntime::new(
            NativeLocalSandboxConfig::for_current_host(),
            BackendGeneration::new(1)?,
        )?
        .with_program_runtime(program_registry.clone(), secret_resolver)
        .with_program_observer_hub(observer_hub.clone()),
    );
    let bridge = crate::app::sandbox_process_bootstrap::install_recovered_bridge(
        authority_port,
        native_runtime,
        Arc::new(zen_agent_adapters::NativeLocalOutputBroker),
    )
    .await?;
    let handoff = Arc::new(crate::app::scoped_approval_handoff::ScopedApprovalHandoff::new(
        authority.clone(),
        ttl,
    ));
    let options = RuntimeOptions {
        sandbox_process_bridge: Some(bridge),
        scoped_approval_handoff: Some(handoff),
        program_registry: Some(program_registry.clone()),
        program_run_store: Some(program_run_store.clone()),
        program_observer_hub: observer_hub.clone(),
        ..RuntimeOptions::default()
    };
    let architecture = build_sqlite_runtime_architecture_with_tooling(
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
            workspace_id: "ws-task10".to_owned(),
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
            input_text: "run anim".to_owned(),
            lifecycle_state: TaskLifecycleState::Executing,
            created_at: now,
            updated_at: now,
        })
        .await?;
    Ok(Harness {
        architecture,
        fixture: Fixture {
            _dir: dir,
            witness_file,
            store,
            program_run_store,
            program_registry,
            observer_hub,
            authority,
            session,
            task,
            registry_digest,
        },
    })
}

/// Task 10 Step 1 case 1: the recovery guard blocks a non-recovery write,
/// demands the prior `intent_id` for a recovery subcommand, binds `recovery_of`
/// server-side, backfills the prior link, and releases the block.
#[tokio::test]
async fn fixed_program_reconcile_guard_blocks_non_recovery_write_and_binds_recovery_of_server_side(
) -> Result<()> {
    let harness = build_harness(|_exe, witness| default_script(witness)).await?;
    let prior = harness.seed_unknown_write("intent_prior").await?;

    // 1. A plain write while the prior run is unresolved is rejected before any
    //    approval request and never reaches spawn.
    let blocked = harness
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert_eq!(
        blocked.admission, "rejected",
        "a blocked write must be rejected during admission, before an approval card"
    );
    let blocked_error = blocked.error.clone().unwrap_or_default();
    assert!(
        blocked_error.contains("program.reconcile_required"),
        "a blocked write must be rejected with program.reconcile_required: {blocked_error}"
    );
    assert!(
        blocked_error.contains(&prior.run_id)
            && blocked_error.contains(&prior.intent_id)
            && blocked_error.contains("pipeline reconcile"),
        "reconcile_required error must carry prior_run_id, intent_id, and next_read: {blocked_error}"
    );
    assert!(
        harness.witness_lines().is_empty(),
        "a blocked write must never spawn the child"
    );
    let runs_after_block = harness.runs().await?;
    assert!(
        !runs_after_block
            .iter()
            .any(|run| run.state == ProgramRunState::Started),
        "a blocked write must leave no STARTED ledger row"
    );
    let reconcile_events: Vec<_> = harness
        .events()
        .await?
        .into_iter()
        .filter(|event| event.event_kind == RuntimeEventKind::ProgramReconcileRequired)
        .collect();
    assert!(
        !reconcile_events.is_empty(),
        "a blocked write must emit ProgramReconcileRequired"
    );
    let payload: serde_json::Value = serde_json::from_str(&reconcile_events[0].payload_json)?;
    assert_eq!(payload["prior_run_id"], prior.run_id);
    assert_eq!(payload["next_read"], "pipeline reconcile");

    // 2. A recovery subcommand without the prior intent id is rejected.
    let missing_intent = harness
        .call(&["pipeline", "resume"], serde_json::json!({}), true)
        .await?;
    assert_eq!(missing_intent.admission, "rejected");
    let missing_intent_error = missing_intent.error.clone().unwrap_or_default();
    assert!(
        missing_intent_error.contains("program.intent_required"),
        "a recovery write without the prior intent id must be rejected: {missing_intent_error}"
    );
    assert!(harness.witness_lines().is_empty());

    // 3. Read polling stays available while blocked, carrying prior context.
    let poll = harness
        .call(&["pipeline", "status"], serde_json::json!({}), true)
        .await?;
    assert!(
        poll.error.is_none(),
        "read polling must stay allowed while a prior write is unresolved: {:?}",
        poll.error
    );
    let poll_output = poll.output.expect("read polling must dispatch");
    assert_eq!(poll_output["outcome"], "succeeded");

    // 4. Read-only reconcile with the matching intent id resolves the prior run
    //    and binds recovery_of server-side. The read Session grant from the poll
    //    above makes this a reusable (un-prompted) call.
    let reconcile = harness
        .call(
            &["pipeline", "reconcile"],
            serde_json::json!({"intent_id": "intent_prior"}),
            true,
        )
        .await?;
    assert_eq!(reconcile.admission, "reusable");
    let output = reconcile.output.expect("reconcile must dispatch");
    assert_eq!(
        output["recovery_of"], prior.run_id,
        "recovery_of must be bound to the prior run server-side"
    );
    assert_eq!(output["intent_id"], "intent_prior");
    assert_eq!(output["run_id"].as_str().is_some(), true);

    let reconciled_runs = harness.runs().await?;
    let reconcile_run = reconciled_runs
        .iter()
        .find(|run| Some(run.run_id.as_str()) == output["run_id"].as_str())
        .expect("the reconcile run must be persisted");
    assert_eq!(reconcile_run.recovery_of.as_deref(), Some(prior.run_id.as_str()));
    assert_eq!(reconcile_run.state, ProgramRunState::Finished);

    let backfilled = reconciled_runs
        .iter()
        .find(|run| run.run_id == prior.run_id)
        .expect("prior run");
    let link: serde_json::Value =
        serde_json::from_str(backfilled.link_json.as_deref().expect("backfilled link"))?;
    assert_eq!(link["lastRecoveryRunId"], reconcile_run.run_id);
    assert_eq!(link["lastObservation"], "succeeded");

    let recovered_events: Vec<_> = harness
        .events()
        .await?
        .into_iter()
        .filter(|event| event.event_kind == RuntimeEventKind::ProgramRunRecovered)
        .collect();
    assert!(
        !recovered_events.is_empty(),
        "a definite recovery outcome must emit ProgramRunRecovered"
    );

    // 5. The write block is released: the next write is admitted again.
    let unblocked = harness
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert_eq!(unblocked.admission, "approved");
    assert!(
        unblocked.error.is_none(),
        "the write block must be released after a definite recovery: {:?}",
        unblocked.error
    );
    assert_eq!(
        unblocked.output.as_ref().and_then(|o| o["outcome"].as_str()),
        Some("succeeded")
    );
    assert!(
        !harness.witness_lines().is_empty(),
        "the released write must reach the child"
    );
    Ok(())
}

/// Task 10 Step 1 case 2: `STARTED` lands before spawn, every error path closes
/// the row, the write lock is released, and stale approvals are rejected.
#[tokio::test]
async fn fixed_program_write_continuation_inserts_started_before_spawn_and_rejects_stale_approval(
) -> Result<()> {
    let harness = build_harness(|_exe, witness| default_script(witness)).await?;
    let success = harness
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert!(success.error.is_none(), "{:?}", success.error);
    let output = success.output.expect("approved write output");
    assert_eq!(output["classification"], "write");
    assert_eq!(output["write_in_flight"], false);
    assert_eq!(output["run_id"].as_str().is_some(), true);
    assert!(
        !harness.witness_lines().is_empty(),
        "the approved write must reach the child"
    );

    let runs = harness.runs().await?;
    let started = runs
        .iter()
        .find(|run| Some(run.run_id.as_str()) == output["run_id"].as_str())
        .expect("STARTED row persisted");
    assert_eq!(started.state, ProgramRunState::Finished);
    assert_eq!(started.subcommand, "shot generate");
    assert_eq!(started.classification, ProgramSubcommandClass::Write);
    assert_eq!(
        started.argv_digest,
        zen_agent_domain::canonical_argv_digest(&["shot".to_owned(), "generate".to_owned()]),
        "the ledger must persist the MODEL argv digest so duplicate detection cannot be bypassed"
    );
    assert_eq!(
        harness
            .fixture
            .program_run_store
            .list_runs(ProgramRunListFilter::default())
            .await?
            .iter()
            .filter(|run| run.state == ProgramRunState::Started)
            .count(),
        0,
        "no row may be left STARTED"
    );
    let usage = harness.service().program_write_lock_held_for_test(
        &harness.fixture.session.workspace_id,
        &harness.fixture.session.session_id.0.to_string(),
        "anim",
    );
    assert!(!usage, "the write lock must be released after dispatch");

    // A duplicate successful write now demands repeat_reason.
    let duplicate = harness
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert_eq!(duplicate.admission, "rejected");
    assert!(
        duplicate
            .error
            .unwrap_or_default()
            .contains("program.repeat_reason_required"),
        "a duplicate write must be rejected by the repeat_reason guard"
    );

    // An ambiguous exit still closes the row, releases the lock, and emits the
    // `program.run.unknown` audit event.
    let ambiguous = build_harness(|_exe, witness| go_script(witness, 8, "[]", "")).await?;
    let ambiguous_call = ambiguous
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert!(ambiguous_call.error.is_none(), "{:?}", ambiguous_call.error);
    let ambiguous_output = ambiguous_call.output.expect("ambiguous write output");
    assert_eq!(ambiguous_output["outcome"], "outcome_unknown");
    let ambiguous_runs = ambiguous.runs().await?;
    let ambiguous_run = ambiguous_runs
        .iter()
        .find(|run| Some(run.run_id.as_str()) == ambiguous_output["run_id"].as_str())
        .expect("ambiguous run row");
    assert_eq!(ambiguous_run.state, ProgramRunState::Finished);
    assert_eq!(ambiguous_run.outcome, Some(ProgramOutcome::OutcomeUnknown));
    assert!(
        !ambiguous.service().program_write_lock_held_for_test(
            &ambiguous.fixture.session.workspace_id,
            &ambiguous.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "the write lock must be released after an ambiguous result"
    );
    assert!(
        ambiguous
            .events()
            .await?
            .iter()
            .any(|event| event.event_kind == RuntimeEventKind::ProgramRunUnknown),
        "an unknown outcome must emit ProgramRunUnknown"
    );

    // Registry digest drift between approval and dispatch is a stale approval.
    let stale_registry = build_harness(|_exe, witness| default_script(witness)).await?;
    let pending = stale_registry
        .call(&["shot", "generate"], serde_json::json!({}), false)
        .await?;
    assert_eq!(pending.admission, "waiting");
    let pending_request_id = pending.request_id.expect("pending approval request id");
    stale_registry
        .approve_request(&pending_request_id)
        .await?;
    let mut drifted_snapshot = stale_registry
        .fixture
        .program_registry
        .inner
        .read()
        .await
        .clone();
    drifted_snapshot.registry_digest =
        SecurityDigest::parse(format!("sha256:{}", "6".repeat(64)))?;
    *stale_registry.fixture.program_registry.inner.write().await = drifted_snapshot;
    let stale_error = stale_registry
        .resume_and_dispatch(&pending_request_id)
        .await
        .expect_err("registry drift must reject the approved continuation");
    assert!(
        stale_error.to_string().contains("program.approval_stale"),
        "registry drift must report approval_stale: {stale_error}"
    );
    assert!(
        stale_registry.runs().await?.is_empty(),
        "a stale approval must not create a ledger row"
    );

    // Binding drift with an unchanged registry digest (here: the registration
    // timeout was edited after approval) is also a stale approval.
    let stale_binding = build_harness(|_exe, witness| default_script(witness)).await?;
    let pending = stale_binding
        .call(&["shot", "generate"], serde_json::json!({}), false)
        .await?;
    assert_eq!(pending.admission, "waiting");
    let pending_request_id = pending.request_id.expect("pending approval request id");
    stale_binding.approve_request(&pending_request_id).await?;
    let mut drifted_snapshot = stale_binding
        .fixture
        .program_registry
        .inner
        .read()
        .await
        .clone();
    drifted_snapshot
        .programs
        .get_mut("anim")
        .expect("anim registration")
        .timeout_secs = 9;
    *stale_binding.fixture.program_registry.inner.write().await = drifted_snapshot;
    let stale_error = stale_binding
        .resume_and_dispatch(&pending_request_id)
        .await
        .expect_err("binding drift must reject the approved continuation");
    assert!(
        stale_error.to_string().contains("program.approval_stale"),
        "binding drift must report approval_stale: {stale_error}"
    );
    assert!(
        stale_binding.runs().await?.is_empty(),
        "a binding drift must not create a ledger row"
    );
    Ok(())
}

/// Progress lines are forwarded to the journal as redacted `program.run.progress`.
#[tokio::test]
async fn fixed_program_write_forwards_redacted_progress_events_to_the_journal() -> Result<()> {
    let harness = build_harness(|_exe, witness| {
        go_script(witness, 0, "[]", stderr_secret_line())
    })
    .await?;
    let write = harness
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert!(write.error.is_none(), "{:?}", write.error);
    let progress: Vec<_> = harness
        .events()
        .await?
        .into_iter()
        .filter(|event| event.event_kind == RuntimeEventKind::ProgramRunProgress)
        .collect();
    assert!(
        !progress.is_empty(),
        "stderr progress must be forwarded to the journal"
    );
    for event in progress {
        assert!(
            event.payload_json.contains("line_redacted"),
            "progress must carry a redacted line: {}",
            event.payload_json
        );
        assert!(
            !event.payload_json.contains(PROGRESS_SENTINEL),
            "progress must never leak the configured secret: {}",
            event.payload_json
        );
    }
    assert_eq!(
        harness.fixture.observer_hub.len(),
        0,
        "the observer registration must be released after dispatch"
    );
    Ok(())
}

/// Cancelling the turn *after* the child spawned must let the native adapter
/// finish its two-phase interrupt instead of the coordinator racing the token
/// and dropping the activation future. The run closes as `interrupted` and the
/// write scope is released.
#[tokio::test]
async fn fixed_program_write_cancellation_uses_the_graceful_interrupt_result() -> Result<()> {
    let harness = build_harness(|_exe, witness| {
        go_script(witness, 0, "[]", hang_line())
    })
    .await?;
    let pending = harness
        .call(&["shot", "generate"], serde_json::json!({}), false)
        .await?;
    assert_eq!(pending.admission, "waiting");
    let request_id = pending.request_id.expect("pending approval request id");
    harness.approve_request(&request_id).await?;
    let continuation = harness
        .service()
        .resume_registered_for_test(&request_id)
        .await?;

    let registry = TurnCancellationRegistry::new(4);
    let context = registry.register(
        TurnKey {
            session_id: harness.fixture.session.session_id.0.to_string(),
            turn_id: "turn-task10-cancel".to_owned(),
        },
        harness.fixture.task.task_id.0.to_string(),
    )?;
    let token = context.cancellation_token();

    let dispatch = harness.dispatch_with_turn_context(continuation, Some(&context));
    tokio::pin!(dispatch);
    let cancel_once_spawned = async {
        loop {
            if !harness.witness_lines().is_empty() {
                // `STARTED` must already be durable by the time the child ran.
                let runs = harness.runs().await.expect("ledger query");
                assert!(
                    runs.iter().any(|run| run.state == ProgramRunState::Started),
                    "STARTED must be persisted before the child spawns"
                );
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        token.cancel();
    };
    tokio::select! {
        result = &mut dispatch => {
            panic!("dispatch finished before cancellation: {:?}", result.map(|value| value["outcome"].clone()));
        }
        _ = cancel_once_spawned => {}
    }
    let output = dispatch.await?;
    assert_eq!(output["outcome"], "interrupted");
    assert_eq!(output["reason_code"], "program.interrupted");
    let runs = harness.runs().await?;
    let run = runs
        .iter()
        .find(|run| Some(run.run_id.as_str()) == output["run_id"].as_str())
        .expect("cancelled run row");
    assert_eq!(run.state, ProgramRunState::Finished);
    assert_eq!(run.outcome, Some(ProgramOutcome::Interrupted));
    assert!(
        !harness.service().program_write_lock_held_for_test(
            &harness.fixture.session.workspace_id,
            &harness.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "a cancelled write must release the write lock"
    );
    Ok(())
}

/// M5 review regressions:
/// 1. A failed/unavailable `reconcile` (`service_unavailable`, exit 7) must NOT
///    close the prior unresolved run or unblock new writes.
/// 2. An ambiguous exit (8) with non-JSON stdout must stay `outcome_unknown`.
/// 3. Reconcile omitting `intent_id` binds `prior.intent_id` into the approval
///    summary & persisted `normalized_input_json`, and a mismatched `intent_id`
///    fails with `program.intent_required`.
#[tokio::test]
async fn fixed_program_failed_reconcile_stays_blocked_and_recovery_intent_binds_early(
) -> Result<()> {
    // 1. Failing reconcile (exit 7 => service_unavailable) keeps the write gate closed.
    let failing = build_harness(|_exe, witness| go_script(witness, 7, "[]", "")).await?;
    let prior = failing.seed_unknown_write("intent_prior").await?;

    // Wrong intent_id on reconcile must fail before creating any approval.
    let mismatched = failing
        .call(
            &["pipeline", "reconcile"],
            serde_json::json!({"intent_id": "intent_wrong"}),
            false,
        )
        .await?;
    assert_eq!(mismatched.admission, "rejected");
    assert!(
        mismatched
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("program.intent_required"),
        "reconcile with wrong intent_id must be rejected: {:?}",
        mismatched.error
    );

    // Reconcile omitting `intent_id` binds `prior.intent_id` on the approval
    // card and persisted normalized input, then executes exit 7 (`service_unavailable`).
    let pending_reconcile = failing
        .call(&["pipeline", "reconcile"], serde_json::json!({}), false)
        .await?;
    assert_eq!(pending_reconcile.admission, "waiting");
    let req_id = pending_reconcile.request_id.expect("reconcile approval");
    let parsed_req_id = zen_agent_domain::ScopedApprovalRequestId::parse(&req_id)?;
    let stored_req = failing
        .fixture
        .authority
        .get_scoped_request(&parsed_req_id)
        .await?
        .expect("stored approval request");
    let arg_shape: serde_json::Value = serde_json::from_str(
        &stored_req.summary.execution_summary.argument_shape_json,
    )?;
    assert_eq!(
        arg_shape["intent_id"], prior.intent_id,
        "approval card for reconcile must bind prior.intent_id"
    );

    failing.approve_request(&req_id).await?;
    let continuation = failing
        .service()
        .resume_registered_for_test(&req_id)
        .await?;
    let persisted_input: serde_json::Value = serde_json::from_str(continuation.input_json())?;
    assert_eq!(
        persisted_input["intent_id"], prior.intent_id,
        "persisted normalized_input_json must bind prior.intent_id"
    );
    let reconcile_out = failing.dispatch(continuation).await?;
    assert_eq!(reconcile_out["outcome"], "service_unavailable");
    assert!(
        !failing
            .events()
            .await?
            .iter()
            .any(|event| event.event_kind == RuntimeEventKind::ProgramRunRecovered),
        "a failed/unavailable reconcile must not emit ProgramRunRecovered"
    );

    let still_blocked = failing
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert_eq!(still_blocked.admission, "rejected");
    assert!(
        still_blocked
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("program.reconcile_required"),
        "failed reconcile must keep subsequent writes blocked: {:?}",
        still_blocked.error
    );

    // 2. Exit 8 + non-JSON stdout on a write stays `outcome_unknown` and blocks.
    let raw_unknown = build_harness(|_exe, witness| {
        if cfg!(windows) {
            let w = toml_str(&witness.to_string_lossy());
            format!("@echo off\r\necho ran >> {w}\r\necho NOT_JSON_CRASH\r\nexit /b 8\r\n")
        } else {
            let w = witness.to_string_lossy().replace('\'', "'\\''");
            format!("#!/bin/sh\necho ran >> '{w}'\necho NOT_JSON_CRASH\nexit 8\n")
        }
    })
    .await?;
    let crashed = raw_unknown
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    let crashed_out = crashed.output.expect("exit 8 non-json output");
    assert_eq!(crashed_out["outcome"], "outcome_unknown");
    assert_eq!(crashed_out["reason_code"], "program.invalid_envelope");
    assert_eq!(crashed_out["next_read"], "pipeline reconcile");

    let blocked_after_crash = raw_unknown
        .call(&["shot", "generate"], serde_json::json!({}), true)
        .await?;
    assert_eq!(blocked_after_crash.admission, "rejected");
    assert!(
        blocked_after_crash
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("program.reconcile_required")
    );
    Ok(())
}

/// Real concurrent two-task test: while a spawned write is executing, a second
/// overlapping write in the same `(workspace, session, program)` is rejected
/// with `program.write_in_flight` at both admission and dispatch.
#[tokio::test]
async fn fixed_program_write_mutex_rejects_overlapping_spawned_write() -> Result<()> {
    let sleep_cmd = if cfg!(windows) {
        "%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe -NoProfile -NonInteractive -Command \"Start-Sleep -Seconds 15\"\r\n"
    } else {
        "sleep 15\n"
    };
    let harness = build_harness(|_exe, witness| {
        go_script(witness, 0, "[]", sleep_cmd)
    })
    .await?;
    let pending_a = harness
        .call(&["shot", "generate"], serde_json::json!({}), false)
        .await?;
    let req_a = pending_a.request_id.expect("req_a approval");
    let pending_b = harness
        .call(&["shot", "generate"], serde_json::json!({}), false)
        .await?;
    let req_b = pending_b.request_id.expect("req_b approval");
    harness.approve_request(&req_a).await?;
    harness.approve_request(&req_b).await?;
    let cont_a = harness
        .service()
        .resume_registered_for_test(&req_a)
        .await?;
    let cont_b = harness
        .service()
        .resume_registered_for_test(&req_b)
        .await?;

    let registry = TurnCancellationRegistry::new(4);
    let context = registry.register(
        TurnKey {
            session_id: harness.fixture.session.session_id.0.to_string(),
            turn_id: "turn-task10-mutex".to_owned(),
        },
        harness.fixture.task.task_id.0.to_string(),
    )?;
    let token = context.cancellation_token();
    let dispatch_a = harness.dispatch_with_turn_context(cont_a, Some(&context));
    tokio::pin!(dispatch_a);

    let overlap_check = async {
        while harness.witness_lines().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        // Admission rejects overlapping write while child A is in flight.
        let overlapped_admit = harness
            .call(&["shot", "generate"], serde_json::json!({}), false)
            .await
            .expect("admit check");
        assert_eq!(overlapped_admit.admission, "rejected");
        assert!(
            overlapped_admit
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("program.write_in_flight")
        );
        // Dispatch-time TOCTOU guard also rejects pre-approved continuation B.
        let dispatch_b_err = harness
            .dispatch(cont_b)
            .await
            .expect_err("concurrent dispatch must fail with write_in_flight")
            .to_string();
        assert!(dispatch_b_err.contains("program.write_in_flight"));
        token.cancel();
    };

    tokio::select! {
        res = &mut dispatch_a => {
            panic!("first write finished before overlap check: {res:?}");
        }
        _ = overlap_check => {}
    }
    let out_a = dispatch_a.await?;
    assert_eq!(out_a["outcome"], "interrupted");
    Ok(())
}

/// P1-1 regression: `program_runs_v1.argv_json` must scrub general secrets
/// (`--token <val>`, URL userinfo, bare `sk-...` tokens) before SQLite insert.
#[tokio::test]
async fn fixed_program_ledger_argv_json_redacts_general_secrets() -> Result<()> {
    let harness = build_harness(|_exe, witness| go_script(witness, 0, "[]", "")).await?;
    let pending = harness
        .call(
            &[
                "shot",
                "generate",
                "--token",
                "arg_token_secret_99",
                "--url",
                "https://alice:topsecret_pass@api.example.com/v1",
                "sk-live-secret-9876543210",
            ],
            serde_json::json!({}),
            false,
        )
        .await?;
    let req_id = pending.request_id.expect("approval required");
    harness.approve_request(&req_id).await?;
    let cont = harness
        .service()
        .resume_registered_for_test(&req_id)
        .await?;
    harness.dispatch(cont).await?;

    let runs = harness.runs().await?;
    assert_eq!(runs.len(), 1);
    let argv_json = &runs[0].argv_json;
    assert!(!argv_json.contains("arg_token_secret_99"), "argv_json: {argv_json}");
    assert!(!argv_json.contains("topsecret_pass"), "argv_json: {argv_json}");
    assert!(!argv_json.contains("sk-live-secret-9876543210"), "argv_json: {argv_json}");
    assert!(argv_json.contains("[REDACTED]"), "argv_json: {argv_json}");
    Ok(())
}
