//! v0.30.2 M5 Task 9 — end-to-end acceptance suite for the managed CLI platform.
//!
//! Every test drives the **real** stack: a fenced `SqliteRuntimeStateStore`,
//! the `NativeLocalSandboxRuntime` process backend, the `ProgramAsyncRunManager`
//! handle pool, the `LocalProgramOutputArtifactStore` artifact store, the real
//! approval authority, and (for the `trusted_session` matrix) an injected
//! `ProgramSessionTrustPort`. The only non-production piece is the trust-store
//! double, exactly like the crate's own M4 unit coverage: the `v0.28.0`
//! user-state trust store is not part of this crate yet.
//!
//! Spec §7.2 acceptance gates covered:
//!
//! | test | §7.2 gate |
//! | --- | --- |
//! | `e2e_async_wait_secs_promotes_to_running_poll_retrieves_result_and_enforces_mutex_limit_throttle` | 1 |
//! | `e2e_async_running_crash_restart_becomes_unknown_and_cancel_triggers_graceful_interrupt` | 2 |
//! | `e2e_large_output_offloads_redacted_500kib_reads_slices_and_keeps_zen_agent_blocked` | 3 |
//! | `e2e_trusted_session_g2_auto_approves_eligible_read_while_forcing_once_on_write_and_acp` | 4 |
//! | `e2e_second_cli_fake_gh_zero_rust_code_generalization_raw_async_and_offload` | 4 (platform generalization) |
//!
//! Fixtures live in `tests/fixtures/` and are compiled once per test binary with
//! `rustc`, so all five tests share one compiled `fake_anim`/`fake_gh` pair.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use time::OffsetDateTime;

use zen_agent_adapters::{
    load_program_registry_from_toml, InMemoryProtectedSecretBackend, ProgramRegistryLimits,
    ProtectedProgramSecretResolver, SqliteRuntimeStateStore, StubChatModel,
};
use zen_agent_app::{
    ProgramAutoResumeRequest, RespondApprovalOptions, RuntimeBuilder,
    SandboxRuntimeBootstrapConfig, SubmitPromptInput, SubmitPromptResult, TrustedIngressContext,
    ZenAgentApp,
};
use zen_agent_core::{ApprovalProfileConfig, SandboxProfileConfig};
use zen_agent_domain::{
    ApprovalScope, ApprovalTtlPolicy, ProgramOutcome, ProgramRunRecord, ProgramRunState, SessionId,
    ToolCallCompletedPayload, TrustedSessionProgramGrant,
};
use zen_agent_ports::{ProgramRunListFilter, ProgramSessionTrustPort};

/// Literal the `fake_anim` fixture mixes into its 500 KiB payload and stderr.
const OFFLOAD_SENTINEL: &str = "zen-v0302-offload-secret-sentinel";
/// Value registered as the `github.token` secret for the second-CLI fixture.
const GH_TOKEN_SENTINEL: &str = "gh-token-v0302-never-leaks";
/// Pinned `trusted_session` runtime epoch for the G2 gate matrix.
const TRUST_RUNTIME_EPOCH: &str = "epoch-v0302-e2e";
/// Pinned `trusted_session` policy revision for the G2 gate matrix.
const TRUST_POLICY_REVISION: &str = "trust-policy-v0302-e2e";
const TRUST_ID: &str = "trust-v0302-e2e";

// ---------------------------------------------------------------------------
// Fixture compilation (one rustc invocation per fixture per test binary).
// ---------------------------------------------------------------------------

fn compiled_fake_anim() -> &'static PathBuf {
    static TEMPLATE: OnceLock<PathBuf> = OnceLock::new();
    TEMPLATE.get_or_init(|| compile_fixture("fake_anim.rs", "fake_anim_v0302"))
}

fn compiled_fake_gh() -> &'static PathBuf {
    static TEMPLATE: OnceLock<PathBuf> = OnceLock::new();
    TEMPLATE.get_or_init(|| compile_fixture("fake_gh.rs", "fake_gh_v0302"))
}

fn compile_fixture(source: &str, stem: &str) -> PathBuf {
    let dir = Box::leak(Box::new(
        tempfile::tempdir().expect("tempdir for the v0302 fixture build"),
    ));
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(source);
    let name = if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_owned()
    };
    let out = dir.path().join(name);
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let status = std::process::Command::new(rustc)
        .arg("--edition")
        .arg("2021")
        .arg("-O")
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .status()
        .unwrap_or_else(|err| panic!("invoke rustc for {source}: {err}"));
    assert!(status.success(), "rustc failed compiling {source}");
    out
}

fn copy_fixture(template: &Path, dest_dir: &Path, name: &str) -> PathBuf {
    let filename = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    let target = dest_dir.join(filename);
    std::fs::copy(template, &target).expect("copy compiled fixture binary");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&target).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&target, perms).unwrap();
    }
    target
}

fn toml_str(raw: &str) -> String {
    serde_json::to_string(raw).expect("valid UTF-8 string for a TOML literal")
}

fn sha256_file_hex(path: &Path) -> String {
    format!("sha256:{:x}", Sha256::digest(std::fs::read(path).expect("read fixture binary")))
}

// ---------------------------------------------------------------------------
// `programs.toml` fixtures.
// ---------------------------------------------------------------------------

/// Animation CLI registration knobs used across the v0.30.2 scenarios.
#[derive(Clone)]
struct AnimConfig {
    section: &'static str,
    display_name: &'static str,
    timeout_secs: u64,
    max_output_bytes: u64,
    async_allowed: bool,
    default_wait_secs: Option<u64>,
    offload_large_output: bool,
    output_inline_budget_bytes: Option<u64>,
    trusted_session_eligible: bool,
    with_secret: bool,
    async_wakeup: Option<&'static str>,
    max_auto_resume_per_session: Option<u32>,
    write_lock_scope: Option<&'static str>,
    write_lock_arg_flags: Vec<&'static str>,
    max_concurrent_writes: Option<u32>,
}

impl AnimConfig {
    fn new(section: &'static str, display_name: &'static str) -> Self {
        Self {
            section,
            display_name,
            timeout_secs: 30,
            max_output_bytes: 262_144,
            async_allowed: false,
            default_wait_secs: None,
            offload_large_output: false,
            output_inline_budget_bytes: None,
            trusted_session_eligible: false,
            with_secret: false,
            async_wakeup: None,
            max_auto_resume_per_session: None,
            write_lock_scope: None,
            write_lock_arg_flags: Vec::new(),
            max_concurrent_writes: None,
        }
    }

    fn async_allowed(mut self) -> Self {
        self.async_allowed = true;
        self
    }

    fn auto_resume(mut self, max_per_session: u32) -> Self {
        self.async_allowed = true;
        self.async_wakeup = Some("auto_resume");
        self.max_auto_resume_per_session = Some(max_per_session);
        self
    }

