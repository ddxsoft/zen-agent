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
    InMemoryProtectedSecretBackend, LocalProgramOutputArtifactStore, NativeAndLegacyToolExecutor,
    NativeLocalSandboxConfig, NativeLocalSandboxRuntime, ProtectedProgramSecretResolver,
    ProtectedSecretBackend, ProgramExecutionObserverHub, SqliteApprovalAuthorityStore,
    SqliteRuntimeStateStore, StaticExtensionCatalog, StaticPersonalPolicyEvaluator,
    StaticToolRegistry, StubChatModel, TomlRiskPolicyEvaluator,
};
use zen_agent_domain::{
    ApprovalRequestLifecycle, ApprovalScope, ApprovalTtlPolicy, BackendGeneration, ExecutionOrigin,
    PersonalBudgetLimit, PolicyDecisionOutcome, ProgramContractSpec, ProgramEnvelopeMode,
    ProgramOutcome, ProgramRegistration, ProgramRegistrySnapshot, ProgramRunRecord, ProgramRunState,
    ProgramSubcommandClass, RuntimeEventKind, RuntimeEventRecord, SecurityDigest,
    SessionLifecycleState, SessionRecord, TaskId, TaskLifecycleState, TaskRecord,
    ToolPermissionLevel, ToolPolicyRequest, ToolSpec, TrustedSessionProgramGrant,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ApprovalDecision, DecideScopedApprovalCommand,
    MarkProgramRunFinished, PolicyEvaluatorPort, ProgramOutputArtifactPort, ProgramRegistryPort,
    ProgramRunListFilter, ProgramRunStorePort, ProgramSessionTrustPort,
    ReadProgramOutputSliceQuery, RuntimeEventStorePort, SessionStorePort, TaskStorePort,
    ToolSpecQuery,
};

