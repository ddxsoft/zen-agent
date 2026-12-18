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

mod execution;
mod trust;