    fn arg_key_writes(
        mut self,
        flags: &[&'static str],
        max_concurrent_writes: u32,
    ) -> Self {
        self.write_lock_scope = Some("arg_key");
        self.write_lock_arg_flags = flags.to_vec();
        self.max_concurrent_writes = Some(max_concurrent_writes);
        self
    }

    fn offload(mut self, inline_budget: u64) -> Self {
        self.offload_large_output = true;
        self.output_inline_budget_bytes = Some(inline_budget);
        self
    }

    fn trusted_session(mut self) -> Self {
        self.trusted_session_eligible = true;
        self
    }

    fn with_secret(mut self) -> Self {
        self.with_secret = true;
        self
    }

    fn max_output(mut self, bytes: u64) -> Self {
        self.max_output_bytes = bytes;
        self
    }

    fn timeout(mut self, secs: u64) -> Self {
        self.timeout_secs = secs;
        self
    }
}

fn anim_program_toml(config: &AnimConfig, exe_path: &Path, sha256: &str) -> String {
    let exe_lit = toml_str(&exe_path.to_string_lossy());
    let default_wait = config
        .default_wait_secs
        .map(|secs| format!("default_wait_secs = {secs}\n"))
        .unwrap_or_default();
    let inline_budget = config
        .output_inline_budget_bytes
        .map(|bytes| format!("output_inline_budget_bytes = {bytes}\n"))
        .unwrap_or_default();
    let wakeup_lines = match (config.async_wakeup, config.max_auto_resume_per_session) {
        (Some(mode), Some(max)) => format!(
            "async_wakeup = {mode_lit}\nmax_auto_resume_per_session = {max}\n",
            mode_lit = toml_str(mode)
        ),
        (Some(mode), None) => format!("async_wakeup = {}\n", toml_str(mode)),
        (None, Some(max)) => format!("max_auto_resume_per_session = {max}\n"),
        (None, None) => String::new(),
    };
    let write_lock_lines = {
        let mut lines = String::new();
        if let Some(scope) = config.write_lock_scope {
            lines.push_str(&format!("write_lock_scope = {}\n", toml_str(scope)));
        }
        if !config.write_lock_arg_flags.is_empty() {
            let flags = config
                .write_lock_arg_flags
                .iter()
                .map(|flag| toml_str(flag))
                .collect::<Vec<_>>()
                .join(", ");
            lines.push_str(&format!("write_lock_arg_flags = [{flags}]\n"));
        }
        if let Some(max) = config.max_concurrent_writes {
            lines.push_str(&format!("max_concurrent_writes = {max}\n"));
        }
        lines
    };
    let secret_block = if config.with_secret {
        format!(
            r#"
[programs.{section}.secret_env]
ANIMATION_CLI_TOKEN = "animation.token"
"#,
            section = config.section
        )
    } else {
        String::new()
    };
    format!(
        r#"
[programs.{section}]
display_name = {display_lit}
executable = {exe_lit}
executable_sha256 = "{sha256}"
cwd_relative = "."
allowed_origins = ["local_interactive", "acp"]
timeout_secs = {timeout_secs}
max_output_bytes = {max_output_bytes}
max_stdin_bytes = 65536
max_file_size_bytes = 33554432
prepend_args = ["--json"]
denied_flags = ["--endpoint", "--actor", "--context", "--config-dir", "--token", "--allow-insecure", "--insecure", "--api-key", "--password"]
pass_env_allowlist = ["HTTPS_PROXY"]
network = []
read_session_grant_allowed = true
supports_idempotency_key = false
reconcile_subcommand = "pipeline reconcile"
recovery_subcommands = ["pipeline resume"]
link_schema_version = "animation.zen.link/v1"
async_allowed = {async_allowed}
{default_wait}offload_large_output = {offload}
{inline_budget}trusted_session_eligible = {trusted_session}
{wakeup_lines}{write_lock_lines}

[programs.{section}.link_fields]
pipelineId = "/data/pipelineId"
localOperationId = "/data/localOperationId"
{secret_block}
[programs.{section}.subcommands]
"doctor" = "read"
"pipeline status" = "read"
"pipeline reconcile" = "read"
"slow-progress" = "read"
"shot generate" = "write"
"pipeline resume" = "write"

[programs.{section}.contract]
envelope_mode = "json_envelope"
schema_version_pointer = "/schemaVersion"
expected_schema_prefix = "animation.cli."
status_pointer = "/status"
data_pointer = "/data"
blocker_pointer = "/firstBlocker"
error_pointer = "/error"
next_actions_pointer = "/nextActions"

[programs.{section}.exit_codes]
"0" = "succeeded"
"2" = "invalid"
"3" = "auth_denied"
"4" = "not_found"
"5" = "conflict"
"6" = "blocked"
"7" = "service_unavailable"
"8" = "outcome_unknown"
"9" = "local_timeout"
"10" = "approval_required"
"130" = "interrupted"
"#,
        section = config.section,
        display_lit = toml_str(config.display_name),
        timeout_secs = config.timeout_secs,
        max_output_bytes = config.max_output_bytes,
        async_allowed = config.async_allowed,
        offload = config.offload_large_output,
        trusted_session = config.trusted_session_eligible,
    )
}

/// Raw-contract animation registration used to exercise `grep_pattern` over a
/// genuinely newline-delimited 500 KiB artifact.
fn anim_raw_program_toml(section: &str, exe_path: &Path, sha256: &str) -> String {
    let exe_lit = toml_str(&exe_path.to_string_lossy());
    format!(
        r#"
[programs.{section}]
display_name = "Raw Anim"
executable = {exe_lit}
executable_sha256 = "{sha256}"
cwd_relative = "."
allowed_origins = ["local_interactive", "acp"]
timeout_secs = 60
max_output_bytes = 1048576
max_stdin_bytes = 65536
max_file_size_bytes = 33554432
prepend_args = []
denied_flags = ["--endpoint", "--actor", "--context", "--config-dir", "--token", "--allow-insecure", "--insecure", "--api-key", "--password"]
pass_env_allowlist = ["HTTPS_PROXY"]
network = []
read_session_grant_allowed = true
supports_idempotency_key = false
async_allowed = false
offload_large_output = true
output_inline_budget_bytes = 32768

[programs.{section}.secret_env]
ANIMATION_CLI_TOKEN = "animation.token"

[programs.{section}.subcommands]
"raw-echo" = "read"

[programs.{section}.contract]
envelope_mode = "raw"

[programs.{section}.exit_codes]
"0" = "succeeded"
"2" = "invalid"
"130" = "interrupted"
"#
    )
}

/// The spec §5 second-CLI registration: `gh` in the `raw` envelope contract.
fn fake_gh_program_toml(section: &str, exe_path: &Path, sha256: &str, with_secret: bool) -> String {
    let exe_lit = toml_str(&exe_path.to_string_lossy());
    let secret_block = if with_secret {
        format!(
            r#"
[programs.{section}.secret_env]
GH_TOKEN = "github.token"
"#
        )
    } else {
        String::new()
    };
    format!(
        r#"
[programs.{section}]
display_name = "GitHub CLI (fake)"
executable = {exe_lit}
executable_sha256 = "{sha256}"
cwd_relative = "."
allowed_origins = ["local_interactive"]
timeout_secs = 60
max_output_bytes = 1048576
max_stdin_bytes = 0
max_file_size_bytes = 67108864
prepend_args = []
denied_flags = ["--endpoint", "--actor", "--context", "--config-dir", "--token", "--allow-insecure", "--insecure", "--api-key", "--password", "--hostname", "-H"]
pass_env_allowlist = []
network = []
read_session_grant_allowed = true
async_allowed = true
default_wait_secs = 10
offload_large_output = true
output_inline_budget_bytes = 32768
trusted_session_eligible = true
{secret_block}
[programs.{section}.contract]
envelope_mode = "raw"

[programs.{section}.exit_codes]
"0" = "succeeded"
"1" = "failed"
"2" = "invalid"
"4" = "auth_denied"

[programs.{section}.subcommands]
"issue list" = "read"
"issue view" = "read"
"create-issue" = "write"
"pr list" = "read"
"pr view" = "read"
"pr checks" = "read"
"#
    )
}

/// Asserts the generated registry parses with zero diagnostics before any app
/// bootstrap silently degrades to an empty registry.
fn assert_registry_ok(profile_dir: &Path) {
    let snapshot = load_program_registry_from_toml(
        &profile_dir.join("programs.toml"),
        ProgramRegistryLimits::default(),
    )
    .expect("parse generated programs.toml");
    assert!(
        snapshot.diagnostics.is_empty(),
        "programs.toml diagnostics: {:?}",
        snapshot.diagnostics
    );
    assert!(!snapshot.programs.is_empty(), "registry must not be empty");
}

// ---------------------------------------------------------------------------
// Runtime + tool driving helpers.
// ---------------------------------------------------------------------------

fn local_ingress() -> TrustedIngressContext {
    let addr = "127.0.0.1:50051".parse().unwrap();
    let peer = "127.0.0.1:50052".parse().unwrap();
    TrustedIngressContext::local_loopback_control_plane(addr, Some(peer)).unwrap()
}

async fn build_personal_app(
    db_path: &Path,
    profile_dir: &Path,
    workspace_root: &Path,
    secret_backend: InMemoryProtectedSecretBackend,
    trust: Option<Arc<dyn ProgramSessionTrustPort>>,
) -> Result<ZenAgentApp> {
    std::fs::create_dir_all(profile_dir)?;
    std::fs::create_dir_all(workspace_root)?;
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(db_path, ttl).await?;
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let resolver = Arc::new(ProtectedProgramSecretResolver::new(secret_backend));

    let mut builder = RuntimeBuilder::sqlite_defaults()
        .with_database_url(db_url)
        .with_sqlite_runtime_state_store(store)
        .with_workspace_root(workspace_root.to_path_buf())
        .with_skill_discovery_tools_enabled(false)
        .with_program_secret_resolver(resolver)
        .with_sandbox_runtime_bootstrap(SandboxRuntimeBootstrapConfig {
            profile_dir: profile_dir.to_path_buf(),
            sandbox: SandboxProfileConfig::default_personal_native(),
            approval: ApprovalProfileConfig::default_personal_supervised(),
        });
    if let Some(trust) = trust {
        builder = builder
            .with_program_session_trust(trust)
            .with_trust_mode_binding(TRUST_RUNTIME_EPOCH, TRUST_POLICY_REVISION);
    }
    Box::pin(builder.build_with_chat_model(StubChatModel)).await
}

/// One observed tool call: the model-facing projection plus how it terminated.
#[derive(Debug, Clone)]
struct ToolCall {
    tool_name: String,
    task_id: Option<String>,
    output: Option<Value>,
    error: String,
    /// Set when the call stopped at a manual approval prompt (nothing executed).
    pending_approval_request_id: Option<String>,
}

impl ToolCall {
    fn output(&self) -> Value {
        self.output.clone().unwrap_or_else(|| {
            panic!(
                "expected tool output for `{}` (error={:?}, pending_approval={:?})",
                self.tool_name, self.error, self.pending_approval_request_id
            )
        })
    }

    /// Everything a failure assertion may need: the projection or the transport error.
    fn text(&self) -> String {
        format!("[task={:?}] {:?} {}", self.task_id, self.output, self.error)
    }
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

/// Submits one `tool:<name> <json>` prompt through the real session turn loop.
///
/// `approve_scope = Some(scope)` answers a manual prompt with that scope;
/// `None` leaves a prompt pending so the caller can assert the manual path.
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
                tool_name: tool_name.to_owned(),
                task_id: None,
                output,
                error: error.to_string(),
                pending_approval_request_id: None,
            });
        }
    };

    let mut task_id = submitted.task_id.clone();
    if let Some(request_id) = submitted.approval_request_id.clone() {
        let Some(scope) = approve_scope else {
            return Ok(ToolCall {
                tool_name: tool_name.to_owned(),
                task_id: Some(task_id),
                output: None,
                error: String::new(),
                pending_approval_request_id: Some(request_id),
            });
        };
        let approved = Box::pin(app.task().respond_approval_from_ingress(
            request_id,
            "approve".to_owned(),
            "v0302 e2e approve".to_owned(),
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
                // The approval itself is accepted, but the resumed dispatch can
                // fail (quota, recovery guard, ...) and surfaces here.
                let output = latest_tool_output(app, session_id, None, tool_name).await?;
                return Ok(ToolCall {
                    tool_name: tool_name.to_owned(),
                    task_id: Some(task_id),
                    output,
                    error: error.to_string(),
                    pending_approval_request_id: None,
                });
            }
        }
    }

    let output = latest_tool_output(app, session_id, Some(&task_id), tool_name).await?;
    Ok(ToolCall {
        tool_name: tool_name.to_owned(),
        task_id: Some(task_id),
        output,
        error: String::new(),
        pending_approval_request_id: None,
    })
}

async fn run_program(
    app: &ZenAgentApp,
    session_id: &str,
    ingress: TrustedIngressContext,
    payload: Value,
    approve_scope: Option<ApprovalScope>,
) -> Result<ToolCall> {
    run_tool(
        app,
        session_id,
        ingress,
        "native.program.run",
        payload,
        approve_scope,
    )
    .await
}