use crate::app::contracts::RuntimeEventJournal;
use crate::task::workflow::tool_calls::ParsedToolPrompt;
use crate::{
    app::{
        composition::{RuntimeArchitecture, RuntimeOptions},
        runtime_builder::build_sqlite_runtime_architecture_with_tooling,
        scoped_approval_handoff::{
            PreparedSandboxContinuation, ScopedApprovalAdmission, ScopedApprovalHandoffTestFault,
            ScopedApprovalRequestSnapshot,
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

/// Three-second in-script wait used to force the async promotion path without
/// exceeding the fixture's five-second managed-program timeout.
fn sleep_three_secs_line() -> &'static str {
    if cfg!(windows) {
        "%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe -NoProfile -NonInteractive -Command \"Start-Sleep -Seconds 3\"\r\n"
    } else {
        "sleep 3\n"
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

/// Line count and per-line filler of the offload fixture. 400 lines of ~330 B
/// put stdout safely above the 120 KiB assertion while staying a single
/// JSON-envelope document with a small projected envelope.
const OFFLOAD_LARGE_OUTPUT_LINES: usize = 400;
const OFFLOAD_LARGE_OUTPUT_FILLER: usize = 300;
/// Marker on the last log line, used to prove `grep_pattern` reaches the tail.
const OFFLOAD_LARGE_OUTPUT_TAIL_MARKER: &str = "LARGE_OUTPUT_LINE_00399";

fn offload_large_output_line(index: usize) -> String {
    format!(
        "LARGE_OUTPUT_LINE_{index:05}_{}",
        "x".repeat(OFFLOAD_LARGE_OUTPUT_FILLER)
    )
}

/// Fixture that emits one large, secret-bearing JSON envelope on stdout. The
/// `logs` array keeps the huge payload outside every contract pointer, so only
/// the offloaded artifact (not the inline `envelope`) carries it.
#[cfg(windows)]
fn large_output_script(state_file: &Path) -> String {
    let witness = toml_str(&state_file.to_string_lossy());
    let mut script = String::new();
    script.push_str("@echo off\r\n");
    script.push_str(&format!("set \"{WITNESS_ENV}={witness}\"\r\n"));
    script.push_str("for %%a in (%*) do (echo %%a >> \"%ZEN_T10_WITNESS%\")\r\n");
    script.push_str(
        "echo {\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"succeeded\",\"data\":{\"pipelineId\":\"pipe_7\"},\"firstBlocker\":null,\"error\":null,\"nextActions\":[{\"command\":\"anim\",\"args\":[\"pipeline\",\"reconcile\"]}],\"logs\":[\r\n",
    );
    for index in 0..OFFLOAD_LARGE_OUTPUT_LINES {
        script.push_str(&format!("echo \"{}\",\r\n", offload_large_output_line(index)));
    }
    script.push_str("echo \"SECRET=%ANIM_TOKEN%\",\r\n");
    script.push_str("echo \"END\"]\r\n");
    script.push_str("echo }\r\n");
    script.push_str("exit /b 0\r\n");
    script
}

#[cfg(unix)]
fn large_output_script(state_file: &Path) -> String {
    let witness = state_file.to_string_lossy().replace('\'', "'\\''");
    let mut script = String::new();
    script.push_str("#!/bin/sh\n");
    script.push_str(&format!(
        "for a in \"$@\"; do printf '%s\\n' \"$a\" >> '{witness}'; done\n"
    ));
    script.push_str(&format!(
        "printf '%s\\n' '{{\"schemaVersion\":\"animation.cli.result/v1\",\"status\":\"succeeded\",\"data\":{{\"pipelineId\":\"pipe_7\"}},\"firstBlocker\":null,\"error\":null,\"nextActions\":[{{\"command\":\"anim\",\"args\":[\"pipeline\",\"reconcile\"]}}],\"logs\":['\n"
    ));
    for index in 0..OFFLOAD_LARGE_OUTPUT_LINES {
        script.push_str(&format!(
            "printf '%s\\n' '\"{}\",'\n",
            offload_large_output_line(index)
        ));
    }
    script.push_str("printf '%s\\n' '\"SECRET='\"$ANIM_TOKEN\"'\",'\n");
    script.push_str("printf '%s\\n' '\"END\"]'\n");
    script.push_str("printf '%s\\n' '}'\n");
    script.push_str("exit 0\n");
    script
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
        async_wakeup: zen_agent_domain::ProgramAsyncWakeupMode::NotifyOnly,
        max_auto_resume_per_session: zen_agent_domain::DEFAULT_MAX_AUTO_RESUME_PER_SESSION,
        write_lock_scope: zen_agent_domain::ProgramWriteLockScope::Program,
        write_lock_arg_flags: Vec::new(),
        max_concurrent_writes: zen_agent_domain::DEFAULT_MAX_CONCURRENT_WRITES,
        trace_env: zen_agent_domain::ProgramTraceEnvSpec::default(),
        pre_confirm_link: None,
    })
}

/// Offload-enabled variant of [`registration`]: the same `anim` contract, with
/// a 4 KiB inline budget, a 1 MiB per-stream artifact ceiling, and no async
/// promotion (synchronous dispatch stays the path under test).
fn registration_with_offload(exe_path: &Path) -> Result<ProgramRegistration> {
    let mut registration = registration(exe_path)?;
    registration.offload_large_output = true;
    registration.output_inline_budget_bytes = 4 * 1024;
    registration.program_output_offload_max_bytes = 1024 * 1024;
    registration.async_allowed = false;
    Ok(registration)
}

/// Async-capable variant of [`registration`]: the same `anim` contract with
/// `async_allowed = true`, so a `wait_secs` smaller than the effective timeout
/// promotes the run to a background handle.
fn registration_async(exe_path: &Path) -> Result<ProgramRegistration> {
    let mut registration = registration(exe_path)?;
    registration.async_allowed = true;
    registration.default_wait_secs = None;
    Ok(registration)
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
    profile_dir: PathBuf,
    store: SqliteRuntimeStateStore,
    program_run_store: Arc<dyn ProgramRunStorePort>,
    program_registry: Arc<SwappableProgramRegistry>,
    program_output_artifacts: Arc<dyn ProgramOutputArtifactPort>,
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

    /// Drives the production `native.program.output_read` dispatch and decodes
    /// its `program_output_slice/v1` payload.
    async fn read_output_slice(&self, input: serde_json::Value) -> Result<serde_json::Value> {
        let result = self
            .service()
            .execute_program_output_read(&self.fixture.session, &input.to_string())
            .await?;
        Ok(serde_json::from_str(&result.output_json)?)
    }

    /// Drives the production `native.program.poll` dispatch and decodes its
    /// `fixed_program_poll/v1` payload.
    async fn poll_handle(&self, handle_id: &str, wait_secs: u64) -> Result<serde_json::Value> {
        let result = self
            .service()
            .execute_program_poll_for_test(
                &self.fixture.session,
                &serde_json::json!({"handle_id": handle_id, "wait_secs": wait_secs}).to_string(),
            )
            .await?;
        Ok(serde_json::from_str(&result.output_json)?)
    }

    /// Drives the production `native.program.cancel` dispatch and decodes its
    /// `fixed_program_cancel/v1` payload.
    async fn cancel_handle(&self, handle_id: &str) -> Result<serde_json::Value> {
        let result = self
            .service()
            .execute_program_cancel_for_test(
                &self.fixture.session,
                &serde_json::json!({"handle_id": handle_id}).to_string(),
            )
            .await?;
        Ok(serde_json::from_str(&result.output_json)?)
    }

    async fn registered_tool_names(&self) -> Result<Vec<String>> {
        Ok(self
            .service()
            .list_registered_tools(ToolSpecQuery::all())
            .await?
            .into_iter()
            .map(|tool| tool.name)
            .collect())
    }

    fn artifact_session_dir(&self) -> PathBuf {
        self.fixture
            .profile_dir
            .join(zen_agent_adapters::RUNTIME_OUTPUTS_DIR)
            .join(&self.fixture.session.workspace_id)
            .join(self.fixture.session.session_id.0.to_string())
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
                trust_binding: None,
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
    build_harness_with(script, false, false).await
}

/// `offload_large_output` harness variant: the same production dispatch path,
/// but with the offload registration and a real `LocalProgramOutputArtifactStore`
/// rooted at the fixture profile directory.
async fn build_harness_offload(
    script: impl FnOnce(&Path, &Path) -> String,
) -> Result<Harness> {
    build_harness_with(script, true, false).await
}

/// `async_allowed` harness variant: managed runs may promote to a background
/// handle instead of blocking the whole `wait_secs`/timeout window.
async fn build_async_harness(script: impl FnOnce(&Path, &Path) -> String) -> Result<Harness> {
    build_harness_with(script, false, true).await
}

/// `v0.28.0` `trusted_session` harness variant: the production admission and
/// dispatch path with a test `ProgramSessionTrustPort` mounted, the `anim`
/// registration optionally opted into the G2 read gate, and the run-scoped
/// `(runtime_epoch, trust_policy_revision)` pinned to the test constants.
async fn build_trust_harness(
    script: impl FnOnce(&Path, &Path) -> String,
    trusted_session_eligible: bool,
    trust: Arc<InMemoryProgramSessionTrustPort>,
) -> Result<Harness> {
    build_trust_harness_with_fault(
        script,
        trusted_session_eligible,
        trust,
        ScopedApprovalHandoffTestFault::None,
    )
    .await
}

/// Trust harness with a deterministic handoff failure injected, so the
/// "decide failed" and "resume failed" fail-closed paths are observable.
async fn build_trust_harness_with_fault(
    script: impl FnOnce(&Path, &Path) -> String,
    trusted_session_eligible: bool,
    trust: Arc<InMemoryProgramSessionTrustPort>,
    fault: ScopedApprovalHandoffTestFault,
) -> Result<Harness> {
    build_harness_inner(
        script,
        false,
        false,
        trusted_session_eligible,
        Some(trust),
        fault,
    )
    .await
}

async fn build_harness_with(
    script: impl FnOnce(&Path, &Path) -> String,
    offload_large_output: bool,
    async_allowed: bool,
) -> Result<Harness> {
    build_harness_inner(
        script,
        offload_large_output,
        async_allowed,
        false,
        None,
        ScopedApprovalHandoffTestFault::None,
    )
    .await
}

/// Trust gate on the M3 async path: the same G2 decision is made during
/// admission, then a `read` may still promote to a background handle.
async fn build_trust_async_harness(
    script: impl FnOnce(&Path, &Path) -> String,
    trusted_session_eligible: bool,
    trust: Arc<InMemoryProgramSessionTrustPort>,
) -> Result<Harness> {
    build_harness_inner(
        script,
        false,
        true,
        trusted_session_eligible,
        Some(trust),
        ScopedApprovalHandoffTestFault::None,
    )
    .await
}

async fn build_harness_inner(
    script: impl FnOnce(&Path, &Path) -> String,
    offload_large_output: bool,
    async_allowed: bool,
    trusted_session_eligible: bool,
    trust: Option<Arc<InMemoryProgramSessionTrustPort>>,
    handoff_fault: ScopedApprovalHandoffTestFault,
) -> Result<Harness> {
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
    let program_output_artifacts: Arc<dyn ProgramOutputArtifactPort> = Arc::new(
        LocalProgramOutputArtifactStore::new(profile_dir.clone())?,
    );
    let registry_digest = SecurityDigest::parse(format!("sha256:{}", "5".repeat(64)))?;
    let mut registration = if offload_large_output {
        registration_with_offload(&exe_path)?
    } else if async_allowed {
        registration_async(&exe_path)?
    } else {
        registration(&exe_path)?
    };
    if async_allowed {
        registration.async_allowed = true;
    }
    registration.trusted_session_eligible = trusted_session_eligible;
    let snapshot = ProgramRegistrySnapshot {
        registry_digest: registry_digest.clone(),
        programs: BTreeMap::from([("anim".to_owned(), registration)]),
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
    let handoff = Arc::new(
        crate::app::scoped_approval_handoff::ScopedApprovalHandoff::new(authority.clone(), ttl)
            .with_test_fault(handoff_fault),
    );
    let options = RuntimeOptions {
        sandbox_process_bridge: Some(bridge),
        scoped_approval_handoff: Some(handoff),
        program_registry: Some(program_registry.clone()),
        program_run_store: Some(program_run_store.clone()),
        program_observer_hub: observer_hub.clone(),
        program_output_artifacts: Some(program_output_artifacts.clone()),
        program_session_trust: trust.map(|port| port as Arc<dyn ProgramSessionTrustPort>),
        trust_runtime_epoch: Some(TRUST_RUNTIME_EPOCH.to_owned()),
        trust_policy_revision: Some(TRUST_POLICY_REVISION.to_owned()),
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
            profile_dir,
            store,
            program_run_store,
            program_registry,
            program_output_artifacts,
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

/// M2 Task 4: a read whose redacted output exceeds the inline budget is
/// offloaded to the session-scoped artifact store, referenced from the tool
/// result and the ledger, and can be paged back through
/// `native.program.output_read` — while the plaintext secret never reaches the
/// result or the disk artifact, and another session cannot read the slices.
#[tokio::test]
async fn fixed_program_offloads_redacted_large_output_and_reads_slices() -> Result<()> {
    let harness = build_harness_offload(|_exe, witness| large_output_script(witness)).await?;
    let call = harness
        .call(&["pipeline", "status"], serde_json::json!({}), true)
        .await?;
    assert!(call.error.is_none(), "{:?}", call.error);
    let output = call.output.expect("offloaded read output");
    assert_eq!(output["classification"], "read");
    assert_eq!(output["outcome"], "succeeded");

    // 1. The inline result keeps only a bounded preview plus the artifact refs.
    let captured_stdout_bytes = output["stdout_bytes"]
        .as_u64()
        .expect("captured stdout_bytes");
    assert!(
        captured_stdout_bytes >= 120 * 1024,
        "the executor must capture the full offload-sized stream, got {captured_stdout_bytes} bytes"
    );
    let prefix_len = output["stdout_prefix"].as_str().map_or(0, str::len);
    assert!(
        prefix_len < 120 * 1024,
        "the inline stdout preview must stay far below the captured stream"
    );
    assert!(
        output.to_string().len() < 64 * 1024,
        "the inline tool result must stay bounded, got {} bytes",
        output.to_string().len()
    );
    assert!(
        !output.to_string().contains(PROGRESS_SENTINEL),
        "the tool result must never carry the plaintext secret"
    );
    assert_eq!(
        output["redacted_secret_count"],
        serde_json::json!(1),
        "the executor must report the redacted secret literal"
    );

    let artifacts = output["output_artifacts"].clone();
    assert!(
        artifacts.is_object(),
        "an over-budget offload must attach output_artifacts: {artifacts}"
    );
    let artifact_stdout_bytes = artifacts["stdout_bytes"]
        .as_u64()
        .expect("artifact stdout_bytes");
    assert!(
        artifact_stdout_bytes >= 120 * 1024,
        "the redacted artifact must keep the whole stream, got {artifact_stdout_bytes} bytes"
    );
    assert_eq!(
        artifacts["artifact_truncated"],
        serde_json::json!(false),
        "a 1 MiB ceiling must not truncate the 120 KiB stream"
    );
    assert_eq!(
        artifacts["redacted_secret_count"],
        serde_json::json!(1)
    );
    let run_id = output["run_id"].as_str().expect("run id").to_owned();
    assert_eq!(artifacts["artifact_id"], run_id);
    assert_eq!(
        artifacts["stdout_path"],
        serde_json::json!(format!("program-outputs/{run_id}.stdout"))
    );

    // 2. The ledger row carries the same artifact reference.
    let runs = harness.runs().await?;
    let run = runs
        .iter()
        .find(|run| run.run_id == run_id)
        .expect("persisted run row");
    let ledger_refs: serde_json::Value = serde_json::from_str(
        run.artifact_refs_json
            .as_deref()
            .expect("artifact_refs_json must be persisted"),
    )?;
    assert_eq!(ledger_refs, artifacts);

    // 3. The on-disk artifact holds the redacted bytes only.
    let session_dir = harness.artifact_session_dir();
    let stdout_text = std::fs::read_to_string(session_dir.join(format!("{run_id}.stdout")))?;
    let stderr_text = std::fs::read_to_string(session_dir.join(format!("{run_id}.stderr")))?;
    assert_eq!(stdout_text.len() as u64, artifact_stdout_bytes);
    assert!(
        !stdout_text.contains(PROGRESS_SENTINEL),
        "the disk artifact must never contain the plaintext secret"
    );
    assert!(
        stdout_text.contains("[REDACTED]"),
        "the disk artifact must carry the executor's redaction marker"
    );
    assert!(!stderr_text.contains(PROGRESS_SENTINEL));

    // 4. `native.program.output_read` pages the full stream back by offsets.
    let first = harness
        .read_output_slice(serde_json::json!({"run_id": run_id, "stream": "stdout"}))
        .await?;
    assert_eq!(first["contract_kind"], "program_output_slice/v1");
    assert_eq!(first["stream"], "stdout");
    assert_eq!(first["run_id"], serde_json::json!(run_id));
    assert_eq!(first["offset_bytes"], serde_json::json!(0));
    assert_eq!(first["total_bytes"].as_u64(), Some(artifact_stdout_bytes));
    assert_eq!(first["truncated"], serde_json::json!(true));
    let first_content = first["content"].as_str().expect("slice content");
    assert!(!first_content.is_empty());
    assert!(first_content.len() <= 32 * 1024, "one slice is capped at 32 KiB");

    let mut assembled = String::new();
    let mut offset = 0u64;
    loop {
        let slice = harness
            .read_output_slice(serde_json::json!({
                "run_id": run_id,
                "stream": "stdout",
                "offset_bytes": offset,
                "limit_bytes": 32 * 1024,
            }))
            .await?;
        assembled.push_str(slice["content"].as_str().unwrap_or_default());
        if slice["truncated"] != serde_json::json!(true) {
            assert_eq!(
                slice["next_offset_bytes"].as_u64(),
                Some(artifact_stdout_bytes)
            );
            break;
        }
        let next_offset = slice["next_offset_bytes"].as_u64().expect("next offset");
        assert!(next_offset > offset, "pagination must advance");
        assert!(next_offset <= artifact_stdout_bytes);
        offset = next_offset;
    }
    assert_eq!(assembled.len() as u64, artifact_stdout_bytes);
    assert!(
        assembled.contains(OFFLOAD_LARGE_OUTPUT_TAIL_MARKER),
        "paging must reach the tail of the offloaded stream"
    );
    assert!(!assembled.contains(PROGRESS_SENTINEL));
    assert!(assembled.contains("[REDACTED]"));

    // 5. `grep_pattern` reaches the same tail without paging.
    let grep = harness
        .read_output_slice(serde_json::json!({
            "run_id": run_id,
            "stream": "stdout",
            "grep_pattern": OFFLOAD_LARGE_OUTPUT_TAIL_MARKER,
        }))
        .await?;
    assert_eq!(grep["truncated"], serde_json::json!(false));
    let grep_content = grep["content"].as_str().expect("grep content");
    assert!(grep_content.contains(OFFLOAD_LARGE_OUTPUT_TAIL_MARKER));
    assert!(!grep_content.contains(PROGRESS_SENTINEL));

    // 6. Slices are strictly session/workspace scoped.
    for (workspace_id, session_id) in [
        (
            harness.fixture.session.workspace_id.clone(),
            Uuid::new_v4().to_string(),
        ),
        (
            "ws-someone-else".to_owned(),
            harness.fixture.session.session_id.0.to_string(),
        ),
    ] {
        let cross_session = harness
            .fixture
            .program_output_artifacts
            .read_slice(ReadProgramOutputSliceQuery {
                workspace_id,
                session_id,
                run_id: run_id.clone(),
                stream: zen_agent_domain::ProgramOutputStream::Stdout,
                offset_bytes: 0,
                limit_bytes: 1024,
                grep_pattern: None,
            })
            .await;
        assert!(
            cross_session.is_err(),
            "a slice read must be bound to the owning workspace and session"
        );
    }
    Ok(())
}

/// M3 Task 6 case 1: a `wait_secs` smaller than the effective timeout promotes
/// the managed write to a background `RUNNING` handle while the write scope
/// stays held, and `native.program.poll` returns the terminal
/// `fixed_program_result/v1` payload.
#[tokio::test]
async fn fixed_program_async_wait_secs_promotes_to_running_then_completes_on_poll() -> Result<()> {
    let harness = build_async_harness(|_exe, witness| {
        go_script(
            witness,
            0,
            "[{\"command\":\"anim\",\"args\":[\"pipeline\",\"reconcile\"]}]",
            sleep_three_secs_line(),
        )
    })
    .await?;
    let call = harness
        .call(
            &["shot", "generate"],
            serde_json::json!({"wait_secs": 1}),
            true,
        )
        .await?;
    assert!(call.error.is_none(), "{:?}", call.error);
    let output = call.output.expect("async handle output");
    assert_eq!(output["contract_kind"], "fixed_program_async_handle/v1");
    assert_eq!(output["outcome"], "running");
    assert_eq!(output["program_id"], "anim");
    assert_eq!(output["subcommand"], "shot generate");
    assert_eq!(output["classification"], "write");
    assert_eq!(output["write_in_flight"], serde_json::json!(true));
    assert_eq!(output["timeout_secs"], serde_json::json!(5));
    assert_eq!(output["wait_secs"], serde_json::json!(1));
    assert_eq!(output["next_read"], "pipeline reconcile");
    let handle_id = output["handle_id"]
        .as_str()
        .expect("handle id")
        .to_owned();
    let run_id = output["run_id"].as_str().expect("run id").to_owned();
    assert!(
        handle_id.starts_with("handle_"),
        "handle id shape: {handle_id}"
    );

    // 1. The ledger is RUNNING with the handle bound; the write scope is held.
    let runs = harness.runs().await?;
    let running = runs
        .iter()
        .find(|run| run.run_id == run_id)
        .expect("RUNNING run row");
    assert_eq!(running.state, ProgramRunState::Running);
    assert_eq!(running.handle_id.as_deref(), Some(handle_id.as_str()));
    assert!(
        harness.service().program_write_lock_held_for_test(
            &harness.fixture.session.workspace_id,
            &harness.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "the background handle must keep the write scope"
    );

    // 2. An overlapping write is rejected while the handle is live.
    let overlapping = harness
        .call(
            &["shot", "generate"],
            serde_json::json!({"wait_secs": 1}),
            false,
        )
        .await?;
    assert_eq!(overlapping.admission, "rejected");
    assert!(
        overlapping
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("program.write_in_flight"),
        "overlapping write reason: {:?}",
        overlapping.error
    );

    // 3. Polling returns the original terminal projection verbatim.
    let polled = harness.poll_handle(&handle_id, 10).await?;
    assert_eq!(polled["contract_kind"], "fixed_program_poll/v1");
    assert_eq!(polled["outcome"], "finished");
    assert_eq!(polled["handle_id"], serde_json::json!(handle_id));
    let result = polled.get("result").expect("terminal result").clone();
    assert_eq!(result["contract_kind"], "fixed_program_result/v1");
    assert_eq!(result["outcome"], "succeeded");
    assert_eq!(result["run_id"], serde_json::json!(run_id));
    assert_eq!(result["classification"], "write");
    assert_eq!(result["program_id"], "anim");

    // 4. The ledger closes as FINISHED/succeeded and the scope is released.
    let runs = harness.runs().await?;
    let finished = runs
        .iter()
        .find(|run| run.run_id == run_id)
        .expect("FINISHED run row");
    assert_eq!(finished.state, ProgramRunState::Finished);
    assert_eq!(finished.outcome, Some(ProgramOutcome::Succeeded));
    assert!(
        !harness.service().program_write_lock_held_for_test(
            &harness.fixture.session.workspace_id,
            &harness.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "the write scope must be released once the handle completed"
    );

    // 5. The terminal handle is a bounded tombstone: polling again replays the
    //    same terminal projection instead of losing it.
    let second = harness.poll_handle(&handle_id, 0).await?;
    assert_eq!(second["contract_kind"], "fixed_program_poll/v1");
    assert_eq!(second["outcome"], "finished");
    assert_eq!(second["handle_id"], serde_json::json!(handle_id));
    assert_eq!(second["result"], result);
    Ok(())
}

/// M3 Task 6 case 2: `native.program.cancel` triggers the graceful two-phase
/// interrupt, closes the ledger as `FINISHED / interrupted`, and releases the
/// write scope.
#[tokio::test]
async fn fixed_program_async_cancel_sends_graceful_interrupt_and_marks_interrupted() -> Result<()> {
    let harness = build_async_harness(|_exe, witness| go_script(witness, 0, "[]", hang_line()))
        .await?;
    let call = harness
        .call(
            &["shot", "generate"],
            serde_json::json!({"wait_secs": 1}),
            true,
        )
        .await?;
    assert!(call.error.is_none(), "{:?}", call.error);
    let output = call.output.expect("async handle output");
    assert_eq!(output["outcome"], "running");
    let handle_id = output["handle_id"]
        .as_str()
        .expect("handle id")
        .to_owned();
    let run_id = output["run_id"].as_str().expect("run id").to_owned();
    assert!(
        harness.service().program_write_lock_held_for_test(
            &harness.fixture.session.workspace_id,
            &harness.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "the background handle must keep the write scope"
    );

    let cancelled = harness.cancel_handle(&handle_id).await?;
    assert_eq!(cancelled["contract_kind"], "fixed_program_cancel/v1");
    assert_eq!(cancelled["outcome"], "interrupted");
    assert_eq!(cancelled["handle_id"], serde_json::json!(handle_id));

    let runs = harness.runs().await?;
    let interrupted = runs
        .iter()
        .find(|run| run.run_id == run_id)
        .expect("interrupted run row");
    assert_eq!(interrupted.state, ProgramRunState::Finished);
    assert_eq!(interrupted.outcome, Some(ProgramOutcome::Interrupted));
    assert!(
        !harness.service().program_write_lock_held_for_test(
            &harness.fixture.session.workspace_id,
            &harness.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "a cancelled handle must release the write scope"
    );

    // Repeating the cancel reports the same terminal truth (the run really is
    // interrupted); it never flips to a false "already_finished".
    let again = harness.cancel_handle(&handle_id).await?;
    assert_eq!(again["contract_kind"], "fixed_program_cancel/v1");
    assert_eq!(again["outcome"], "interrupted");
    Ok(())
}

/// Team risk policy used to prove `native.program.poll`/`cancel` fail closed in
/// the team edition. Mirrors `packaging/policies/team-risk-policy.toml`.
const TEAM_RISK_POLICY: &str = r#"
schema_revision = 1

[risk]
read_workspace = "allow"
write_workspace = "allow"
execute_process = "approve_session"
external_mutation = "approve_once"
sensitive_shared = "approve_maintainer"
"#;

/// M3 Task 6 case 3: the async control tools are invisible without an
/// `async_allowed` program, denied by the team policy, blocked by Plan Mode, and
/// sandbox-only in the personal edition.
#[tokio::test]
async fn fixed_program_async_tools_hidden_when_no_program_allows_async_and_denied_in_team(
) -> Result<()> {
    let sync_harness = build_harness(|_exe, witness| default_script(witness)).await?;
    let names = sync_harness.registered_tool_names().await?;
    assert!(
        names.iter().any(|name| name == "native.program.run"),
        "the base program tool must stay registered: {names:?}"
    );
    assert!(
        !names.iter().any(|name| name == "native.program.poll"),
        "poll must stay hidden when no program allows async: {names:?}"
    );
    assert!(
        !names.iter().any(|name| name == "native.program.cancel"),
        "cancel must stay hidden when no program allows async: {names:?}"
    );

    let async_harness = build_async_harness(|_exe, witness| default_script(witness)).await?;
    let tools = async_harness
        .service()
        .list_registered_tools(ToolSpecQuery::all())
        .await?;
    let poll = tools
        .iter()
        .find(|tool| tool.name == "native.program.poll")
        .expect("native.program.poll registration");
    assert_eq!(poll.permission_level, ToolPermissionLevel::Read);
    assert_eq!(poll.toolset, "program");
    assert_eq!(poll.max_result_bytes, Some(64 * 1024));
    let cancel = tools
        .iter()
        .find(|tool| tool.name == "native.program.cancel")
        .expect("native.program.cancel registration");
    assert_eq!(cancel.permission_level, ToolPermissionLevel::Execute);
    assert_eq!(cancel.toolset, "program");

    // Team edition denies both managed-async control tools outright.
    let team_tools = vec![poll.clone(), cancel.clone()];
    let team_policy = TomlRiskPolicyEvaluator::from_toml(TEAM_RISK_POLICY, &team_tools)?;
    for tool in &team_tools {
        let decision = team_policy
            .evaluate_tool_request(
                ToolPolicyRequest::test_tool(&tool.name).with_registered_tool(tool),
            )
            .await?;
        assert_eq!(
            decision.outcome,
            PolicyDecisionOutcome::Deny,
            "the team policy must deny {}",
            tool.name
        );
        assert_eq!(decision.reason, "program.team_edition_denied");
    }

    // Plan Mode blocks both, including the read-only poll.
    assert!(!crate::app::tool_hooks::is_plan_mode_allowed_tool(
        "native.program.poll",
        &ToolPermissionLevel::Read
    ));
    assert!(!crate::app::tool_hooks::is_plan_mode_allowed_tool(
        "native.program.cancel",
        &ToolPermissionLevel::Execute
    ));

    // Personal edition: poll is a read-only sandbox operation and cancel is a
    // workspace-shell operation, so neither adds an approval prompt.
    let personal = StaticPersonalPolicyEvaluator::new();
    let poll_decision = personal
        .evaluate_tool_request(ToolPolicyRequest::test_tool("native.program.poll"))
        .await?;
    assert_eq!(poll_decision.outcome, PolicyDecisionOutcome::Allow);
    assert_eq!(poll_decision.sandbox_profile_name, "WORKSPACE_READ");
    let cancel_decision = personal
        .evaluate_tool_request(ToolPolicyRequest::test_tool("native.program.cancel"))
        .await?;
    assert_eq!(cancel_decision.outcome, PolicyDecisionOutcome::Allow);
    assert_eq!(cancel_decision.sandbox_profile_name, "WORKSPACE_SHELL");
    Ok(())
}

/// M3 Task 6 guard rails: an over-timeout `wait_secs` is rejected during
/// admission, and a program that did not opt into async promotion ignores a
/// smaller wait budget and keeps the v0.30.1 blocking contract.
#[tokio::test]
async fn fixed_program_async_wait_secs_validation_and_non_async_blocking_are_preserved(
) -> Result<()> {
    let async_harness = build_async_harness(|_exe, witness| default_script(witness)).await?;
    let rejected = async_harness
        .call(
            &["shot", "generate"],
            serde_json::json!({"wait_secs": 6}),
            false,
        )
        .await?;
    assert_eq!(rejected.admission, "rejected");
    assert!(
        rejected
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("program.timeout_invalid"),
        "a wait budget above the effective timeout must be rejected: {:?}",
        rejected.error
    );

    // No async_allowed => a smaller wait budget can never promote the run.
    let sync_harness = build_harness(|_exe, witness| default_script(witness)).await?;
    let blocked = sync_harness
        .call(
            &["pipeline", "status"],
            serde_json::json!({"wait_secs": 1}),
            true,
        )
        .await?;
    assert!(blocked.error.is_none(), "{:?}", blocked.error);
    let output = blocked.output.expect("synchronous read output");
    assert_eq!(output["contract_kind"], "fixed_program_result/v1");
    assert_eq!(output["outcome"], "succeeded");
    assert!(
        output.get("handle_id").is_none(),
        "a non-async program must never hand back a background handle: {output:?}"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// M4 Task 7: the `v0.28.0` `trusted_session` G2 read eligibility gate.
//
// `ProgramSessionTrustPort` is a test double here: v0.28.0's trust store is not
// part of this crate, so the gate is exercised against a real approval
// authority, a real SQLite journal, and a real native-local dispatch, with only
// the trust lookups faked.
// ---------------------------------------------------------------------------

const TRUST_RUNTIME_EPOCH: &str = "epoch-m4-test";
const TRUST_POLICY_REVISION: &str = "trust-policy-m4-test";
/// Positional flag carried by the trusted read's argv. The audit payload must
/// never echo it.
const TRUST_ARGV_SENTINEL: &str = "TRUSTED_SESSION_ARGV_SENTINEL_9f3c";

/// One queued `ProgramSessionTrustPort` response, used to model a grant that
/// changes between the pre-check and the pre-decision re-validation.
enum TrustPortResponse {
    Grant(TrustedSessionProgramGrant),
    None,
    Error(String),
}

/// Test `ProgramSessionTrustPort`: one injectable grant, a `None` mode, an
/// injectable store error, and an optional per-call response queue, so every
/// fail-closed branch (including TOCTOU) is reachable.
#[derive(Default)]
struct InMemoryProgramSessionTrustPort {
    grant: std::sync::Mutex<Option<TrustedSessionProgramGrant>>,
    error: std::sync::Mutex<Option<String>>,
    queued: std::sync::Mutex<std::collections::VecDeque<TrustPortResponse>>,
    calls: AtomicUsize,
}

impl InMemoryProgramSessionTrustPort {
    fn set_grant(&self, grant: Option<TrustedSessionProgramGrant>) {
        *self.grant.lock().expect("trust grant lock") = grant;
    }

    fn set_error(&self, message: impl Into<String>) {
        *self.error.lock().expect("trust error lock") = Some(message.into());
    }

    fn clear_error(&self) {
        *self.error.lock().expect("trust error lock") = None;
    }

    fn queue_responses(&self, responses: Vec<TrustPortResponse>) {
        let mut queued = self.queued.lock().expect("trust queue lock");
        queued.clear();
        queued.extend(responses);
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ProgramSessionTrustPort for InMemoryProgramSessionTrustPort {
    async fn resolve_active_grant(
        &self,
        _workspace_id: &str,
        _session_id: &str,
    ) -> Result<Option<TrustedSessionProgramGrant>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let queued = self.queued.lock().expect("trust queue lock").pop_front();
        if let Some(response) = queued {
            return match response {
                TrustPortResponse::Grant(grant) => Ok(Some(grant)),
                TrustPortResponse::None => Ok(None),
                TrustPortResponse::Error(message) => Err(anyhow::anyhow!(message)),
            };
        }
        if let Some(message) = self.error.lock().expect("trust error lock").clone() {
            return Err(anyhow::anyhow!(message));
        }
        Ok(self.grant.lock().expect("trust grant lock").clone())
    }
}

/// A full valid G2 grant for the fixture session, optionally drifted by the
/// caller to exercise one ineligibility dimension at a time.
fn eligible_trust_grant_with(
    session: &SessionRecord,
    mutate: impl FnOnce(&mut TrustedSessionProgramGrant),
) -> TrustedSessionProgramGrant {
    let mut grant = TrustedSessionProgramGrant {
        trust_id: "trust-m4-test".to_owned(),
        workspace_id: session.workspace_id.clone(),
        session_id: session.session_id.0.to_string(),
        runtime_epoch: TRUST_RUNTIME_EPOCH.to_owned(),
        trust_policy_revision: TRUST_POLICY_REVISION.to_owned(),
        trusted_workspace: true,
        local_operator_confirmed: true,
        revoked: false,
        expires_at: OffsetDateTime::now_utc() + time::Duration::hours(1),
    };
    mutate(&mut grant);
    grant
}

fn eligible_trust_grant(session: &SessionRecord) -> TrustedSessionProgramGrant {
    eligible_trust_grant_with(session, |_| {})
}

async fn auto_approved_events(harness: &Harness) -> Result<Vec<RuntimeEventRecord>> {
    Ok(harness
        .events()
        .await?
        .into_iter()
        .filter(|event| event.event_kind == RuntimeEventKind::ApprovalTrustAutoApproved)
        .collect())
}

/// Asserts a call took the manual `Once` path: it waits for an approval card,
/// emits no trust audit event, and never spawns the child.
async fn assert_manual_waiting(harness: &Harness, call: &CallResult, label: &str) -> Result<()> {
    assert_eq!(
        call.admission, "waiting",
        "{label}: must fall back to manual approval"
    );
    assert!(
        call.request_id.is_some(),
        "{label}: manual approval must surface a request id"
    );
    assert!(
        auto_approved_events(harness).await?.is_empty(),
        "{label}: must not emit approval.trust.auto_approved"
    );
    assert!(
        harness.witness_lines().is_empty(),
        "{label}: no child may be spawned without a human decision"
    );
    Ok(())
}

/// M4 Task 7 case 1: an eligible `read` under an active, healthy
/// `trusted_session` grant skips the first-class human prompt, but still goes
/// through a real `ApprovalRequest` recorded as an approved `Once` decision and
/// emits the binding-preserving `approval.trust.auto_approved` audit event.
#[tokio::test]
async fn trusted_session_auto_approves_eligible_read_with_once_record_and_audit() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness = build_trust_harness(
        |_exe, witness| {
            go_script(
                witness,
                0,
                "[{\"command\":\"anim\",\"args\":[\"pipeline\",\"reconcile\"]}]",
                "",
            )
        },
        true,
        trust.clone(),
    )
    .await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    let call = harness
        .call(
            &["doctor", &format!("--note={TRUST_ARGV_SENTINEL}")],
            serde_json::json!({}),
            false,
        )
        .await?;
    assert!(call.error.is_none(), "{:?}", call.error);
    assert_ne!(
        call.admission, "waiting",
        "an eligible trusted_session read must not wait for a human prompt"
    );
    assert!(
        call.request_id.is_none(),
        "auto approval must not surface a manual request id"
    );
    let output = call.output.expect("trusted read output");
    assert_eq!(output["contract_kind"], "fixed_program_result/v1");
    assert_eq!(output["outcome"], "succeeded");
    assert_eq!(output["classification"], "read");
    assert!(
        harness
            .witness_lines()
            .iter()
            .any(|line| line.trim() == "doctor"),
        "the trusted read must actually reach the child: {:?}",
        harness.witness_lines()
    );

    // 1. Exactly one audit event carrying the full trust binding.
    let events = auto_approved_events(&harness).await?;
    assert_eq!(
        events.len(),
        1,
        "exactly one approval.trust.auto_approved event is expected"
    );
    let payload: serde_json::Value = serde_json::from_str(&events[0].payload_json)?;
    for field in [
        "trust_id",
        "program_registry_digest",
        "executable_sha256",
        "trust_policy_revision",
        "runtime_epoch",
        "intent_id",
        "run_approval_digest",
        "program_id",
        "subcommand",
        "classification",
        "workspace_id",
        "session_id",
    ] {
        assert!(
            payload.get(field).is_some(),
            "audit payload must bind `{field}`: {payload}"
        );
    }
    assert_eq!(payload["trust_id"], "trust-m4-test");
    assert_eq!(payload["runtime_epoch"], TRUST_RUNTIME_EPOCH);
    assert_eq!(payload["trust_policy_revision"], TRUST_POLICY_REVISION);
    assert_eq!(payload["program_id"], "anim");
    assert_eq!(payload["subcommand"], "doctor");
    assert_eq!(payload["classification"], "read");
    // P2-1: the audit payload names its source, the exact scoped tool, the
    // sorted risk set, and the execution identity it binds.
    assert_eq!(payload["source"], "trusted_session");
    assert_eq!(payload["tool"], "native.program.run:anim:read");
    assert_eq!(
        payload["risk_classes"],
        serde_json::json!(["read", "process_execute"]),
        "risk classes must be a deterministic sorted array: {payload}"
    );
    assert!(
        !payload["execution_id"]
            .as_str()
            .unwrap_or_default()
            .is_empty(),
        "the audit payload must bind the execution identity: {payload}"
    );
    assert_eq!(
        payload["workspace_id"],
        harness.fixture.session.workspace_id.as_str()
    );
    assert_eq!(
        payload["session_id"],
        harness.fixture.session.session_id.0.to_string().as_str()
    );
    // 2. The audit event never carries argv, secrets, or output.
    for forbidden in [
        TRUST_ARGV_SENTINEL,
        PROGRESS_SENTINEL,
        "ANIM_TOKEN",
        "--json",
        "\"argv\"",
    ] {
        assert!(
            !events[0].payload_json.contains(forbidden),
            "audit payload must not contain `{forbidden}`: {}",
            events[0].payload_json
        );
    }

    // 3. The auto approval is a real authority record, decided Once (never a
    //    reusable Session grant) and bound to the local-interactive origin.
    let request_id = payload["request_id"]
        .as_str()
        .expect("audit payload binds the approval request id");
    let record = harness
        .fixture
        .authority
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(
            request_id,
        )?)
        .await?
        .expect("the auto-approved scoped request must exist");
    assert!(
        matches!(
            record.state,
            ApprovalRequestLifecycle::Approved | ApprovalRequestLifecycle::Consumed
        ),
        "the trusted request must be approved (dispatch consumes Once): {:?}",
        record.state
    );
    assert_eq!(
        record.effective_scope,
        Some(ApprovalScope::Once),
        "trusted_session must approve with Once, never a reusable Session grant"
    );
    assert_eq!(record.origin, ExecutionOrigin::LocalInteractive);
    assert_eq!(
        payload["execution_id"],
        record.requested_execution_id.to_string(),
        "the audit execution id must equal the approved request's execution id"
    );
    assert!(
        record.tool_name.ends_with(":read"),
        "only read subcommands are auto-approved: {}",
        record.tool_name
    );
    assert!(
        record
            .decision_note
            .as_deref()
            .unwrap_or_default()
            .contains("trusted_session"),
        "the approval note must record the trusted_session origin: {:?}",
        record.decision_note
    );
    // 4. The typed trust binding is persisted on the authority record, not just
    //    embedded in the free-form decision note.
    let binding = record
        .trust_binding
        .as_ref()
        .expect("the auto-approved record must persist a typed trust binding");
    assert_eq!(binding.trust_id, "trust-m4-test");
    assert_eq!(binding.runtime_epoch, TRUST_RUNTIME_EPOCH);
    assert_eq!(binding.trust_policy_revision, TRUST_POLICY_REVISION);
    assert_eq!(
        binding.program_registry_digest,
        harness.fixture.registry_digest
    );
    let registration = harness
        .fixture
        .program_registry
        .inner
        .read()
        .await
        .programs
        .get("anim")
        .expect("anim registration")
        .clone();
    assert_eq!(binding.executable_sha256, registration.executable_sha256);
    assert_eq!(
        binding.run_approval_digest.as_str(),
        payload["run_approval_digest"]
            .as_str()
            .expect("audit payload carries the run approval digest")
    );
    assert_eq!(trust.calls(), 2, "the gate must resolve the grant twice");
    Ok(())
}

/// M4 review P1-4: the gate re-resolves and re-validates the grant with a fresh
/// clock immediately before the authority decision, so a grant that disappears
/// or is revoked between the pre-check and the decision cannot auto-approve.
#[tokio::test]
async fn trusted_session_revalidates_the_grant_before_deciding() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness =
        build_trust_harness(|_exe, witness| default_script(witness), true, trust.clone()).await?;
    let session = harness.fixture.session.clone();

    // 1. The grant vanished between the two lookups: manual fallback.
    let first_valid = eligible_trust_grant(&session);
    trust.queue_responses(vec![
        TrustPortResponse::Grant(first_valid),
        TrustPortResponse::None,
    ]);
    let vanished = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert!(
        vanished.error.is_none(),
        "a failed re-validation must fall back, not fail the call: {:?}",
        vanished.error
    );
    assert_eq!(vanished.admission, "waiting");
    assert_eq!(trust.calls(), 2, "the gate must resolve the grant twice");
    let request_id = vanished.request_id.expect("manual fallback request id");
    let record = harness
        .fixture
        .authority
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(
            &request_id,
        )?)
        .await?
        .expect("fallback request");
    assert_eq!(record.state, ApprovalRequestLifecycle::Pending);
    assert!(record.trust_binding.is_none());
    assert!(harness.witness_lines().is_empty());
    assert!(harness.runs().await?.is_empty());
    assert!(
        auto_approved_events(&harness).await?.is_empty(),
        "a grant that fails re-validation must produce no auto-approval audit"
    );

    // 2. The grant is revoked between the two lookups: manual fallback.
    let second_valid = eligible_trust_grant(&session);
    let revoked = eligible_trust_grant_with(&session, |grant| grant.revoked = true);
    trust.queue_responses(vec![
        TrustPortResponse::Grant(second_valid),
        TrustPortResponse::Grant(revoked),
    ]);
    let revoked_race = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert!(revoked_race.error.is_none(), "{:?}", revoked_race.error);
    assert_eq!(revoked_race.admission, "waiting");
    assert_eq!(trust.calls(), 4);
    assert!(harness.witness_lines().is_empty());
    assert!(harness.runs().await?.is_empty());
    assert!(auto_approved_events(&harness).await?.is_empty());
    Ok(())
}

/// A human `Once` approval must never fabricate a trust binding; the new column
/// stays NULL for every non-trust decision.
#[tokio::test]
async fn human_approval_leaves_the_persisted_trust_binding_null() -> Result<()> {
    let harness = build_harness(|_exe, witness| default_script(witness)).await?;
    let call = harness
        .call(&["doctor"], serde_json::json!({}), true)
        .await?;
    assert!(call.error.is_none(), "{:?}", call.error);
    assert_eq!(call.admission, "approved");
    let request_id = call.request_id.expect("manual approval request id");
    let record = harness
        .fixture
        .authority
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(
            &request_id,
        )?)
        .await?
        .expect("the manually approved request must exist");
    assert!(
        record.trust_binding.is_none(),
        "a human decision must leave trust_binding NULL: {:?}",
        record.trust_binding
    );
    Ok(())
}

/// M4 Task 7 case 2: every non-qualifying dimension falls back to manual `Once`
/// approval and never records a trust auto-approval.
#[tokio::test]
async fn trusted_session_never_bypasses_write_acp_ineligible_revoked_expired_or_stale_epoch(
) -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness =
        build_trust_harness(|_exe, witness| default_script(witness), true, trust.clone()).await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    // 1. `write` is never auto-approved, even under a fully active trust, and
    //    never even consults the trust store.
    let write = harness
        .call(&["shot", "generate"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &write, "write").await?;
    assert_eq!(
        trust.calls(),
        0,
        "a write must not query the trusted_session trust store at all"
    );

    // 2. A registration that did not opt into the G2 gate is built as its own
    //    snapshot, so its registry digest stays consistent with its contents.
    let ineligible_trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let ineligible_harness = build_trust_harness(
        |_exe, witness| default_script(witness),
        false,
        ineligible_trust.clone(),
    )
    .await?;
    ineligible_trust.set_grant(Some(eligible_trust_grant(
        &ineligible_harness.fixture.session,
    )));
    let ineligible = ineligible_harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(
        &ineligible_harness,
        &ineligible,
        "trusted_session_eligible=false",
    )
    .await?;

    // 3. Revoked grant.
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.revoked = true,
    )));
    let revoked = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &revoked, "revoked grant").await?;

    // 4. Expired grant, including the exact `now == expires_at` boundary.
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.expires_at = OffsetDateTime::now_utc(),
    )));
    let expired_now = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &expired_now, "expires_at == now").await?;
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.expires_at = OffsetDateTime::now_utc() - time::Duration::seconds(1),
    )));
    let expired = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &expired, "expired grant").await?;

    // 5. Service-restart staleness: an epoch minted by another process instance.
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.runtime_epoch = "epoch-from-another-service-instance".to_owned(),
    )));
    let stale_epoch = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &stale_epoch, "stale runtime_epoch").await?;

    // 6. Policy-config staleness: a revision this process did not compute.
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.trust_policy_revision = "trust-policy-from-another-config".to_owned(),
    )));
    let stale_revision = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &stale_revision, "stale trust_policy_revision").await?;

    // 7. Runtime-profile conditions.
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.trusted_workspace = false,
    )));
    let untrusted_workspace = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &untrusted_workspace, "untrusted workspace").await?;
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| grant.local_operator_confirmed = false,
    )));
    let unconfirmed = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &unconfirmed, "operator unconfirmed").await?;

    // 8. Grant/target mismatch (`covers_target`): another workspace and session.
    trust.set_grant(Some(eligible_trust_grant_with(
        &harness.fixture.session,
        |grant| {
            grant.workspace_id = "ws-other".to_owned();
            grant.session_id = "00000000-0000-4000-8000-000000000000".to_owned();
        },
    )));
    let cross_session = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &cross_session, "cross-session grant").await?;

    // 9. Trust-store outage fails closed into the manual path.
    trust.set_error("trust.store_unavailable (test)");
    let store_error = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &store_error, "trust store error").await?;
    trust.clear_error();

    // 10. ACP ingress never qualifies, even with a grant that claims
    //     local-interactive health. Restricting the session is one-way, so this
    //     runs last.
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));
    harness
        .fixture
        .store
        .restrict_session_ingress(
            &harness.fixture.session.session_id,
            Some(ExecutionOrigin::Acp),
        )
        .await?;
    let acp = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert_manual_waiting(&harness, &acp, "ACP origin").await?;

    Ok(())
}