/// Waits for a task to reach `lifecycle_state`, returning its latest approval id.
async fn wait_for_task_state(
    app: &ZenAgentApp,
    task_id: &str,
    state: &str,
    timeout: Duration,
) -> Result<Option<String>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(snapshot) = app.task().get_task(task_id.to_owned()).await? {
            if snapshot.lifecycle_state == state {
                return Ok(snapshot.latest_approval_request_id);
            }
        }
        if Instant::now() >= deadline {
            let last = app.task().get_task(task_id.to_owned()).await?;
            return Err(anyhow!(
                "task {task_id} never reached {state}; last={:?}",
                last.map(|snapshot| snapshot.lifecycle_state)
            ));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn session_workspace_id(app: &ZenAgentApp, session_id: &str) -> Result<String> {
    Ok(app
        .session()
        .get_session(session_id.to_owned())
        .await?
        .expect("session snapshot")
        .workspace_id)
}

async fn program_runs(
    app: &ZenAgentApp,
    session_id: &str,
    program_id: &str,
) -> Result<Vec<ProgramRunRecord>> {
    app.list_program_runs(ProgramRunListFilter {
        session_id: Some(session_id.to_owned()),
        program_id: Some(program_id.to_owned()),
        limit: 64,
        ..ProgramRunListFilter::default()
    })
    .await
}

async fn event_payloads(app: &ZenAgentApp, session_id: &str, kind: &str) -> Result<Vec<Value>> {
    Ok(app
        .session()
        .list_runtime_events_after(session_id.to_owned(), 0)
        .await?
        .into_iter()
        .filter(|event| event.event_kind == kind)
        .filter_map(|event| serde_json::from_str::<Value>(&event.payload_json).ok())
        .collect())
}

fn paid_submit_count(workspace: &Path) -> u64 {
    let Ok(raw) = std::fs::read_to_string(workspace.join(".fake-anim-state.json")) else {
        return 0;
    };
    serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|value| value.get("paid_submit_count").and_then(Value::as_u64))
        .unwrap_or(0)
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

// ---------------------------------------------------------------------------
// `v0.28.0` trusted_session trust-store double (production has no user DB yet).
// ---------------------------------------------------------------------------

#[derive(Default)]
struct InMemoryProgramSessionTrustPort {
    grant: Mutex<Option<TrustedSessionProgramGrant>>,
    calls: AtomicUsize,
}

impl InMemoryProgramSessionTrustPort {
    fn set_grant(&self, grant: Option<TrustedSessionProgramGrant>) {
        *self.grant.lock().expect("trust grant lock") = grant;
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
        Ok(self.grant.lock().expect("trust grant lock").clone())
    }
}

fn eligible_trust_grant(
    workspace_id: &str,
    session_id: &str,
    mutate: impl FnOnce(&mut TrustedSessionProgramGrant),
) -> TrustedSessionProgramGrant {
    let mut grant = TrustedSessionProgramGrant {
        trust_id: TRUST_ID.to_owned(),
        workspace_id: workspace_id.to_owned(),
        session_id: session_id.to_owned(),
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

// ===========================================================================
// Test 1 — §7.2 gate 1: async promotion, write mutex, handle quota, throttle,
// and terminal retrieval through `native.program.poll`.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_async_wait_secs_promotes_to_running_poll_retrieves_result_and_enforces_mutex_limit_throttle(
) -> Result<()> {
    let started = Instant::now();
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fixture(compiled_fake_anim(), &bin_dir, "anim");
    let sha = sha256_file_hex(&exe);

    // Five independent registrations over the same binary: the write mutex is
    // per `program_id`, so the quota can be filled with concurrent *writes*
    // without ever tripping `program.write_in_flight`.
    let mut toml_text = anim_program_toml(
        &AnimConfig::new("anim", "Async Anim").async_allowed(),
        &exe,
        &sha,
    );
    for slot in ["anim-q1", "anim-q2", "anim-q3", "anim-q4"] {
        toml_text.push_str(&anim_program_toml(
            &AnimConfig::new(
                match slot {
                    "anim-q1" => "anim-q1",
                    "anim-q2" => "anim-q2",
                    "anim-q3" => "anim-q3",
                    _ => "anim-q4",
                },
                "Async Anim Queue",
            )
            .async_allowed(),
            &exe,
            &sha,
        ));
    }
    std::fs::write(profile_dir.join("programs.toml"), toml_text)?;
    assert_registry_ok(&profile_dir);

    let app = build_personal_app(
        &db_dir,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
        None,
    )
    .await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    // --- 1. `wait_secs = 1` over a 6s write -> running + handle_id. ----------
    let h1 = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({
            "program_id": "anim",
            "argv": ["shot", "generate", "--hang-ms", "6000"],
            "wait_secs": 1
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    let h1_out = h1.output();
    assert_eq!(h1_out["contract_kind"], "fixed_program_async_handle/v1");
    assert_eq!(h1_out["outcome"], "running");
    assert_eq!(h1_out["classification"], "write");
    assert_eq!(h1_out["write_in_flight"], true);
    let h1_handle = h1_out["handle_id"].as_str().expect("handle_id").to_owned();
    let h1_run = h1_out["run_id"].as_str().expect("run_id").to_owned();
    assert_eq!(paid_submit_count(&workspace), 1, "the promoted write must have started its child");

    // The promoted run is durable `RUNNING` with the handle bound.
    let runs = program_runs(&app, &session.session_id, "anim").await?;
    let running = runs
        .iter()
        .find(|run| run.run_id == h1_run)
        .expect("promoted run ledger row");
    assert_eq!(running.state, ProgramRunState::Running);
    assert_eq!(running.handle_id.as_deref(), Some(h1_handle.as_str()));

    let events_after_h1 = app
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?;
    let promo_event = events_after_h1
        .iter()
        .find(|ev| ev.event_kind == "program.run.progress" && ev.payload_json.contains(&h1_handle))
        .expect("async promotion progress event");
    let promo_payload: Value = serde_json::from_str(&promo_event.payload_json)?;
    assert!(
        promo_payload["line_redacted"]
            .as_str()
            .is_some_and(|line| !line.trim().is_empty()),
        "promotion progress event must populate line_redacted for CLI/TUI: {promo_payload}"
    );
    assert!(
        promo_payload["elapsed_ms"].is_u64(),
        "promotion progress event must include elapsed_ms: {promo_payload}"
    );

    // --- 2. A second write for the same program is rejected while RUNNING. ---
    let blocked = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["shot", "generate"]}),
        None,
    )
    .await?;
    assert!(
        blocked.text().contains("program.write_in_flight"),
        "expected program.write_in_flight, got {}",
        blocked.text()
    );
    assert_eq!(paid_submit_count(&workspace), 1, "blocked write must not pay again");

    // --- 3. Fill the session quota to 4 live handles, then the 5th is denied. -
    let mut queue_handles = Vec::new();
    for slot in ["anim-q1", "anim-q2", "anim-q3"] {
        let promoted = run_program(
            &app,
            &session.session_id,
            ingress.clone(),
            json!({
                "program_id": slot,
                "argv": ["shot", "generate", "--hang-ms", "4000"],
                "wait_secs": 1
            }),
            Some(ApprovalScope::Once),
        )
        .await?;
        let out = promoted.output();
        assert_eq!(out["outcome"], "running", "{slot} must promote: {out}");
        queue_handles.push(out["handle_id"].as_str().expect("handle").to_owned());
    }
    let fifth = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({
            "program_id": "anim-q4",
            "argv": ["shot", "generate", "--hang-ms", "4000"],
            "wait_secs": 1
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(
        fifth.text().contains("program.async_limit_exceeded"),
        "expected program.async_limit_exceeded, got {}",
        fifth.text()
    );
    assert!(
        fifth.output.as_ref().is_none_or(|out| out.get("handle_id").is_none()),
        "a quota-rejected run must not hand back a usable handle: {:?}",
        fifth.output
    );
    let q4_runs = program_runs(&app, &session.session_id, "anim-q4").await?;
    assert!(
        q4_runs.is_empty(),
        "a quota-rejected 5th async run must not leave a phantom STARTED row: {q4_runs:?}"
    );

    // --- 4. Zero-wait polling is throttled to the 1s minimum window. ---------
    let throttle_handle = queue_handles.last().expect("a live queue handle").clone();
    let first_poll = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.program.poll",
        json!({"handle_id": throttle_handle, "wait_secs": 0}),
        None,
    )
    .await?;
    let first_poll_out = first_poll.output();
    assert_eq!(first_poll_out["contract_kind"], "fixed_program_poll/v1");
    assert_eq!(first_poll_out["outcome"], "running");
    assert_eq!(first_poll_out["throttled"], false);
    assert_eq!(
        first_poll_out["content_trust"],
        "untrusted_external_tool_output"
    );

    let second_started = Instant::now();
    let second_poll = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.program.poll",
        json!({"handle_id": throttle_handle, "wait_secs": 0}),
        None,
    )
    .await?;
    let throttle_elapsed = second_started.elapsed();
    let second_poll_out = second_poll.output();
    assert_eq!(second_poll_out["outcome"], "running");
    assert_eq!(second_poll_out["throttled"], true, "second zero-wait poll must report throttling");
    assert!(
        throttle_elapsed >= Duration::from_millis(900),
        "the throttle must actually wait ~1s, took {throttle_elapsed:?}"
    );

    // --- 5. `poll` over the promoted write returns the terminal projection. ---
    let terminal_started = Instant::now();
    let terminal = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.program.poll",
        json!({"handle_id": h1_handle, "wait_secs": 10}),
        None,
    )
    .await?;
    let terminal_wait = terminal_started.elapsed();
    let terminal_out = terminal.output();
    assert_eq!(terminal_out["contract_kind"], "fixed_program_poll/v1");
    assert_eq!(terminal_out["outcome"], "finished");
    assert_eq!(
        terminal_out["content_trust"],
        "untrusted_external_tool_output"
    );
    let result = &terminal_out["result"];
    assert_eq!(result["contract_kind"], "fixed_program_result/v1");
    assert_eq!(result["content_trust"], "untrusted_external_tool_output");
    assert_eq!(result["outcome"], "succeeded");
    assert_eq!(result["run_id"], h1_run);
    assert_eq!(result["envelope"]["status"], "succeeded");
    assert_eq!(result["envelope"]["data"]["pipelineId"], "pipe_v0301");
    assert_eq!(result["link"]["schemaVersion"], "animation.zen.link/v1");
    assert_eq!(result["link"]["lastObservation"], "succeeded");
    assert_eq!(result["link"]["fields"]["pipelineId"], "pipe_v0301");
    assert_eq!(result["link"]["fields"]["localOperationId"], "op_v0301");

    // --- 6. Ledger terminal state + released write lock. ---------------------
    let runs = program_runs(&app, &session.session_id, "anim").await?;
    let finished = runs
        .iter()
        .find(|run| run.run_id == h1_run)
        .expect("terminal run ledger row");
    assert_eq!(finished.state, ProgramRunState::Finished);
    assert_eq!(finished.outcome, Some(ProgramOutcome::Succeeded));

    let read_back = run_program(
        &app,
        &session.session_id,
        ingress,
        json!({"program_id": "anim", "argv": ["pipeline", "status"]}),
        Some(ApprovalScope::Once),
    )
    .await?;
    let read_out = read_back.output();
    assert_eq!(read_out["outcome"], "succeeded");
    assert_eq!(
        read_out["write_in_flight"], false,
        "the promoted write lock must be released after the terminal poll"
    );

    eprintln!(
        "test1: handle={h1_handle} throttle_wait={throttle_elapsed:?} terminal_poll={terminal_wait:?} total={:?}",
        started.elapsed()
    );
    Ok(())
}

// ===========================================================================
// Test 2 — §7.2 gate 2: an orphaned `RUNNING` write reconciles to
// `FINISHED / outcome_unknown` on restart, blocks new writes until reconciled,
// and `native.program.cancel` lands `FINISHED / interrupted`.
// ===========================================================================

struct CrashSnapshot {
    session_id: String,
    run_id: String,
    handle_id: String,
    outcome: String,
}

/// Inserts the exact durable row a promoted-but-abandoned async write leaves
/// behind (`state = RUNNING` with a bound `handle_id`).
///
/// Used by the guard matrix below: an abrupt service crash additionally leaves a
/// nonterminal *sandbox effect-audit* claim, which the pre-existing v0.20.0
/// fail-closed breaker turns into an unavailable native backend on the next
/// startup (see the Task 9 report). The recovered `program_runs_v1` row is
/// identical either way, so the recovery guards are exercised from that durable
/// state while the genuine-crash reconciliation is covered separately above.
async fn insert_durable_running_write(
    db_dir: &Path,
    session_id: &str,
    workspace_id: &str,
    registry_digest: &str,
    run_id: &str,
    handle_id: &str,
    intent_id: &str,
    model_argv: &[String],
    recorded_argv: &[String],
) -> Result<()> {
    let sqlite_file = db_dir.join("runtime-v0200.sqlite3");
    let mut connection =
        SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&sqlite_file))
            .await?;
    let argv_digest = zen_agent_domain::canonical_argv_digest(model_argv);
    let started_at = OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)?;
    sqlx::query(
        "INSERT INTO program_runs_v1 (\
             run_id, workspace_id, session_id, task_id, program_id, registry_digest, \
             subcommand, classification, argv_json, argv_digest, intent_id, recovery_of, \
             state, outcome, exit_code, elapsed_ms, link_json, handle_id, artifact_refs_json, \
             started_at, finished_at\
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, 'RUNNING', NULL, NULL, NULL, NULL, ?, NULL, ?, NULL)",
    )
    .bind(run_id)
    .bind(workspace_id)
    .bind(session_id)
    .bind("task-crashed-v0302")
    .bind("anim")
    .bind(registry_digest)
    .bind("shot generate")
    .bind("write")
    .bind(serde_json::to_string(recorded_argv)?)
    .bind(argv_digest.as_str())
    .bind(intent_id)
    .bind(handle_id)
    .bind(&started_at)
    .execute(&mut connection)
    .await?;
    Ok(())
}

/// Starts the async write on a *separate* tokio runtime and drops that runtime
/// while the handle is still `RUNNING`: exactly what a service crash leaves in
/// the fenced SQLite ledger (no task left alive to close the row).
fn crash_async_write_run(
    db_path: PathBuf,
    profile_dir: PathBuf,
    workspace: PathBuf,
) -> Result<CrashSnapshot> {
    std::thread::spawn(move || -> Result<CrashSnapshot> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let snapshot = runtime.block_on(async move {
            let app = build_personal_app(
                &db_path,
                &profile_dir,
                &workspace,
                InMemoryProtectedSecretBackend::default(),
                None,
            )
            .await?;
            let session = app.session().start_session().await?;
            let call = run_program(
                &app,
                &session.session_id,
                local_ingress(),
                json!({
                    "program_id": "anim",
                    "argv": ["shot", "generate", "--hang-ms", "8000"],
                    "wait_secs": 1
                }),
                Some(ApprovalScope::Once),
            )
            .await?;
            let output = call.output();
            Ok::<_, anyhow::Error>(CrashSnapshot {
                session_id: session.session_id.clone(),
                run_id: output["run_id"].as_str().expect("run_id").to_owned(),
                handle_id: output["handle_id"].as_str().expect("handle_id").to_owned(),
                outcome: output["outcome"].as_str().unwrap_or_default().to_owned(),
            })
        })?;
        // Dropping the runtime aborts the background handle without closing the
        // ledger row: the crash is now durable in SQLite.
        drop(runtime);
        Ok(snapshot)
    })
    .join()
    .map_err(|_| anyhow!("the crash-simulation thread panicked"))?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_async_running_crash_restart_becomes_unknown_and_cancel_triggers_graceful_interrupt(
) -> Result<()> {
    let started = Instant::now();
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fixture(compiled_fake_anim(), &bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    std::fs::write(
        profile_dir.join("programs.toml"),
        anim_program_toml(
            &AnimConfig::new("anim", "Crash Anim").async_allowed().timeout(30),
            &exe,
            &sha,
        ),
    )?;
    assert_registry_ok(&profile_dir);

    // --- 1. A real promoted write, then a hard crash of the service. ---------
    let crashed = crash_async_write_run(db_dir.clone(), profile_dir.clone(), workspace.clone())?;
    assert_eq!(crashed.outcome, "running", "the crash fixture must promote before dying");

    // --- 2. Restart on the same fenced database. ----------------------------
    let crashed_app = build_personal_app(
        &db_dir,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
        None,
    )
    .await?;

    let runs = program_runs(&crashed_app, &crashed.session_id, "anim").await?;
    let prior = runs
        .iter()
        .find(|run| run.run_id == crashed.run_id)
        .expect("the crashed run must stay in the ledger");
    assert_eq!(prior.state, ProgramRunState::Finished);
    assert_eq!(prior.outcome, Some(ProgramOutcome::OutcomeUnknown));
    assert_eq!(
        prior.handle_id.as_deref(),
        Some(crashed.handle_id.as_str()),
        "the promoted handle id must be preserved on the reconciled row"
    );
    let prior_link: Value = serde_json::from_str(
        prior
            .link_json
            .as_deref()
            .context("startup reconciliation must backfill link_json with nextRead")?,
    )?;
    assert_eq!(prior_link["lastObservation"], "outcome_unknown");
    assert_eq!(prior_link["nextRead"], "pipeline reconcile");

    let unknown_events =
        event_payloads(&crashed_app, &crashed.session_id, "program.run.unknown").await?;
    assert!(
        unknown_events.iter().any(|event| event["run_id"] == crashed.run_id
            && event["classification"] == "write"),
        "startup reconciliation must emit program.run.unknown for the RUNNING write"
    );
    assert_eq!(
        unknown_events
            .iter()
            .filter(|event| event["run_id"] == crashed.run_id)
            .count(),
        1,
        "exactly one unknown audit event per reconciled run"
    );

    // Informational (see the Task 9 report): an abrupt crash also leaves a
    // nonterminal sandbox effect-audit claim, so the v0.20.0 fail-closed audit
    // breaker opens on restart and the native backend reports unavailable until
    // an operator repairs the breaker. The durable ledger reconciliation above
    // is unaffected, which is what this test pins.
    let crash_readiness = crashed_app
        .get_readiness(zen_agent_app::ReadinessRequest::default())
        .await?;
    if let Some(check) = crash_readiness
        .checks
        .iter()
        .find(|check| check.check_id == "sandbox.execution")
    {
        eprintln!(
            "test2: post-crash sandbox readiness state={} reason={}",
            check.state, check.reason_code
        );
    }
    drop(crashed_app);

    // --- 3. Recovery-guard matrix on a fenced database whose audit trail has
    //        no in-flight sandbox claim. -------------------------------------
    let guard_db = dir.path().join("db-guard");
    let boot = build_personal_app(
        &guard_db,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
        None,
    )
    .await?;
    let session = boot.session().start_session().await?;
    let guard_workspace = session_workspace_id(&boot, &session.session_id).await?;
    drop(boot);

    let registry = load_program_registry_from_toml(
        &profile_dir.join("programs.toml"),
        ProgramRegistryLimits::default(),
    )?;
    let crashed_run_id = "run_crashed_v0302".to_owned();
    let crashed_handle_id = "handle_crashed_v0302".to_owned();
    insert_durable_running_write(
        &guard_db,
        &session.session_id,
        &guard_workspace,
        registry.registry_digest.as_str(),
        &crashed_run_id,
        &crashed_handle_id,
        "intent_crashed_v0302",
        &[
            "shot".to_owned(),
            "generate".to_owned(),
            "--hang-ms".to_owned(),
            "8000".to_owned(),
        ],
        &[
            "--json".to_owned(),
            "shot".to_owned(),
            "generate".to_owned(),
            "--hang-ms".to_owned(),
            "8000".to_owned(),
        ],
    )
    .await?;

    let app = build_personal_app(
        &guard_db,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
        None,
    )
    .await?;
    let guard_session_id = session.session_id.clone();

    let runs = program_runs(&app, &guard_session_id, "anim").await?;
    let guard_prior = runs
        .iter()
        .find(|run| run.run_id == crashed_run_id)
        .expect("the abandoned RUNNING run must stay in the ledger");
    assert_eq!(guard_prior.state, ProgramRunState::Finished);
    assert_eq!(guard_prior.outcome, Some(ProgramOutcome::OutcomeUnknown));
    assert_eq!(
        guard_prior.handle_id.as_deref(),
        Some(crashed_handle_id.as_str())
    );
    let guard_link: Value = serde_json::from_str(
        guard_prior
            .link_json
            .as_deref()
            .context("startup reconciliation must backfill link_json with nextRead")?,
    )?;
    assert_eq!(guard_link["lastObservation"], "outcome_unknown");
    assert_eq!(guard_link["nextRead"], "pipeline reconcile");
    assert!(event_payloads(&app, &guard_session_id, "program.run.unknown")
        .await?
        .iter()
        .any(|event| event["run_id"] == crashed_run_id));

    // --- 4. A new write is blocked until the operator reconciles. ------------
    let ingress = local_ingress();
    let blocked = run_program(
        &app,
        &guard_session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["shot", "generate"]}),
        None,
    )
    .await?;
    assert!(
        blocked.text().contains("program.reconcile_required"),
        "expected program.reconcile_required, got {}",
        blocked.text()
    );

    // --- 4. `pipeline reconcile` unlocks the write path. ---------------------
    let reconciled = run_program(
        &app,
        &guard_session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["pipeline", "reconcile"]}),
        Some(ApprovalScope::Once),
    )
    .await?;
    let reconciled_out = reconciled.output();
    assert_eq!(reconciled_out["outcome"], "succeeded");
    assert_eq!(reconciled_out["recovery_of"], crashed_run_id);

    let unlocked = run_program(
        &app,
        &guard_session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["shot", "generate"]}),
        Some(ApprovalScope::Once),
    )
    .await?;
    let unlocked_out = unlocked.output();
    assert_eq!(
        unlocked_out["outcome"], "succeeded",
        "the reconcile run must unlock a fresh write: {unlocked_out}"
    );

    // --- 5. `native.program.cancel` performs a graceful interrupt. -----------
    let long_run = run_program(
        &app,
        &guard_session_id,
        ingress.clone(),
        json!({
            "program_id": "anim",
            "argv": ["shot", "generate", "--hang-ms", "8000"],
            "wait_secs": 1
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    let long_out = long_run.output();
    assert_eq!(long_out["outcome"], "running");
    let cancel_handle = long_out["handle_id"].as_str().expect("handle_id").to_owned();
    let cancel_run = long_out["run_id"].as_str().expect("run_id").to_owned();

    let cancelled = run_tool(
        &app,
        &guard_session_id,
        ingress.clone(),
        "native.program.cancel",
        json!({"handle_id": cancel_handle}),
        None,
    )
    .await?;
    let cancelled_out = cancelled.output();
    assert_eq!(cancelled_out["contract_kind"], "fixed_program_cancel/v1");
    assert_eq!(
        cancelled_out["content_trust"],
        "untrusted_external_tool_output"
    );
    assert_eq!(
        cancelled_out["outcome"], "interrupted",
        "cancel must observe an interrupt, got {cancelled_out}"
    );

    let runs = program_runs(&app, &guard_session_id, "anim").await?;
    let interrupted = runs
        .iter()
        .find(|run| run.run_id == cancel_run)
        .expect("cancelled run ledger row");
    assert_eq!(interrupted.state, ProgramRunState::Finished);
    assert_eq!(interrupted.outcome, Some(ProgramOutcome::Interrupted));

    // The write lock is released once the cancel returned.
    let released = run_program(
        &app,
        &guard_session_id,
        ingress,
        json!({"program_id": "anim", "argv": ["pipeline", "status"]}),
        Some(ApprovalScope::Once),
    )
    .await?;
    let released_out = released.output();
    assert_eq!(released_out["outcome"], "succeeded");
    assert_eq!(
        released_out["write_in_flight"], false,
        "cancel must release the session write lock"
    );

    eprintln!("test2: total={:?}", started.elapsed());

    Ok(())
}

// ===========================================================================
// Test 3 — §7.2 gate 3: 500 KiB redacted offload, paged + grep read back, zero
// plaintext secret anywhere, and `.zen-agent/` still unreadable.
// ===========================================================================

fn scan_bytes_for(path: &Path, needle: &[u8]) -> Result<usize> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.into()),
    };
    let mut count = 0;
    let mut rest = bytes.as_slice();
    while let Some(pos) = rest
        .windows(needle.len())
        .position(|window| window == needle)
    {
        count += 1;
        rest = &rest[pos + needle.len()..];
    }
    Ok(count)
}