/// M4 Task 7 / M3 interaction: a trusted `read` promoted to a background handle
/// still goes through the same G2 gate at admission, and the async promotion
/// happens only after the real `Once` approval is recorded.
#[tokio::test]
async fn trusted_session_auto_approves_read_before_async_promotion() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness = build_trust_async_harness(
        |_exe, witness| go_script(witness, 0, "[]", sleep_three_secs_line()),
        true,
        trust.clone(),
    )
    .await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    let call = harness
        .call(
            &["pipeline", "status"],
            serde_json::json!({"wait_secs": 1}),
            false,
        )
        .await?;
    assert!(call.error.is_none(), "{:?}", call.error);
    assert_ne!(call.admission, "waiting");
    assert!(call.request_id.is_none());
    let output = call.output.expect("trusted async read handle");
    assert_eq!(output["contract_kind"], "fixed_program_async_handle/v1");
    assert_eq!(output["outcome"], "running");
    assert_eq!(output["classification"], "read");
    let handle_id = output["handle_id"].as_str().expect("handle id").to_owned();
    assert_eq!(
        auto_approved_events(&harness).await?.len(),
        1,
        "the trusted read must be audited exactly once before promotion"
    );

    let polled = harness.poll_handle(&handle_id, 10).await?;
    assert_eq!(polled["contract_kind"], "fixed_program_poll/v1");
    assert_eq!(polled["outcome"], "finished");
    assert_eq!(polled["result"]["outcome"], "succeeded");
    Ok(())
}

/// M4 final review P1-1/P1-2: an audit append failure after the authority
/// transition must end in an explicit rejection (never WAITING_APPROVAL on a
/// withdrawn request), with the request made non-resumable.
#[tokio::test]
async fn trusted_session_fails_closed_when_audit_append_fails() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness =
        build_trust_harness(|_exe, witness| default_script(witness), true, trust.clone()).await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    let journal = Arc::new(FailingAutoApprovalJournal::new(
        harness.service().deps.journal.clone(),
    ));
    let service = harness.service().with_journal_for_test(journal.clone());
    let task = harness.new_task().await?;
    let prompt = ParsedToolPrompt {
        requested_tool_name: "native.program.run".to_owned(),
        input_json: serde_json::json!({"program_id": "anim", "argv": ["doctor"]}).to_string(),
        provider_tool_call_id: Some("call-audit-fail".to_owned()),
    };
    let error = service
        .admit_fixed_program(
            &harness.fixture.session,
            &task,
            &prompt,
            "tool_prompt",
            "FIXED_PROGRAM",
            1,
        )
        .await
        .err()
        .expect("a failed audit append must reject the call, not return a waiting card");
    assert_eq!(
        error.to_string(),
        "approval.trust.audit_unavailable",
        "the rejection must name the audit failure"
    );
    assert_eq!(
        journal.attempts(),
        1,
        "the gate must attempt the audit append after approving"
    );
    assert!(
        harness.witness_lines().is_empty(),
        "no child may be spawned when the audit append fails"
    );
    assert!(
        harness.runs().await?.is_empty(),
        "no program.run.started ledger row may be created"
    );
    assert!(
        auto_approved_events(&harness).await?.is_empty(),
        "the failed audit append must leave no audit event"
    );

    // A real rejection, not a waiting task: the task never enters
    // WAITING_APPROVAL for a request that can no longer be approved.
    let task_after = harness
        .fixture
        .store
        .get_task(&task.task_id)
        .await?
        .expect("task row");
    assert_ne!(
        task_after.lifecycle_state,
        TaskLifecycleState::WaitingApproval,
        "a withdrawn auto-approval must not park the task in WAITING_APPROVAL"
    );

    // The approval is retracted: `Stale` plus a retired continuation means the
    // un-audited authority can never be executed or resumed.
    let record = harness
        .fixture
        .authority
        .get_latest_scoped_request_for_task(&task.task_id)
        .await?
        .expect("the withdrawn request must still be visible");
    assert_eq!(
        record.state,
        ApprovalRequestLifecycle::Stale,
        "an un-audited auto-approval must be withdrawn"
    );
    let resume = service
        .resume_registered_for_test(&record.request_id.to_string())
        .await;
    assert!(
        resume.is_err(),
        "a withdrawn auto-approval must not hand out a continuation"
    );

    // A late manual approve is idempotently resolved, never a conflict loop.
    assert_manual_retry_is_not_a_conflict(&harness, &record).await?;
    Ok(())
}