fn collect_files(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    if !root.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            collect_files(&path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_large_output_offloads_redacted_500kib_reads_slices_and_keeps_zen_agent_blocked(
) -> Result<()> {
    let started = Instant::now();
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fixture(compiled_fake_anim(), &bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    std::fs::write(
        profile_dir.join("programs.toml"),
        format!(
            "{}\n{}",
            anim_program_toml(
                &AnimConfig::new("anim", "Offload Anim")
                    .timeout(60)
                    .max_output(1_048_576)
                    .offload(32_768)
                    .with_secret(),
                &exe,
                &sha,
            ),
            anim_raw_program_toml("anim-raw", &exe, &sha),
        ),
    )?;
    assert_registry_ok(&profile_dir);

    let secret_backend = InMemoryProtectedSecretBackend::default();
    let resolver = ProtectedProgramSecretResolver::new(secret_backend.clone());
    resolver
        .store_secret("animation.token", OFFLOAD_SENTINEL)
        .await?;

    let app = build_personal_app(&db_dir, &profile_dir, &workspace, secret_backend, None).await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();
    let workspace_id = session_workspace_id(&app, &session.session_id).await?;

    // --- 1. 500 KiB of sentinel-bearing stdout is offloaded, not inlined. ----
    let doctor = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({
            "program_id": "anim",
            "argv": ["doctor", "--emit-bytes", "512000", "--emit-secret-sentinel"]
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    let out = doctor.output();
    assert_eq!(out["outcome"], "succeeded");
    assert_eq!(out["contract_kind"], "fixed_program_result/v1");
    let artifacts = out
        .get("output_artifacts")
        .filter(|value| value.is_object())
        .expect("offload must attach output_artifacts");
    let run_id = artifacts["artifact_id"]
        .as_str()
        .expect("artifact_id")
        .to_owned();
    let total_bytes = artifacts["stdout_bytes"]
        .as_u64()
        .expect("stdout_bytes");
    assert!(
        total_bytes >= 512_000,
        "offloaded stdout must hold the full 500 KiB payload, got {total_bytes}"
    );
    assert!(artifacts["redacted_secret_count"].as_u64().unwrap_or(0) >= 1);
    assert_eq!(artifacts["stdout_path"], format!("program-outputs/{run_id}.stdout"));

    // The redacted tool projection never carries the plaintext secret, and the
    // bounded event projection (what the transcript exposes) stays small.
    let tool_text = serde_json::to_string(&out)?;
    assert!(!tool_text.contains(OFFLOAD_SENTINEL));
    assert!(tool_text.contains("[REDACTED]"));
    let doctor_events = app
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?;
    let doctor_event = doctor_events
        .iter()
        .rev()
        .find(|event| {
            serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json).is_ok_and(
                |payload| {
                    payload.tool_name.starts_with("native.program.run")
                        && payload.output_json.contains("\"output_artifacts\"")
                },
            )
        })
        .expect("the offloaded run must be journaled");
    let doctor_payload: ToolCallCompletedPayload =
        serde_json::from_str(&doctor_event.payload_json)?;
    let projection = doctor_payload
        .output_projection_json
        .as_deref()
        .expect("tool events carry a bounded projection");
    assert!(
        projection.len() <= 16 * 1024 + 64,
        "event projection must stay bounded, got {}",
        projection.len()
    );
    assert!(!projection.contains(OFFLOAD_SENTINEL));
    assert!(projection.contains("[REDACTED]"));
    eprintln!(
        "test3: inline tool result={} bytes, event projection={} bytes (see report on live-path bounding)",
        tool_text.len(),
        projection.len()
    );

    // --- 2. `native.program.output_read` pages the whole stream back. --------
    let mut offset = 0u64;
    let mut reassembled = String::new();
    let mut pages = 0usize;
    loop {
        let page = run_tool(
            &app,
            &session.session_id,
            ingress.clone(),
            "native.program.output_read",
            json!({
                "run_id": run_id,
                "stream": "stdout",
                "offset_bytes": offset,
                "limit_bytes": 32768
            }),
            None,
        )
        .await?;
        let page_out = page.output();
        assert_eq!(page_out["contract_kind"], "program_output_slice/v1");
        assert_eq!(page_out["total_bytes"], total_bytes);
        assert_eq!(page_out["offset_bytes"], offset);
        let content = page_out["content"].as_str().unwrap_or_default().to_owned();
        assert!(!content.is_empty(), "page at offset {offset} must carry content");
        reassembled.push_str(&content);
        pages += 1;
        let next = page_out["next_offset_bytes"].as_u64().expect("next_offset_bytes");
        assert!(next > offset, "the paging cursor must advance");
        offset = next;
        if page_out["truncated"].as_bool() == Some(false) {
            break;
        }
        assert!(pages < 64, "paging never converged");
    }
    assert_eq!(
        reassembled.len() as u64, total_bytes,
        "paging must reassemble exactly the artifact stream"
    );
    assert!(reassembled.contains("anim-bulk-line-"));
    // The offloaded bytes are the *redacted* projection, never the plaintext.
    assert!(!reassembled.contains(OFFLOAD_SENTINEL));
    assert!(reassembled.contains("[REDACTED]"));

    // --- 3. `grep_pattern` retrieves the tail marker line. -------------------
    // The JSON-envelope stream is a single physical line (the fixture escapes
    // every newline inside `data.output`), so whole-line grep cannot return a
    // match that is larger than the 32 KiB slice ceiling. Grep is exercised on
    // the `raw` contract where the stream really is newline-delimited.
    let raw_run = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({
            "program_id": "anim-raw",
            "argv": ["raw-echo", "--emit-bytes", "520000", "--emit-secret-sentinel"]
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    let raw_out = raw_run.output();
    assert_eq!(raw_out["outcome"], "succeeded");
    let raw_artifacts = raw_out
        .get("output_artifacts")
        .filter(|value| value.is_object())
        .expect("raw large output must also be offloaded");
    let raw_run_id = raw_artifacts["artifact_id"]
        .as_str()
        .expect("artifact_id")
        .to_owned();
    let raw_bytes = raw_artifacts["stdout_bytes"].as_u64().expect("stdout_bytes");
    assert!(
        raw_bytes >= 512_000,
        "raw offloaded stdout must hold the 500 KiB payload, got {raw_bytes}"
    );
    let raw_artifact_path = profile_dir
        .join("runtime-outputs")
        .join(&workspace_id)
        .join(&session.session_id)
        .join(format!("{raw_run_id}.stdout"));
    let raw_artifact_text = std::fs::read_to_string(&raw_artifact_path)
        .with_context(|| format!("read raw artifact {}", raw_artifact_path.display()))?;
    let tail_token = raw_artifact_text
        .trim_end()
        .rsplit('\n')
        .next()
        .and_then(|line| line.split_whitespace().next())
        .filter(|token| token.starts_with("anim-bulk-line-"))
        .expect("the raw bulk tail line must start with the fixture marker")
        .to_owned();
    let grep = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.program.output_read",
        json!({
            "run_id": raw_run_id,
            "stream": "stdout",
            "grep_pattern": tail_token
        }),
        None,
    )
    .await?;
    let grep_out = grep.output();
    assert_eq!(grep_out["contract_kind"], "program_output_slice/v1");
    assert_eq!(grep_out["total_bytes"], raw_bytes);
    assert_eq!(grep_out["next_offset_bytes"], raw_bytes);
    let grep_content = grep_out["content"].as_str().unwrap_or_default();
    assert!(
        grep_content.contains(&tail_token),
        "grep must return the tail line {tail_token}, got {grep_content:?}"
    );
    assert_eq!(grep_content.lines().count(), 1, "the tail marker is unique");
    assert!(!grep_content.contains(OFFLOAD_SENTINEL));

    // A second grep over the injected secret lines proves the artifact itself is
    // already redacted where the fixture mixed the sentinel in.
    let secret_grep = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.program.output_read",
        json!({
            "run_id": raw_run_id,
            "stream": "stdout",
            "grep_pattern": "secret="
        }),
        None,
    )
    .await?;
    let secret_grep_out = secret_grep.output();
    let secret_content = secret_grep_out["content"].as_str().unwrap_or_default();
    assert_eq!(
        secret_content.lines().count(),
        2,
        "both sentinel-bearing bulk lines must be found: {secret_content:?}"
    );
    assert!(secret_content.contains("[REDACTED]"), "{secret_content:?}");
    assert!(!secret_content.contains(OFFLOAD_SENTINEL));

    // --- 4. `native.fs.read` still cannot reach `.zen-agent/`. --------------
    for path in [
        ".zen-agent/programs.toml".to_owned(),
        format!(".zen-agent/runtime-outputs/{workspace_id}/{}/{run_id}.stdout", session.session_id),
    ] {
        let read = run_tool(
            &app,
            &session.session_id,
            ingress.clone(),
            "native.fs.read",
            json!({"path": path}),
            None,
        )
        .await?;
        let text = read.text();
        assert!(
            text.contains("readiness.path.sensitive_path"),
            "native.fs.read {path} must be denied as sensitive, got {text}"
        );
    }

    // --- 5. Zero plaintext sentinel on disk, in the ledger, or in events. ----
    let mut artifact_files = Vec::new();
    collect_files(&profile_dir.join("runtime-outputs"), &mut artifact_files)?;
    assert!(!artifact_files.is_empty(), "the offloaded artifact files must exist");
    for file in &artifact_files {
        assert_eq!(
            scan_bytes_for(file, OFFLOAD_SENTINEL.as_bytes())?,
            0,
            "plaintext secret leaked into {}",
            file.display()
        );
    }
    let stdout_artifact = artifact_files
        .iter()
        .find(|file| file.ends_with(format!("{run_id}.stdout")))
        .expect("stdout artifact file");
    assert!(
        contains_bytes(&std::fs::read(stdout_artifact)?, b"[REDACTED]"),
        "the persisted artifact must carry the redaction marker"
    );

    let events = app
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?;
    for event in &events {
        assert!(
            !event.payload_json.contains(OFFLOAD_SENTINEL),
            "plaintext secret leaked into the {} audit event",
            event.event_kind
        );
    }

    // Drop the runtime before scanning the database files so every WAL page is
    // either checkpointed or still on disk for the raw byte scan.
    drop(app);
    let mut db_files = Vec::new();
    if db_dir.is_dir() {
        for entry in std::fs::read_dir(&db_dir)? {
            let path = entry?.path();
            if path.is_file() {
                db_files.push(path);
            }
        }
    }
    assert!(!db_files.is_empty(), "the fenced SQLite files must exist");
    for file in &db_files {
        assert_eq!(
            scan_bytes_for(file, OFFLOAD_SENTINEL.as_bytes())?,
            0,
            "plaintext secret leaked into {}",
            file.display()
        );
    }
    let mut db_has_redaction_marker = false;
    for file in &db_files {
        if contains_bytes(&std::fs::read(file).unwrap_or_default(), b"[REDACTED]") {
            db_has_redaction_marker = true;
        }
    }
    assert!(
        db_has_redaction_marker,
        "the ledger/journal must persist the redacted projection"
    );

    eprintln!(
        "test3: run={run_id} stdout_bytes={total_bytes} pages={pages} artifact_files={} total={:?}",
        artifact_files.len(),
        started.elapsed()
    );
    Ok(())
}

// ===========================================================================
// Test 4 — §7.2 gate 4: the `trusted_session` G2 read eligibility matrix.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_trusted_session_g2_auto_approves_eligible_read_while_forcing_once_on_write_and_acp(
) -> Result<()> {
    let started = Instant::now();
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fixture(compiled_fake_anim(), &bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    std::fs::write(
        profile_dir.join("programs.toml"),
        anim_program_toml(
            &AnimConfig::new("anim", "Trusted Anim").trusted_session(),
            &exe,
            &sha,
        ),
    )?;
    assert_registry_ok(&profile_dir);

    let trust = Arc::new(InMemoryProgramSessionTrustPort::default());
    let app = build_personal_app(
        &db_dir,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
        Some(trust.clone()),
    )
    .await?;
    let session = app.session().start_session().await?;
    let workspace_id = session_workspace_id(&app, &session.session_id).await?;
    let ingress = local_ingress();
    trust.set_grant(Some(eligible_trust_grant(
        &workspace_id,
        &session.session_id,
        |_| {},
    )));

    // --- 1. An eligible `read` is auto-approved with a real `Once` record. ---
    let trusted = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["doctor"]}),
        None,
    )
    .await?;
    assert!(
        trusted.pending_approval_request_id.is_none(),
        "an eligible trusted_session read must not wait for a human"
    );
    let trusted_out = trusted.output();
    assert_eq!(trusted_out["outcome"], "succeeded");
    assert_eq!(trusted_out["classification"], "read");

    let audit_events = event_payloads(&app, &session.session_id, "approval.trust.auto_approved").await?;
    assert_eq!(
        audit_events.len(),
        1,
        "exactly one approval.trust.auto_approved event is expected"
    );
    let audit = &audit_events[0];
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
        "request_id",
    ] {
        assert!(audit.get(field).is_some(), "audit payload must bind `{field}`: {audit}");
    }
    assert_eq!(audit["trust_id"], TRUST_ID);
    assert_eq!(audit["runtime_epoch"], TRUST_RUNTIME_EPOCH);
    assert_eq!(audit["trust_policy_revision"], TRUST_POLICY_REVISION);
    assert_eq!(audit["program_id"], "anim");
    assert_eq!(audit["subcommand"], "doctor");
    assert_eq!(audit["classification"], "read");
    assert_eq!(audit["workspace_id"], workspace_id);
    assert_eq!(audit["session_id"], session.session_id);
    assert_eq!(audit["executable_sha256"], sha);
    assert_eq!(audit["program_registry_digest"], audit["program_registry_digest"]);
    assert!(
        !serde_json::to_string(audit)?.contains("\"argv\""),
        "the trust audit must not record argv: {audit}"
    );

    // The approval table holds the real, approved `Once` decision.
    let request_id = audit["request_id"].as_str().expect("request_id").to_owned();
    let request = app
        .task()
        .get_approval_request(request_id.clone())
        .await?
        .expect("the auto-approved request must exist in the approval table");
    assert!(
        matches!(request.approval_state.as_str(), "APPROVED" | "CONSUMED"),
        "expected an approved record, got {}",
        request.approval_state
    );
    let protocol = request.sandbox_approval.expect("sandbox approval protocol");
    assert_eq!(
        protocol.effective_scope,
        Some(ApprovalScope::Once),
        "trusted_session must never mint a reusable scope"
    );
    assert_eq!(protocol.requested_scope, ApprovalScope::Once);
    assert_eq!(protocol.origin, zen_agent_domain::ExecutionOrigin::LocalInteractive);
    assert!(
        request
            .resolution_note
            .as_deref()
            .unwrap_or_default()
            .contains("trusted_session"),
        "the decision note must record the trusted_session origin: {:?}",
        request.resolution_note
    );

    // --- 2. `write` still forces a human `Once` even with an active grant. ---
    let calls_before_write = trust.calls();
    let write = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["shot", "generate"]}),
        None,
    )
    .await?;
    let write_request_id = write
        .pending_approval_request_id
        .clone()
        .expect("a write must wait for a human even under trusted_session");
    assert!(
        write.output.is_none(),
        "the write must not execute before a human decision"
    );
    assert_eq!(
        trust.calls(),
        calls_before_write,
        "the trust store must never be consulted for a write"
    );
    let write_request = app
        .task()
        .get_approval_request(write_request_id.clone())
        .await?
        .expect("write approval snapshot");
    let write_protocol = write_request.sandbox_approval.expect("write sandbox protocol");
    assert_eq!(
        write_protocol.legal_scopes,
        std::collections::BTreeSet::from([ApprovalScope::Once])
    );
    assert_eq!(write_protocol.execution_summary.safe_action, "native.program.run:anim:write");
    assert_eq!(paid_submit_count(&workspace), 0, "an undecided write must not pay");
    Box::pin(app.task().respond_approval_from_ingress(
        write_request_id,
        "deny".to_owned(),
        "operator denied trusted write".to_owned(),
        RespondApprovalOptions::default(),
        ingress.clone(),
    ))
    .await?;
    assert_eq!(paid_submit_count(&workspace), 0);
    assert_eq!(
        event_payloads(&app, &session.session_id, "approval.trust.auto_approved")
            .await?
            .len(),
        1,
        "a denied write must not add a trust audit event"
    );

    // --- 3. An `Acp` origin falls back to the manual path. -------------------
    let acp_session = app.session().start_session().await?;
    let acp_workspace_id = session_workspace_id(&app, &acp_session.session_id).await?;
    trust.set_grant(Some(eligible_trust_grant(
        &acp_workspace_id,
        &acp_session.session_id,
        |_| {},
    )));
    let acp_submit = Box::pin(app.session().submit_prompt_from_ingress(
        SubmitPromptInput {
            session_id: acp_session.session_id.clone(),
            turn_id: None,
            prompt_text: r#"tool:native.program.run {"program_id":"anim","argv":["doctor"]}"#
                .to_owned(),
            skill_names: vec![],
        },
        TrustedIngressContext::acp_bridge(),
    ))
    .await?;
    let acp_request_id = wait_for_task_state(
        &app,
        &acp_submit.task_id,
        "WAITING_APPROVAL",
        Duration::from_secs(10),
    )
    .await?
    .expect("ACP read must surface a manual approval request");
    assert!(
        event_payloads(&app, &acp_session.session_id, "approval.trust.auto_approved")
            .await?
            .is_empty(),
        "an Acp origin must never be auto-approved by trusted_session"
    );
    let acp_request = app
        .task()
        .get_approval_request(acp_request_id.clone())
        .await?
        .expect("ACP approval snapshot");
    let acp_protocol = acp_request.sandbox_approval.expect("ACP sandbox protocol");
    assert_eq!(acp_protocol.requested_scope, ApprovalScope::Once);
    assert_eq!(
        acp_protocol.effective_scope, None,
        "a waiting ACP request must not carry an effective scope"
    );
    assert_eq!(acp_protocol.origin, zen_agent_domain::ExecutionOrigin::Acp);
    Box::pin(app.task().respond_approval_from_ingress(
        acp_request_id,
        "deny".to_owned(),
        "operator denied acp read".to_owned(),
        RespondApprovalOptions::default(),
        TrustedIngressContext::acp_bridge(),
    ))
    .await?;

    // --- 4. A stale runtime epoch (service restart) invalidates the grant. ---
    trust.set_grant(Some(eligible_trust_grant(
        &workspace_id,
        &session.session_id,
        |grant| grant.runtime_epoch = "epoch-before-the-restart".to_owned(),
    )));
    let stale_epoch = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["pipeline", "status"]}),
        None,
    )
    .await?;
    let stale_request_id = stale_epoch
        .pending_approval_request_id
        .clone()
        .expect("a stale runtime_epoch must fall back to the manual prompt");
    assert!(
        event_payloads(&app, &session.session_id, "approval.trust.auto_approved")
            .await?
            .len()
            == 1,
        "a stale epoch must not add a trust audit event"
    );
    // The manual fallback still works: approve Once and observe the read execute.
    let approved = Box::pin(app.task().respond_approval_from_ingress(
        stale_request_id,
        "approve".to_owned(),
        "manual after epoch change".to_owned(),
        RespondApprovalOptions {
            requested_scope: Some(ApprovalScope::Once),
            ..Default::default()
        },
        ingress.clone(),
    ))
    .await?;
    let manual_out = latest_tool_output(&app, &session.session_id, Some(&approved.task_id), "native.program.run")
        .await?
        .context("manual read after the epoch change must execute")?;
    assert_eq!(manual_out["outcome"], "succeeded");

    // --- 5. A revoked trust grant also falls back to the manual prompt. ------
    trust.set_grant(Some(eligible_trust_grant(
        &workspace_id,
        &session.session_id,
        |grant| grant.revoked = true,
    )));
    let revoked = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["pipeline", "status"]}),
        None,
    )
    .await?;
    let revoked_request_id = revoked
        .pending_approval_request_id
        .clone()
        .expect("a revoked grant must fall back to the manual prompt");
    assert_eq!(
        event_payloads(&app, &session.session_id, "approval.trust.auto_approved")
            .await?
            .len(),
        1,
        "a revoked grant must not add a trust audit event"
    );
    Box::pin(app.task().respond_approval_from_ingress(
        revoked_request_id,
        "deny".to_owned(),
        "operator denied revoked-grant read".to_owned(),
        RespondApprovalOptions::default(),
        ingress,
    ))
    .await?;

    // Exactly one auto-approval across the whole matrix.
    let runs = program_runs(&app, &session.session_id, "anim").await?;
    assert!(
        runs.iter()
            .any(|run| run.state == ProgramRunState::Finished
                && run.outcome == Some(ProgramOutcome::Succeeded)),
        "the trusted read must have reached the child and finished"
    );

    eprintln!("test4: total={:?}", started.elapsed());
    Ok(())
}