/// M4 final review P1-3: a decision failure leaves the request pending for a
/// human and must neither emit the trust audit event nor hard-fail the tool call.
#[tokio::test]
async fn trusted_session_decide_failure_falls_back_without_audit() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness = build_trust_harness_with_fault(
        |_exe, witness| default_script(witness),
        true,
        trust.clone(),
        ScopedApprovalHandoffTestFault::DecideFails,
    )
    .await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    let call = harness
        .call(&["doctor"], serde_json::json!({}), false)
        .await?;
    assert!(
        call.error.is_none(),
        "a failed auto-approval must fall back, not fail the call: {:?}",
        call.error
    );
    assert_eq!(call.admission, "waiting");
    let request_id = call.request_id.expect("manual fallback request id");
    assert!(harness.witness_lines().is_empty());
    assert!(harness.runs().await?.is_empty());
    assert!(
        auto_approved_events(&harness).await?.is_empty(),
        "no approval happened, so no auto-approval audit may exist"
    );

    let record = harness
        .fixture
        .authority
        .get_scoped_request(&zen_agent_domain::ScopedApprovalRequestId::parse(
            &request_id,
        )?)
        .await?
        .expect("the fallback request must exist");
    assert_eq!(record.state, ApprovalRequestLifecycle::Pending);
    assert!(record.trust_binding.is_none());
    Ok(())
}

/// M4 final review P1-1: a resume failure after the decision is retracted and
/// ends in an explicit rejection; the audit event records the real approval that
/// was then withdrawn, and no waiting card is offered for a stale request.
#[tokio::test]
async fn trusted_session_resume_failure_retracts_the_approval_without_execution() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness = build_trust_harness_with_fault(
        |_exe, witness| default_script(witness),
        true,
        trust.clone(),
        ScopedApprovalHandoffTestFault::ResumeFails,
    )
    .await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    let task = harness.new_task().await?;
    let prompt = ParsedToolPrompt {
        requested_tool_name: "native.program.run".to_owned(),
        input_json: serde_json::json!({"program_id": "anim", "argv": ["doctor"]}).to_string(),
        provider_tool_call_id: Some("call-resume-fail".to_owned()),
    };
    let error = harness
        .service()
        .admit_fixed_program(
            &harness.fixture.session,
            &task,
            &prompt,
            "tool_prompt",
            "FIXED_PROGRAM",
            1,
        )
        .await
        .err()
        .expect("a failed resume must reject the call, not return a waiting card");
    assert_eq!(
        error.to_string(),
        "approval.trust.continuation_unavailable",
        "the rejection must name the continuation failure"
    );
    assert!(harness.witness_lines().is_empty());
    assert!(harness.runs().await?.is_empty());
    assert_eq!(
        auto_approved_events(&harness).await?.len(),
        1,
        "the authority decision did happen, so its audit event is truthful"
    );
    let task_after = harness
        .fixture
        .store
        .get_task(&task.task_id)
        .await?
        .expect("task row");
    assert_ne!(
        task_after.lifecycle_state,
        TaskLifecycleState::WaitingApproval,
        "a withdrawn auto-approval must not park the task in WAITING_APPROVAL"
    );

    let record = harness
        .fixture
        .authority
        .get_latest_scoped_request_for_task(&task.task_id)
        .await?
        .expect("the withdrawn request must exist");
    assert_eq!(
        record.state,
        ApprovalRequestLifecycle::Stale,
        "a continuation that could not be issued must be withdrawn"
    );
    assert!(
        record.trust_binding.is_some(),
        "the persisted binding records the (retracted) trusted decision"
    );
    assert!(
        harness
            .service()
            .resume_registered_for_test(&record.request_id.to_string())
            .await
            .is_err(),
        "a withdrawn continuation must not be resumable"
    );
    assert_manual_retry_is_not_a_conflict(&harness, &record).await?;
    Ok(())
}