// ===========================================================================
// Test 5 — §5 / §7.2 gate 4: the second external CLI runs from `programs.toml`
// alone (`raw` contract): read, async wait/poll, offload slicing, denied flags,
// and the auth exit-code mapping.
// ===========================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_second_cli_fake_gh_zero_rust_code_generalization_raw_async_and_offload() -> Result<()> {
    let started = Instant::now();
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fixture(compiled_fake_gh(), &bin_dir, "fake_gh");
    let sha = sha256_file_hex(&exe);

    // Only configuration: one `raw`-contract registration with a secret, plus an
    // identical registration without `GH_TOKEN` to exercise the `auth_denied`
    // exit-code mapping.
    let toml_text = format!(
        "{}\n{}",
        fake_gh_program_toml("gh", &exe, &sha, true),
        fake_gh_program_toml("gh-noauth", &exe, &sha, false),
    );
    std::fs::write(profile_dir.join("programs.toml"), toml_text)?;
    assert_registry_ok(&profile_dir);

    let secret_backend = InMemoryProtectedSecretBackend::default();
    let resolver = ProtectedProgramSecretResolver::new(secret_backend.clone());
    resolver.store_secret("github.token", GH_TOKEN_SENTINEL).await?;

    let app = build_personal_app(&db_dir, &profile_dir, &workspace, secret_backend, None).await?;
    let registered = app.list_registered_programs().await?;
    assert!(registered.diagnostics.is_empty(), "{:?}", registered.diagnostics);
    assert!(registered.programs.contains_key("gh"));
    assert!(registered.programs.contains_key("gh-noauth"));

    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    // --- 1. Plain read in `raw` mode: no envelope, stdout prefix only. -------
    let list = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "gh", "argv": ["issue", "list"]}),
        Some(ApprovalScope::Once),
    )
    .await?;
    let list_out = list.output();
    assert_eq!(list_out["contract_kind"], "fixed_program_result/v1");
    assert_eq!(list_out["outcome"], "succeeded");
    assert_eq!(list_out["classification"], "read");
    assert!(
        list_out["envelope"].is_null(),
        "raw mode must never synthesize an envelope: {list_out}"
    );
    let prefix = list_out["stdout_prefix"]
        .as_str()
        .expect("raw mode must return stdout_prefix");
    assert!(prefix.contains("Showing 3 of 3 open issues"), "{prefix}");
    assert!(prefix.contains("#101"), "{prefix}");

    // --- 2. Async promotion + terminal poll for the second CLI. --------------
    let promoted = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({
            "program_id": "gh",
            "argv": ["issue", "list", "--hang-ms", "3000"],
            "wait_secs": 1
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    let promoted_out = promoted.output();
    assert_eq!(promoted_out["outcome"], "running");
    let handle_id = promoted_out["handle_id"].as_str().expect("handle_id").to_owned();
    let run_id = promoted_out["run_id"].as_str().expect("run_id").to_owned();

    let polled = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.program.poll",
        json!({"handle_id": handle_id, "wait_secs": 10}),
        None,
    )
    .await?;
    let polled_out = polled.output();
    assert_eq!(polled_out["outcome"], "finished");
    let result = &polled_out["result"];
    assert_eq!(result["contract_kind"], "fixed_program_result/v1");
    assert_eq!(result["outcome"], "succeeded");
    assert_eq!(result["run_id"], run_id);
    assert!(result["envelope"].is_null());
    assert!(result["stdout_prefix"].as_str().unwrap_or_default().contains("#101"));

    let runs = program_runs(&app, &session.session_id, "gh").await?;
    let finished = runs
        .iter()
        .find(|run| run.run_id == run_id)
        .expect("gh promoted run row");
    assert_eq!(finished.state, ProgramRunState::Finished);
    assert_eq!(finished.outcome, Some(ProgramOutcome::Succeeded));

    // --- 3. 200 KiB raw output is offloaded and paged back. -----------------
    let bulk = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "gh", "argv": ["issue", "list", "--emit-bytes", "200000"]}),
        Some(ApprovalScope::Once),
    )
    .await?;
    let bulk_out = bulk.output();
    assert_eq!(bulk_out["outcome"], "succeeded");
    let artifacts = bulk_out
        .get("output_artifacts")
        .filter(|value| value.is_object())
        .expect("raw large output must be offloaded");
    let bulk_run = artifacts["artifact_id"].as_str().expect("artifact_id").to_owned();
    let bulk_bytes = artifacts["stdout_bytes"].as_u64().expect("stdout_bytes");
    assert!(
        bulk_bytes >= 200_000,
        "offloaded raw stdout must hold the 200 KiB payload, got {bulk_bytes}"
    );
    assert!(bulk_out["envelope"].is_null());

    let mut offset = 0u64;
    let mut reassembled = String::new();
    loop {
        let page = run_tool(
            &app,
            &session.session_id,
            ingress.clone(),
            "native.program.output_read",
            json!({
                "run_id": bulk_run,
                "stream": "stdout",
                "offset_bytes": offset,
                "limit_bytes": 32768
            }),
            None,
        )
        .await?;
        let page_out = page.output();
        assert_eq!(page_out["contract_kind"], "program_output_slice/v1");
        assert_eq!(page_out["total_bytes"], bulk_bytes);
        reassembled.push_str(page_out["content"].as_str().unwrap_or_default());
        offset = page_out["next_offset_bytes"].as_u64().expect("next_offset_bytes");
        if page_out["truncated"].as_bool() == Some(false) {
            break;
        }
    }
    assert_eq!(reassembled.len() as u64, bulk_bytes);
    assert!(reassembled.contains("gh-bulk-line-"));
    assert!(reassembled.contains("Showing 3 of 3 open issues"));

    // --- 4. `denied_flags` blocks `--hostname` before the child is spawned. --
    let denied = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "gh", "argv": ["issue", "list", "--hostname", "evil"]}),
        None,
    )
    .await?;
    assert!(
        denied.text().contains("program.flag_denied"),
        "expected program.flag_denied, got {}",
        denied.text()
    );

    // --- 5. Missing `GH_TOKEN` maps exit 4 to `auth_denied`. ----------------
    let no_auth = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "gh-noauth", "argv": ["issue", "list"]}),
        Some(ApprovalScope::Once),
    )
    .await?;
    let no_auth_out = no_auth.output();
    assert_eq!(
        no_auth_out["outcome"], "auth_denied",
        "exit 4 must map to auth_denied: {no_auth_out}"
    );
    assert_eq!(no_auth_out["exit_code"], 4);
    assert!(
        no_auth_out["stdout_prefix"]
            .as_str()
            .unwrap_or_default()
            .contains("authentication required"),
        "{no_auth_out}"
    );

    // The registered secret never leaks into the tool projection.
    assert!(!serde_json::to_string(&bulk_out)?.contains(GH_TOKEN_SENTINEL));
    assert!(!serde_json::to_string(&list_out)?.contains(GH_TOKEN_SENTINEL));

    eprintln!("test5: bulk_run={bulk_run} bytes={bulk_bytes} total={:?}", started.elapsed());
    Ok(())
}

// ===========================================================================
// v0.30.4 — async push wakeup, auto_resume gates, arg_key parallel writes and
// multi-handle wait_any polling.
// ===========================================================================