/// M4 final review P1-2(b): even when the withdrawal's state transition fails,
/// the continuation is retired so no continuation can be handed out; the call
/// still ends in an explicit rejection.
#[tokio::test]
async fn trusted_session_withdraw_failure_never_yields_a_resumable_continuation() -> Result<()> {
    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let harness = build_trust_harness_with_fault(
        |_exe, witness| default_script(witness),
        true,
        trust.clone(),
        ScopedApprovalHandoffTestFault::WithdrawTransitionFails,
    )
    .await?;
    trust.set_grant(Some(eligible_trust_grant(&harness.fixture.session)));

    let journal = Arc::new(FailingAutoApprovalJournal::new(
        harness.service().deps.journal.clone(),
    ));
    let service = harness.service().with_journal_for_test(journal.clone());
    let task = harness.new_task().await?;
    let prompt = ParsedToolPrompt {
        requested_tool_name: "native.program.run".to_owned(),
        input_json: serde_json::json!({"program_id": "anim", "argv": ["doctor"]}).to_string(),
        provider_tool_call_id: Some("call-withdraw-fail".to_owned()),
    };
    let error = service
        .admit_fixed_program(
            &harness.fixture.session,
            &task,
            &prompt,
            "tool_prompt",
            "FIXED_PROGRAM",
            1,
        )
        .await
        .err()
        .expect("a failed withdrawal must still reject the call");
    assert_eq!(error.to_string(), "approval.trust.audit_unavailable");
    assert!(
        harness.witness_lines().is_empty(),
        "no child may be spawned"
    );
    assert!(harness.runs().await?.is_empty());

    let record = harness
        .fixture
        .authority
        .get_latest_scoped_request_for_task(&task.task_id)
        .await?
        .expect("the request must exist");
    // The injected transition failure leaves the state unchanged...
    assert_eq!(record.state, ApprovalRequestLifecycle::Approved);
    // ...but the retired continuation makes it non-resumable anyway.
    assert!(
        service
            .resume_registered_for_test(&record.request_id.to_string())
            .await
            .is_err(),
        "a failed withdrawal must still retire the continuation"
    );
    Ok(())
}

/// A late manual approve of a withdrawn trust request must resolve
/// idempotently (`AlreadyResolved`), never surface `approval.request.conflict`.
async fn assert_manual_retry_is_not_a_conflict(
    harness: &Harness,
    record: &zen_agent_domain::ScopedApprovalRequestRecord,
) -> Result<()> {
    let outcome = harness
        .fixture
        .authority
        .decide_scoped_request(DecideScopedApprovalCommand {
            trusted_actor: None,
            request_id: record.request_id.clone(),
            expected_updated_at: record.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Once,
            actor: "owner".to_owned(),
            note: "manual retry after trust fallback".to_owned(),
            trust_binding: None,
            ttl_policy: ApprovalTtlPolicy::new(600, 3600, 3600)?,
            now: OffsetDateTime::now_utc(),
        })
        .await?;
    assert!(
        matches!(
            outcome,
            zen_agent_ports::DecideScopedApprovalOutcome::AlreadyResolved(_)
        ),
        "a late approve must be AlreadyResolved, not a conflict: {outcome:?}"
    );
    Ok(())
}

/// Journal wrapper that fails only the trust audit append, so the fail-closed
/// path can be observed while the rest of the runtime keeps working.
struct FailingAutoApprovalJournal {
    inner: Arc<dyn RuntimeEventJournal>,
    attempts: AtomicUsize,
}

impl FailingAutoApprovalJournal {
    fn new(inner: Arc<dyn RuntimeEventJournal>) -> Self {
        Self {
            inner,
            attempts: AtomicUsize::new(0),
        }
    }

    fn attempts(&self) -> usize {
        self.attempts.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl RuntimeEventJournal for FailingAutoApprovalJournal {
    async fn archivist_latest_sequence(
        &self,
        session_id: &zen_agent_domain::SessionId,
    ) -> Result<i64> {
        self.inner.archivist_latest_sequence(session_id).await
    }

    async fn archivist_metrics(
        &self,
        session_id: &zen_agent_domain::SessionId,
        after: i64,
        through: i64,
    ) -> Result<zen_agent_domain::MemoryArchivistWindowMetrics> {
        self.inner
            .archivist_metrics(session_id, after, through)
            .await
    }

    async fn archivist_page(
        &self,
        session_id: &zen_agent_domain::SessionId,
        after: i64,
        through: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.inner
            .archivist_page(session_id, after, through, limit)
            .await
    }

    async fn archivist_verdicts(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task_ids: &[String],
        through: i64,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.inner
            .archivist_verdicts(session_id, task_ids, through)
            .await
    }

    async fn append(
        &self,
        session_id: &zen_agent_domain::SessionId,
        next_sequence_no: &mut i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<RuntimeEventRecord> {
        if event_kind == RuntimeEventKind::ApprovalTrustAutoApproved {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            anyhow::bail!("journal.append.audit_unavailable (test)");
        }
        self.inner
            .append(session_id, next_sequence_no, event_kind, payload_json)
            .await
    }

    async fn list(
        &self,
        session_id: &zen_agent_domain::SessionId,
    ) -> Result<Vec<RuntimeEventRecord>> {
        self.inner.list(session_id).await
    }
}

/// M3 review P2-8: `native.program.poll`/`cancel` repeat the managed-program
/// execution-time guards, so naming them directly (bypassing catalog
/// visibility) is still denied in the team edition and for a non-local origin.
#[tokio::test]
async fn fixed_program_async_controls_enforce_team_and_origin_guards_at_dispatch(
) -> Result<()> {
    let harness = build_async_harness(|_exe, witness| go_script(witness, 0, "[]", hang_line()))
        .await?;
    let call = harness
        .call(
            &["shot", "generate"],
            serde_json::json!({"wait_secs": 1}),
            true,
        )
        .await?;
    assert!(call.error.is_none(), "{:?}", call.error);
    let output = call.output.expect("async handle output");
    let handle_id = output["handle_id"]
        .as_str()
        .expect("handle id")
        .to_owned();
    let run_id = output["run_id"].as_str().expect("run id").to_owned();
    let poll_input = serde_json::json!({"handle_id": handle_id}).to_string();

    // 1. Team edition: a direct by-name dispatch is rejected before the pool.
    let team_service = harness.service().clone().with_team_enforced_for_test(true);
    let poll_error = team_service
        .execute_program_poll_for_test(&harness.fixture.session, &poll_input)
        .await
        .expect_err("the team edition must deny native.program.poll");
    assert!(
        poll_error.to_string().contains("program.team_edition_denied"),
        "team poll reason: {poll_error}"
    );
    let cancel_error = team_service
        .execute_program_cancel_for_test(&harness.fixture.session, &poll_input)
        .await
        .expect_err("the team edition must deny native.program.cancel");
    assert!(
        cancel_error.to_string().contains("program.team_edition_denied"),
        "team cancel reason: {cancel_error}"
    );

    // 2. Non-local origin: denied even on the personal service.
    harness
        .fixture
        .store
        .restrict_session_ingress(
            &harness.fixture.session.session_id,
            Some(ExecutionOrigin::RemoteHttp),
        )
        .await?;
    let poll_error = harness
        .service()
        .execute_program_poll_for_test(&harness.fixture.session, &poll_input)
        .await
        .expect_err("a non-local origin must deny native.program.poll");
    assert!(
        poll_error.to_string().contains("program.origin_denied"),
        "origin poll reason: {poll_error}"
    );
    let cancel_error = harness
        .service()
        .execute_program_cancel_for_test(&harness.fixture.session, &poll_input)
        .await
        .expect_err("a non-local origin must deny native.program.cancel");
    assert!(
        cancel_error.to_string().contains("program.origin_denied"),
        "origin cancel reason: {cancel_error}"
    );
    let output_read_input = serde_json::json!({
        "run_id": run_id,
        "stream": "stdout",
        "offset_bytes": 0,
        "limit_bytes": 1024
    })
    .to_string();
    let output_read_error = harness
        .service()
        .execute_program_output_read(&harness.fixture.session, &output_read_input)
        .await
        .expect_err("a non-local origin must deny native.program.output_read");
    assert!(
        output_read_error.to_string().contains("program.origin_denied"),
        "origin output_read reason: {output_read_error}"
    );

    // 3. Interrupting the session still drains the live handle and releases the
    //    write scope even though the control tools are now denied.
    harness
        .architecture
        .session_service()
        .interrupt_session(harness.fixture.session.session_id.0.to_string())
        .await?;
    assert!(
        !harness.service().program_write_lock_held_for_test(
            &harness.fixture.session.workspace_id,
            &harness.fixture.session.session_id.0.to_string(),
            "anim",
        ),
        "the session drain must release the write scope of a live handle"
    );
    let runs = harness.runs().await?;
    let run = runs
        .iter()
        .find(|run| run.run_id == run_id)
        .expect("drained run row");
    assert_eq!(run.state, ProgramRunState::Finished);
    assert_eq!(
        run.outcome,
        Some(ProgramOutcome::Interrupted),
        "a session drain interrupts the live managed run"
    );
    Ok(())
}