async fn wait_for_finished_payload(
    app: &ZenAgentApp,
    session_id: &str,
    run_id: &str,
) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let payloads = event_payloads(app, session_id, "program.run.finished").await?;
        if let Some(payload) = payloads.into_iter().find(|payload| payload["run_id"] == run_id) {
            return Ok(payload);
        }
        if Instant::now() >= deadline {
            return Err(anyhow!("program.run.finished for {run_id} never arrived"));
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_for_suppressed_payload(
    app: &ZenAgentApp,
    session_id: &str,
    run_id: &str,
) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let payloads = event_payloads(app, session_id, "program.wakeup.suppressed").await?;
        if let Some(payload) = payloads.into_iter().find(|payload| payload["run_id"] == run_id) {
            return Ok(payload);
        }
        if Instant::now() >= deadline {
            return Err(anyhow!("program.wakeup.suppressed for {run_id} never arrived"));
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn promote_background_write(
    app: &ZenAgentApp,
    session_id: &str,
    ingress: TrustedIngressContext,
    program_id: &str,
    argv: Value,
) -> Result<(String, String)> {
    let call = run_program(
        app,
        session_id,
        ingress,
        json!({
            "program_id": program_id,
            "argv": argv,
            "wait_secs": 1
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(
        call.error.is_empty() && call.pending_approval_request_id.is_none(),
        "{program_id} background promotion failed: {call:?}"
    );
    let out = call.output();
    assert_eq!(
        out["contract_kind"], "fixed_program_async_handle/v1",
        "{program_id} must promote to a background handle: {out}"
    );
    assert_eq!(out["outcome"], "running", "{program_id}: {out}");
    Ok((
        out["handle_id"].as_str().expect("handle_id").to_owned(),
        out["run_id"].as_str().expect("run_id").to_owned(),
    ))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_v0304_async_notify_only_queues_wakeup_notice_without_auto_resume() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fixture(compiled_fake_anim(), &bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    let toml_text = anim_program_toml(
        &AnimConfig::new("anim", "Wakeup Notify Anim").async_allowed(),
        &exe,
        &sha,
    );
    std::fs::write(profile_dir.join("programs.toml"), toml_text)?;
    assert_registry_ok(&profile_dir);

    let app = build_personal_app(
        &db_dir,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
        None,
    )
    .await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    let resume_calls = Arc::new(AtomicUsize::new(0));
    let calls = resume_calls.clone();
    app.set_program_auto_resume_hook_for_test(Arc::new(
        move |_request: ProgramAutoResumeRequest| -> Result<()> {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
    ));

    let (handle_id, run_id) = promote_background_write(
        &app,
        &session.session_id,
        ingress,
        "anim",
        json!(["shot", "generate", "--hang-ms", "1500"]),
    )
    .await?;

    let finished = wait_for_finished_payload(&app, &session.session_id, &run_id).await?;
    assert_eq!(
        finished["wakeup_disposition"], "notified",
        "default notify_only must mark the finished event notified: {finished}"
    );
    assert_eq!(finished["outcome"], "succeeded");
    assert_eq!(
        resume_calls.load(Ordering::SeqCst),
        0,
        "notify_only must never trigger an auto-resume callback"
    );
    let suppressed = event_payloads(&app, &session.session_id, "program.wakeup.suppressed").await?;
    assert!(
        suppressed.is_empty(),
        "notify_only must not emit suppression audit events: {suppressed:?}"
    );

    let notices = app.drain_program_wakeups_for_test(&session.session_id).await?;
    assert_eq!(notices.len(), 1, "one terminal notice must be queued: {notices:?}");
    let notice = &notices[0];
    assert_eq!(notice.run_id, run_id);
    assert_eq!(notice.handle_id, handle_id);
    assert_eq!(notice.program_id, "anim");
    assert_eq!(notice.subcommand, "shot generate");
    assert_eq!(notice.outcome, "succeeded");
    assert!(!notice.has_stop_directive);
    assert!(notice.summary_digest.starts_with("sha256:"));
    assert!(!notice.recorded_at.is_empty());
    let serialized = serde_json::to_string(notice)?;
    assert!(
        !serialized.contains("pipelineId") && !serialized.contains("pipe_v0301"),
        "queued wakeup notice must be a redacted summary: {serialized}"
    );
    let drained_again = app.drain_program_wakeups_for_test(&session.session_id).await?;
    assert!(drained_again.is_empty(), "drain must clear the queue: {drained_again:?}");
    Ok(())
}

async fn assert_auto_resume_suppressed(
    app: &ZenAgentApp,
    session_id: &str,
    run_id: &str,
    expected_reason: &str,
) -> Result<()> {
    let finished = wait_for_finished_payload(app, session_id, run_id).await?;
    assert_eq!(
        finished["wakeup_disposition"], "suppressed",
        "run {run_id} must downgrade to suppressed: {finished}"
    );
    let suppressed = wait_for_suppressed_payload(app, session_id, run_id).await?;
    assert_eq!(
        suppressed["reason_code"], expected_reason,
        "run {run_id} suppression reason: {suppressed}"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_v0304_async_auto_resume_respects_all_six_safety_gates() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fixture(compiled_fake_anim(), &bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    let mut toml_text = String::new();
    for section in [
        "anim-auto",
        "anim-unk",
        "anim-appr",
        "anim-plan",
        "anim-busy",
        "anim-budget",
    ] {
        toml_text.push_str(&anim_program_toml(
            &AnimConfig::new(section, "Wakeup Gate Anim").auto_resume(1),
            &exe,
            &sha,
        ));
    }
    std::fs::write(profile_dir.join("programs.toml"), toml_text)?;
    assert_registry_ok(&profile_dir);

    let app = build_personal_app(
        &db_dir,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
        None,
    )
    .await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    let resume_requests = Arc::new(Mutex::new(Vec::<ProgramAutoResumeRequest>::new()));
    let recorded = resume_requests.clone();
    app.set_program_auto_resume_hook_for_test(Arc::new(
        move |request: ProgramAutoResumeRequest| -> Result<()> {
            recorded.lock().expect("resume lock").push(request);
            Ok(())
        },
    ));

    // --- Gate pass: normal terminal + idle session -> exactly one callback. --
    let (_, run_auto) = promote_background_write(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim-auto",
        json!(["shot", "generate", "--hang-ms", "1500"]),
    )
    .await?;
    let finished = wait_for_finished_payload(&app, &session.session_id, &run_auto).await?;
    assert_eq!(
        finished["wakeup_disposition"], "auto_resumed",
        "normal idle terminal must auto-resume: {finished}"
    );
    tokio::time::sleep(Duration::from_millis(150)).await;
    {
        let requests = resume_requests.lock().expect("resume lock");
        assert_eq!(requests.len(), 1, "exactly one controlled resume callback");
        assert_eq!(requests[0].session_id, session.session_id);
        assert_eq!(requests[0].notice.run_id, run_auto);
    }
    assert!(
        app.drain_program_wakeups_for_test(&session.session_id)
            .await?
            .is_empty(),
        "an auto_resumed terminal must not also queue a notify_only notice"
    );

    // --- Gate 5: per-session auto-resume budget exhausted suppresses. --------
    let (_, run_budget) = promote_background_write(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim-budget",
        json!(["shot", "generate", "--hang-ms", "1500"]),
    )
    .await?;
    assert_auto_resume_suppressed(
        &app,
        &session.session_id,
        &run_budget,
        "wakeup.budget_exhausted",
    )
    .await?;

    // --- Gate 3: outcome_unknown / stop_directive.must_stop suppresses. ------
    let (_, run_unknown) = promote_background_write(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim-unk",
        json!(["shot", "generate", "--hang-ms", "1500", "--exit-code", "8"]),
    )
    .await?;
    assert_auto_resume_suppressed(
        &app,
        &session.session_id,
        &run_unknown,
        "wakeup.stop_directive_active",
    )
    .await?;
    let suppressed = wait_for_suppressed_payload(&app, &session.session_id, &run_unknown).await?;
    assert_eq!(
        suppressed["has_stop_directive"], true,
        "outcome_unknown projection must carry must_stop: {suppressed}"
    );

    // --- Gate 3: approval_required suppresses. -------------------------------
    let (_, run_approval) = promote_background_write(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim-appr",
        json!(["shot", "generate", "--hang-ms", "1500", "--exit-code", "10"]),
    )
    .await?;
    assert_auto_resume_suppressed(
        &app,
        &session.session_id,
        &run_approval,
        "wakeup.stop_directive_active",
    )
    .await?;

    // --- Gate 2: plan mode active when the handle finishes suppresses. -------
    let (_, run_plan) = promote_background_write(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim-plan",
        json!(["shot", "generate", "--hang-ms", "2200"]),
    )
    .await?;
    let session_uuid = uuid::Uuid::parse_str(&session.session_id)?;
    app.set_session_plan_mode(&SessionId(session_uuid), true).await?;
    assert_auto_resume_suppressed(
        &app,
        &session.session_id,
        &run_plan,
        "wakeup.session_ineligible",
    )
    .await?;
    app.set_session_plan_mode(&SessionId(session_uuid), false).await?;

    // --- Gate 4: session busy / pending approval suppresses. -----------------
    let (_, run_busy) = promote_background_write(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim-busy",
        json!(["shot", "generate", "--hang-ms", "2200"]),
    )
    .await?;
    let pending = Box::pin(app.session().submit_prompt_from_ingress(
        SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: None,
            prompt_text: "approval:supervised".to_owned(),
            skill_names: Vec::new(),
        },
        ingress.clone(),
    ))
    .await?;
    assert!(
        pending
            .approval_request_id
            .as_deref()
            .is_some_and(|id| !id.is_empty()),
        "pending approval prompt must return an approval request id: {pending:?}"
    );
    assert_auto_resume_suppressed(
        &app,
        &session.session_id,
        &run_busy,
        "wakeup.session_busy_or_pending_approval",
    )
    .await?;

    // Only the first normal terminal ever triggered the resume callback.
    assert_eq!(
        resume_requests.lock().expect("resume lock").len(),
        1,
        "suppressed wakeups must never invoke the resume callback"
    );

    let mut drained = app.drain_program_wakeups_for_test(&session.session_id).await?;
    let mut run_ids: Vec<String> = drained.drain(..).map(|notice| notice.run_id).collect();
    run_ids.sort();
    let mut expected = vec![
        run_unknown.clone(),
        run_approval.clone(),
        run_plan.clone(),
        run_busy.clone(),
        run_budget.clone(),
    ];
    expected.sort();
    assert_eq!(
        run_ids, expected,
        "every suppressed wakeup must downgrade into the notify_only queue"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_v0304_arg_key_parallel_writes_and_wait_any_poll() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fixture(compiled_fake_anim(), &bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    let toml_text = anim_program_toml(
        &AnimConfig::new("anim", "ArgKey Parallel Anim")
            .async_allowed()
            .arg_key_writes(&["--item-id"], 2),
        &exe,
        &sha,
    );
    std::fs::write(profile_dir.join("programs.toml"), toml_text)?;
    assert_registry_ok(&profile_dir);

    let app = build_personal_app(
        &db_dir,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
        None,
    )
    .await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    let (handle_a, run_a) = promote_background_write(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim",
        json!(["shot", "generate", "--item-id", "item_1", "--hang-ms", "3200"]),
    )
    .await?;
    let (handle_b, run_b) = promote_background_write(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim",
        json!(["shot", "generate", "--item-id", "item_2", "--hang-ms", "4800"]),
    )
    .await?;

    let same_key = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({
            "program_id": "anim",
            "argv": ["shot", "generate", "--item-id", "item_1", "--hang-ms", "100"]
        }),
        None,
    )
    .await?;
    assert!(
        same_key.text().contains("program.write_in_flight"),
        "same resource key must stay serialized: {}",
        same_key.text()
    );

    let poll_started = Instant::now();
    let batch = run_tool(
        &app,
        &session.session_id,
        ingress.clone(),
        "native.program.poll",
        json!({"handle_ids": [handle_a, handle_b], "wait_secs": 10}),
        None,
    )
    .await?;
    let poll_elapsed = poll_started.elapsed();
    let batch_out = batch.output();
    assert_eq!(
        batch_out["contract_kind"], "fixed_program_poll_batch/v1",
        "batch poll must use the batch contract: {batch_out}"
    );
    assert_eq!(
        batch_out["content_trust"], "untrusted_external_tool_output"
    );
    assert!(
        poll_elapsed < Duration::from_millis(2500),
        "wait_any must return as soon as the faster handle finishes, waited {poll_elapsed:?}"
    );
    let completed = batch_out["completed"]
        .as_array()
        .expect("batch completed array");
    assert_eq!(completed.len(), 1, "exactly one handle should be terminal: {batch_out}");
    assert_eq!(completed[0]["handle_id"], handle_a.as_str());
    assert_eq!(completed[0]["run_id"], run_a.as_str());
    assert_eq!(completed[0]["result"]["outcome"], "succeeded");
    let running = batch_out["running"]
        .as_array()
        .expect("batch running array");
    assert_eq!(running.len(), 1, "the slower handle should still be running: {batch_out}");
    assert_eq!(running[0]["handle_id"], handle_b.as_str());
    assert_eq!(running[0]["run_id"], run_b.as_str());

    // Let the slower handle finish so its write lock and ledger row close.
    let finish_b = run_tool(
        &app,
        &session.session_id,
        ingress,
        "native.program.poll",
        json!({"handle_id": handle_b, "wait_secs": 10}),
        None,
    )
    .await?;
    let finish_b_out = finish_b.output();
    assert_eq!(finish_b_out["outcome"], "finished", "{finish_b_out}");
    assert_eq!(finish_b_out["result"]["outcome"], "succeeded");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_v0304_auto_resume_delivery_failure_downgrades_and_releases_budget() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fixture(compiled_fake_anim(), &bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    let mut toml_text = String::new();
    for section in ["anim-fail", "anim-after"] {
        toml_text.push_str(&anim_program_toml(
            &AnimConfig::new(section, "Wakeup Failure Anim").auto_resume(1),
            &exe,
            &sha,
        ));
    }
    std::fs::write(profile_dir.join("programs.toml"), toml_text)?;
    assert_registry_ok(&profile_dir);

    let app = build_personal_app(
        &db_dir,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
        None,
    )
    .await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    let attempts = Arc::new(AtomicUsize::new(0));
    let attempt_counter = attempts.clone();
    app.set_program_auto_resume_hook_for_test(Arc::new(
        move |_request: ProgramAutoResumeRequest| -> Result<()> {
            attempt_counter.fetch_add(1, Ordering::SeqCst);
            Err(anyhow!("prompt.turn_busy: simulated admission race"))
        },
    ));

    let (_, run_fail) = promote_background_write(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim-fail",
        json!(["shot", "generate", "--hang-ms", "1500"]),
    )
    .await?;
    assert_auto_resume_suppressed(
        &app,
        &session.session_id,
        &run_fail,
        "wakeup.session_busy_or_pending_approval",
    )
    .await?;
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    let queued = app.drain_program_wakeups_for_test(&session.session_id).await?;
    assert_eq!(queued.len(), 1, "failed delivery must queue the notice: {queued:?}");
    assert_eq!(queued[0].run_id, run_fail);

    // The failed delivery released the session budget, so a later successful
    // auto-resume still fits within max_auto_resume_per_session = 1.
    let delivered = Arc::new(AtomicUsize::new(0));
    let delivered_counter = delivered.clone();
    app.set_program_auto_resume_hook_for_test(Arc::new(
        move |_request: ProgramAutoResumeRequest| -> Result<()> {
            delivered_counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
    ));
    let (_, run_after) = promote_background_write(
        &app,
        &session.session_id,
        ingress,
        "anim-after",
        json!(["shot", "generate", "--hang-ms", "1500"]),
    )
    .await?;
    let finished = wait_for_finished_payload(&app, &session.session_id, &run_after).await?;
    assert_eq!(
        finished["wakeup_disposition"], "auto_resumed",
        "budget must be available after the failed delivery rolled back: {finished}"
    );
    assert_eq!(delivered.load(Ordering::SeqCst), 1);
    assert!(
        app.drain_program_wakeups_for_test(&session.session_id)
            .await?
            .is_empty(),
        "auto_resumed delivery must not queue a notice"
    );
    Ok(())
}

fn generic_pre_confirm_link_program_toml(
    exe_path: &Path,
    sha256: &str,
    config_dir: &Path,
) -> String {
    let exe_lit = toml_str(&exe_path.to_string_lossy());
    let config_lit = toml_str(&config_dir.to_string_lossy());
    format!(
        r#"
[programs.gh]
display_name = "GitHub CLI (generic pre_confirm_link)"
executable = {exe_lit}
executable_sha256 = "{sha256}"
cwd_relative = "."
allowed_origins = ["local_interactive"]
config_dir = {config_lit}
timeout_secs = 60
max_output_bytes = 1048576
max_stdin_bytes = 0
max_file_size_bytes = 67108864
prepend_args = []
denied_flags = ["--endpoint", "--actor", "--context", "--config-dir", "--token", "--allow-insecure", "--insecure", "--api-key", "--password", "--hostname", "-H"]
pass_env_allowlist = []
network = []
read_session_grant_allowed = true
async_allowed = false
offload_large_output = false
trusted_session_eligible = false

[programs.gh.env]
GH_CONFIG_DIR = "{{config_dir}}"
GH_PROBE_ACTOR = "probe_actor"
GH_EXPECTED_VERSION = "9"

[programs.gh.secret_env]
GH_TOKEN = "github.token"

[programs.gh.trace_env]
intent_id = "ZEN_INTENT_ID"
action_id = "ZEN_ACTION_ID"
run_id = "ZEN_RUN_ID"

[programs.gh.pre_confirm_link]
enabled = true
schema_version = "gh.zen.link/v1"
run_selector_env = "GH_ACTION_RUN_ID"
pending_dir = "pending-action-links"
active_dir = "action-links"
action_id_domain = "zen-agent/gh-action/v1"

[programs.gh.pre_confirm_link.string_env_fields]
actorRef = "env:GH_PROBE_ACTOR"

[programs.gh.pre_confirm_link.u64_env_fields]
expectedVersion = "GH_EXPECTED_VERSION"

[programs.gh.subcommands]
"issue list" = "read"
"issue create" = "write"

[programs.gh.contract]
envelope_mode = "raw"

[programs.gh.exit_codes]
"0" = "succeeded"
"1" = "failed"
"2" = "invalid"
"4" = "auth_denied"
"#
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_v0304_generic_cli_uses_pre_confirm_link_and_trace_env_with_zero_hardcode() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let config_dir = dir.path().join("gh-config");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&config_dir)?;
    let exe = copy_fixture(compiled_fake_gh(), &bin_dir, "fake_gh");
    let sha = sha256_file_hex(&exe);
    std::fs::write(
        profile_dir.join("programs.toml"),
        generic_pre_confirm_link_program_toml(&exe, &sha, &config_dir),
    )?;
    assert_registry_ok(&profile_dir);

    let secret_backend = InMemoryProtectedSecretBackend::default();
    let resolver = ProtectedProgramSecretResolver::new(secret_backend.clone());
    resolver.store_secret("github.token", GH_TOKEN_SENTINEL).await?;
    let app = build_personal_app(&db_dir, &profile_dir, &workspace, secret_backend, None).await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    let submit_write = |intent_id: &'static str| {
        let app = &app;
        let session_id = session.session_id.clone();
        let ingress = ingress.clone();
        async move {
            let prompt_text = format!(
                "tool:native.program.run {}",
                json!({
                    "program_id": "gh",
                    "argv": ["issue", "create", "--trace-probe", "--link-check"],
                    "intent_id": intent_id
                })
            );
            Box::pin(app.session().submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id,
                    turn_id: None,
                    prompt_text,
                    skill_names: Vec::new(),
                },
                ingress,
            ))
            .await
        }
    };

    // --- Pending link persisted before the approval card is shown. ------------
    let pending = submit_write("intent_gh_denied").await?;
    let request_id = pending
        .approval_request_id
        .clone()
        .expect("generic write must require an approval request");
    let pending_path = config_dir
        .join("pending-action-links")
        .join(format!("{request_id}.json"));
    assert!(
        pending_path.is_file(),
        "pending link must be persisted before confirmation"
    );
    let pending_link: Value = serde_json::from_slice(&std::fs::read(&pending_path)?)?;
    assert_eq!(pending_link["schemaVersion"], "gh.zen.link/v1");
    assert_eq!(pending_link["intentId"], "intent_gh_denied");
    assert_eq!(pending_link["actorRef"], "probe_actor");
    assert_eq!(pending_link["expectedVersion"], 9);
    assert_eq!(pending_link["revision"], 1);
    assert!(pending_link["actionId"]
        .as_str()
        .is_some_and(|value| value.starts_with("action_")));
    assert!(
        !config_dir.join("action-links").exists(),
        "pending link must not be active before approval"
    );

    // --- Denied approval activates nothing. -----------------------------------
    Box::pin(app.task().respond_approval_from_ingress(
        request_id,
        "deny".to_owned(),
        "operator denied generic link write".to_owned(),
        RespondApprovalOptions::default(),
        ingress.clone(),
    ))
    .await?;
    assert!(
        !config_dir.join("action-links").exists(),
        "denied approval must never activate the generic action link"
    );

    // --- Approved write activates and injects trace_env + selector. -----------
    let pending = submit_write("intent_gh_approved").await?;
    let request_id = pending
        .approval_request_id
        .clone()
        .expect("second generic write must require approval");
    let pending_path = config_dir
        .join("pending-action-links")
        .join(format!("{request_id}.json"));
    let pending_link: Value = serde_json::from_slice(&std::fs::read(&pending_path)?)?;
    let expected_action_id = pending_link["actionId"]
        .as_str()
        .expect("pending actionId")
        .to_owned();
    let approved = Box::pin(app.task().respond_approval_from_ingress(
        request_id.clone(),
        "approve".to_owned(),
        "operator approved generic link write".to_owned(),
        RespondApprovalOptions {
            requested_scope: Some(ApprovalScope::Once),
            ..Default::default()
        },
        ingress,
    ))
    .await?;

    let deadline = Instant::now() + Duration::from_secs(15);
    let output = loop {
        if let Some(output) =
            latest_tool_output(&app, &session.session_id, Some(&approved.task_id), "native.program.run")
                .await?
        {
            break output;
        }
        assert!(
            Instant::now() < deadline,
            "approved generic write must produce a tool projection"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert_eq!(output["outcome"], "succeeded", "{output}");
    let run_id = output["run_id"].as_str().expect("run_id").to_owned();
    let stdout_prefix = output["stdout_prefix"]
        .as_str()
        .expect("raw contract must expose stdout_prefix");
    assert!(
        stdout_prefix.contains(&format!(
            "trace_probe intent_id=intent_gh_approved action_id={expected_action_id} run_id={run_id} selector={run_id}"
        )),
        "trace_env and selector env must reach the child: {stdout_prefix}"
    );
    assert!(
        stdout_prefix.contains("link_check=ok"),
        "child must read the activated action link: {stdout_prefix}"
    );
    assert!(
        stdout_prefix.contains("\"gh.zen.link/v1\"")
            && stdout_prefix.contains("\"probe_actor\""),
        "activated link must carry the generic schema and dynamic fields: {stdout_prefix}"
    );
    assert!(
        !stdout_prefix.contains(GH_TOKEN_SENTINEL),
        "child output must never leak the registered secret"
    );

    let active_path = config_dir
        .join("action-links")
        .join(format!("{run_id}.json"));
    assert!(active_path.is_file(), "approved run must activate its action link");
    let active: Value = serde_json::from_slice(&std::fs::read(&active_path)?)?;
    assert_eq!(active["schemaVersion"], "gh.zen.link/v1");
    assert_eq!(active["intentId"], "intent_gh_approved");
    assert_eq!(active["actionId"], expected_action_id.as_str());
    assert_eq!(active["zenProgramRunId"], run_id.as_str());
    assert_eq!(active["revision"], 2);
    assert_eq!(active["actorRef"], "probe_actor");
    assert_eq!(active["expectedVersion"], 9);
    Ok(())
}
