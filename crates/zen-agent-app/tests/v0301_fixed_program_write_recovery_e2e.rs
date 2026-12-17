use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use uuid::Uuid;
use zen_agent_adapters::{
    load_program_registry_from_toml, refresh_program_digest_in_toml,
    validate_program_against_schema, InMemoryProtectedSecretBackend, ProgramRegistryLimits,
    ProtectedProgramSecretResolver, SqliteRuntimeStateStore, StubChatModel,
};
use zen_agent_app::{
    RespondApprovalOptions, RuntimeBuilder, SandboxRuntimeBootstrapConfig, SubmitPromptInput,
    SubmitPromptResult, TrustedIngressContext, ZenAgentApp,
};
use zen_agent_core::{ApprovalProfileConfig, SandboxProfileConfig};
use zen_agent_domain::{
    ApprovalScope, ApprovalTtlPolicy, ProgramOutcome, ProgramRunState, ProgramSubcommandClass,
    ToolCallCompletedPayload,
};
use zen_agent_ports::ProgramRunListFilter;

const PROGRESS_SENTINEL: &str = "SENTINEL_V0301_PROGRESS_NEVER_LEAK";
const IDEM_KEY_SENTINEL: &str = "idem-key-secret-v0301-9876543210";

fn toml_str(raw: &str) -> String {
    serde_json::to_string(raw).expect("valid UTF-8 string for TOML literal")
}

fn sha256_file_hex(path: &Path) -> String {
    let bytes = std::fs::read(path).expect("read binary for sha256");
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn compiled_fake_anim_template() -> &'static PathBuf {
    static TEMPLATE: OnceLock<PathBuf> = OnceLock::new();
    TEMPLATE.get_or_init(|| {
        let dir = Box::leak(Box::new(
            tempfile::tempdir().expect("tempdir for v0301 fake_anim"),
        ));
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("fake_anim.rs");
        let bin_name = if cfg!(windows) {
            "fake_anim_v0301_template.exe"
        } else {
            "fake_anim_v0301_template"
        };
        let out = dir.path().join(bin_name);
        let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
        let status = std::process::Command::new(rustc)
            .arg("-O")
            .arg(&src)
            .arg("-o")
            .arg(&out)
            .status()
            .expect("invoke rustc for fake_anim.rs");
        assert!(status.success(), "rustc failed compiling fake_anim.rs");
        out
    })
}

fn copy_fake_anim(dest_dir: &Path, name: &str) -> PathBuf {
    let filename = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    let target = dest_dir.join(filename);
    std::fs::copy(compiled_fake_anim_template(), &target).expect("copy compiled fake_anim");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&target).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&target, perms).unwrap();
    }
    target
}

fn exit_codes_toml(section: &str) -> String {
    format!(
        r#"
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
"#
    )
}

fn write_recovery_program_toml(
    section: &str,
    display_name: &str,
    exe_path: &Path,
    sha256: &str,
    timeout_secs: u64,
    supports_idempotency_key: bool,
    with_secret: bool,
) -> String {
    let exe_lit = toml_str(&exe_path.to_string_lossy());
    let secret_block = if with_secret {
        format!(
            r#"
[programs.{section}.secret_env]
ANIMATION_CLI_TOKEN = "animation.token"
"#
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
max_output_bytes = 262144
max_stdin_bytes = 65536
max_file_size_bytes = 33554432
prepend_args = ["--json"]
denied_flags = ["--endpoint", "--actor", "--context", "--config-dir", "--token", "--allow-insecure", "--insecure", "--api-key", "--password"]
pass_env_allowlist = ["HTTPS_PROXY"]
network = []
read_session_grant_allowed = true
supports_idempotency_key = {supports_idempotency_key}
reconcile_subcommand = "pipeline reconcile"
recovery_subcommands = ["pipeline resume"]
link_schema_version = "animation.zen.link/v1"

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
{exit_codes}
"#,
        display_lit = toml_str(display_name),
        exit_codes = exit_codes_toml(section),
    )
}

fn write_action_link_program_toml(
    section: &str,
    display_name: &str,
    exe_path: &Path,
    sha256: &str,
    config_dir: &Path,
    project: &str,
    actor: &str,
) -> String {
    let exe_lit = toml_str(&exe_path.to_string_lossy());
    let config_lit = toml_str(&config_dir.to_string_lossy());
    let project_lit = toml_str(project);
    let actor_lit = toml_str(actor);
    format!(
        r#"
[programs.{section}]
display_name = {display_lit}
executable = {exe_lit}
executable_sha256 = "{sha256}"
cwd_relative = "."
allowed_origins = ["local_interactive", "acp"]
config_dir = {config_lit}
timeout_secs = 30
max_output_bytes = 262144
max_stdin_bytes = 65536
max_file_size_bytes = 33554432
prepend_args = ["--json"]
denied_flags = ["--endpoint", "--actor", "--context", "--config-dir", "--token", "--allow-insecure", "--insecure", "--api-key", "--password"]
pass_env_allowlist = []
network = []
read_session_grant_allowed = true
supports_idempotency_key = true
reconcile_subcommand = "pipeline reconcile"
recovery_subcommands = ["pipeline resume", "pipeline recover"]
link_schema_version = "animation.zen.link/v1"

[programs.{section}.env]
ANIMATION_CLI_CONFIG_DIR = "{{config_dir}}"
ANIMATION_CLI_PROJECT = {project_lit}
ANIMATION_CLI_ACTOR_ID = {actor_lit}
ANIMATION_ACTION_EXPECTED_VERSION = "7"
ANIMATION_ACTION_EXECUTION_GENERATION = "3"

[programs.{section}.link_fields]
pipelineId = "/data/pipelineId"
localOperationId = "/data/localOperationId"

[programs.{section}.subcommands]
"doctor" = "read"
"pipeline status" = "read"
"pipeline reconcile" = "read"
"shot generate" = "write"
"pipeline resume" = "write"
"pipeline recover" = "write"

[programs.{section}.contract]
envelope_mode = "json_envelope"
schema_version_pointer = "/schemaVersion"
expected_schema_prefix = "animation.cli."
status_pointer = "/status"
data_pointer = "/data"
blocker_pointer = "/firstBlocker"
error_pointer = "/error"
next_actions_pointer = "/nextActions"
{exit_codes}
"#,
        display_lit = toml_str(display_name),
        exit_codes = exit_codes_toml(section),
    )
}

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
) -> Result<ZenAgentApp> {
    std::fs::create_dir_all(profile_dir)?;
    std::fs::create_dir_all(workspace_root)?;
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(db_path, ttl).await?;
    let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let resolver = Arc::new(ProtectedProgramSecretResolver::new(secret_backend));

    let builder = RuntimeBuilder::sqlite_defaults()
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
    Box::pin(builder.build_with_chat_model(StubChatModel)).await
}

async fn run_program(
    app: &ZenAgentApp,
    session_id: &str,
    ingress: TrustedIngressContext,
    payload: Value,
    approve_scope: Option<ApprovalScope>,
) -> Result<(Option<SubmitPromptResult>, Option<String>, Option<Value>, String)> {
    let prompt = format!("tool:native.program.run {payload}");
    let res = Box::pin(app.session().submit_prompt_from_ingress(
        SubmitPromptInput {
            session_id: session_id.to_owned(),
            turn_id: None,
            prompt_text: prompt,
            skill_names: vec![],
        },
        ingress.clone(),
    ))
    .await;

    let submitted = match res {
        Ok(s) => s,
        Err(err) => {
            let events = app
                .session()
                .list_runtime_events_after(session_id.to_owned(), 0)
                .await?;
            let completed = events.into_iter().rev().find(|event| {
                event.event_kind == "ToolCallCompleted"
                    && serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json)
                        .is_ok_and(|p| p.tool_name.starts_with("native.program.run"))
            });
            let tool_output = completed.and_then(|event| {
                let payload: ToolCallCompletedPayload =
                    serde_json::from_str(&event.payload_json).ok()?;
                serde_json::from_str::<Value>(&payload.output_json).ok()
            });
            return Ok((None, None, tool_output, err.to_string()));
        }
    };

    let task_id = if let Some(req_id) = submitted.approval_request_id.clone() {
        let scope = approve_scope.unwrap_or_else(|| {
            panic!("unexpected approval prompt for {payload}");
        });
        let approved = Box::pin(app.task().respond_approval_from_ingress(
            req_id,
            "approve".to_owned(),
            "v0301 e2e approve".to_owned(),
            RespondApprovalOptions {
                requested_scope: Some(scope),
                ..Default::default()
            },
            ingress,
        ))
        .await?;
        approved.task_id
    } else {
        submitted.task_id.clone()
    };

    let tool_output = latest_program_output_for_task(app, session_id, &task_id).await?;
    Ok((Some(submitted), Some(task_id), tool_output, String::new()))
}

async fn latest_program_output_for_task(
    app: &ZenAgentApp,
    session_id: &str,
    task_id: &str,
) -> Result<Option<Value>> {
    let events = app
        .session()
        .list_runtime_events_after(session_id.to_owned(), 0)
        .await?;
    let completed = events.into_iter().rev().find(|event| {
        event.event_kind == "ToolCallCompleted"
            && serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json)
                .is_ok_and(|p| p.task_id == task_id && p.tool_name.starts_with("native.program.run"))
    });
    Ok(completed.and_then(|event| {
        let payload: ToolCallCompletedPayload = serde_json::from_str(&event.payload_json).ok()?;
        serde_json::from_str::<Value>(&payload.output_json).ok()
    }))
}

fn read_paid_submit_count(workspace: &Path) -> u64 {
    let path = workspace.join(".fake-anim-state.json");
    let Ok(raw) = std::fs::read_to_string(path) else {
        return 0;
    };
    serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| v.get("paid_submit_count").and_then(Value::as_u64))
        .unwrap_or(0)
}

async fn wait_for_file(path: &Path, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    while tokio::time::Instant::now() < deadline {
        if path.is_file() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

#[cfg(windows)]
fn host_has_console() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleProcessList(lpdw_process_list: *mut u32, dw_process_count: u32) -> u32;
    }
    let mut process_ids = [0u32; 2];
    unsafe { GetConsoleProcessList(process_ids.as_mut_ptr(), process_ids.len() as u32) > 0 }
}

#[cfg(not(windows))]
fn host_has_console() -> bool {
    true
}

#[tokio::test]
async fn e2e_write_requires_once_approval_even_with_read_session_grant_and_zero_writes_on_deny(
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fake_anim(&bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    std::fs::write(
        profile_dir.join("programs.toml"),
        write_recovery_program_toml("anim", "Fake Anim", &exe, &sha, 30, false, false),
    )?;

    let app = build_personal_app(
        &dir.path().join("db"),
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    // 1. Grant reusable Session scope for read subcommands.
    let (_, _, read_out, err) = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["pipeline", "status"]}),
        Some(ApprovalScope::Session),
    )
    .await?;
    assert!(err.is_empty(), "{err}");
    assert_eq!(read_out.unwrap()["outcome"], "succeeded");

    for (field, value) in [
        ("action_id", json!("action_from_model")),
        ("actionId", json!("action_from_model")),
        ("execution_generation", json!(4)),
        ("recovery_of", json!("run_from_model")),
        ("recoveryOf", json!("run_from_model")),
    ] {
        let mut payload = json!({"program_id": "anim", "argv": ["shot", "generate"]});
        payload[field] = value;
        let (_, _, secret_out, secret_err) =
            run_program(&app, &session.session_id, ingress.clone(), payload, None).await?;
        let text = format!("{secret_out:?} {secret_err}");
        assert!(
            text.contains("program.input_invalid"),
            "model-supplied {field} must be rejected, got: {text}"
        );
        assert_eq!(read_paid_submit_count(&workspace), 0);
    }
    let (_, _, model_key_out, model_key_err) = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({
            "program_id": "anim",
            "argv": ["shot", "generate"],
            "idempotency_key": IDEM_KEY_SENTINEL
        }),
        None,
    )
    .await?;
    let model_key_text = format!("{model_key_out:?} {model_key_err}");
    assert!(
        model_key_text.contains("program.idempotency_unsupported"),
        "model-supplied idempotency key must be rejected, got: {model_key_text}"
    );
    assert_eq!(read_paid_submit_count(&workspace), 0);

    // 2. Write still demands Once-only approval despite Session read grant.
    let pending = Box::pin(app.session().submit_prompt_from_ingress(
        SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: None,
            prompt_text: format!(
                "tool:native.program.run {}",
                json!({"program_id": "anim", "argv": ["shot", "generate"]})
            ),
            skill_names: vec![],
        },
        ingress.clone(),
    ))
    .await?;
    let req_id = pending
        .approval_request_id
        .expect("write must require approval even with Session read grant");
    let req = app
        .task()
        .get_approval_request(req_id.clone())
        .await?
        .expect("approval snapshot");
    let protocol = req.sandbox_approval.expect("sandbox approval protocol");
    assert_eq!(
        protocol.legal_scopes,
        std::collections::BTreeSet::from([ApprovalScope::Once])
    );
    assert_eq!(
        protocol.execution_summary.safe_action,
        "native.program.run:anim:write"
    );
    let arg_shape: Value = serde_json::from_str(&protocol.execution_summary.argument_shape_json)?;
    assert_eq!(arg_shape["classification"], "write");
    assert!(arg_shape["intent_id"].as_str().is_some());

    // 3. Deny -> zero side effects and zero STARTED ledger rows.
    let _denied = Box::pin(app.task().respond_approval_from_ingress(
        req_id,
        "deny".to_owned(),
        "operator denied paid write".to_owned(),
        RespondApprovalOptions::default(),
        ingress.clone(),
    ))
    .await?;
    assert_eq!(read_paid_submit_count(&workspace), 0);
    let runs_after_deny = app
        .list_program_runs(ProgramRunListFilter {
            session_id: Some(session.session_id.clone()),
            program_id: Some("anim".to_owned()),
            limit: 20,
            ..ProgramRunListFilter::default()
        })
        .await?;
    let write_runs_after_deny: Vec<_> = runs_after_deny
        .iter()
        .filter(|r| r.classification == ProgramSubcommandClass::Write)
        .collect();
    assert!(
        write_runs_after_deny.is_empty(),
        "denied write must leave zero write program_runs rows, got {write_runs_after_deny:?}"
    );

    // 4. Approve Once -> side effect increments once and ledger records FINISHED/succeeded.
    let (_, _, write_out, err) = run_program(
        &app,
        &session.session_id,
        ingress,
        json!({"program_id": "anim", "argv": ["shot", "generate"]}),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(err.is_empty(), "{err}");
    let out = write_out.expect("approved write output");
    assert_eq!(out["outcome"], "succeeded");
    assert_eq!(read_paid_submit_count(&workspace), 1);
    let runs_after_ok = app
        .list_program_runs(ProgramRunListFilter {
            session_id: Some(session.session_id),
            program_id: Some("anim".to_owned()),
            limit: 20,
            ..ProgramRunListFilter::default()
        })
        .await?;
    let write_runs_after_ok: Vec<_> = runs_after_ok
        .into_iter()
        .filter(|r| r.classification == ProgramSubcommandClass::Write)
        .collect();
    assert_eq!(write_runs_after_ok.len(), 1);
    assert_eq!(write_runs_after_ok[0].state, ProgramRunState::Finished);
    assert_eq!(write_runs_after_ok[0].outcome, Some(ProgramOutcome::Succeeded));
    assert_eq!(
        write_runs_after_ok[0].classification,
        ProgramSubcommandClass::Write
    );
    Ok(())
}

#[tokio::test]
async fn e2e_action_link_persisted_before_confirmation_and_activated_only_after_approval(
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let config_dir = dir.path().join("trusted-config");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&config_dir)?;
    std::fs::write(
        config_dir.join("contexts.json"),
        serde_json::to_vec(&json!({
            "active": "studio_local",
            "contexts": {
                "studio_local": {
                    "id": "studio_local",
                    "name": "studio_local",
                    "endpoint": "http://127.0.0.1:8010",
                    "actorRef": "ANIMATION_CLI_ACTOR_ID",
                    "tokenRef": null,
                    "webBaseUrl": null
                }
            }
        }))?,
    )?;
    let exe = copy_fake_anim(&bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    std::fs::write(
        profile_dir.join("programs.toml"),
        write_action_link_program_toml(
            "anim",
            "Fake Anim",
            &exe,
            &sha,
            &config_dir,
            "project_m3",
            "actor_m3",
        ),
    )?;

    let app = build_personal_app(
        &dir.path().join("db"),
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();
    let active_path = config_dir.join("action-links");

    let pending = Box::pin(app.session().submit_prompt_from_ingress(
        SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: None,
            prompt_text: format!(
                "tool:native.program.run {}",
                json!({
                    "program_id": "anim",
                    "argv": ["shot", "generate"],
                    "intent_id": "intent_m3"
                })
            ),
            skill_names: vec![],
        },
        ingress.clone(),
    ))
    .await?;
    let request_id = pending
        .approval_request_id
        .expect("controlled write must require approval");
    let pending_path = config_dir
        .join("pending-action-links")
        .join(format!("{request_id}.json"));
    assert!(
        pending_path.is_file(),
        "pending action link must be persisted before the confirmation is shown"
    );
    let link: Value = serde_json::from_slice(&std::fs::read(&pending_path)?)?;
    assert_eq!(link["schemaVersion"], "animation.zen.link/v1");
    assert_eq!(link["intentId"], "intent_m3");
    let pending_action_id = link["actionId"].as_str().expect("actionId").to_owned();
    assert!(pending_action_id.starts_with("action_"));
    let session_id_string = session.session_id.to_string();
    assert_eq!(link["zenSessionId"].as_str(), Some(session_id_string.as_str()));
    assert_eq!(
        link["workspaceRef"],
        std::fs::canonicalize(&workspace)?.to_string_lossy().as_ref()
    );
    assert_eq!(link["contextId"], "studio_local");
    assert_eq!(link["actorRef"], "actor_m3");
    assert_eq!(link["projectId"], "project_m3");
    assert_eq!(link["expectedVersion"], 7);
    assert_eq!(link["executionGeneration"], 3);
    assert_eq!(link["authorizationRef"].as_str(), Some(request_id.as_str()));
    assert_eq!(link["revision"], 1);
    assert!(link.get("recoveryOf").is_none());
    assert!(
        !active_path.exists(),
        "approval must be granted before the link is active"
    );

    let _denied = Box::pin(app.task().respond_approval_from_ingress(
        request_id,
        "deny".to_owned(),
        "operator denied controlled write".to_owned(),
        RespondApprovalOptions::default(),
        ingress.clone(),
    ))
    .await?;
    assert_eq!(read_paid_submit_count(&workspace), 0);
    assert!(
        !active_path.exists(),
        "denied approval must never activate the action link"
    );

    let pending = Box::pin(app.session().submit_prompt_from_ingress(
        SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: None,
            prompt_text: format!(
                "tool:native.program.run {}",
                json!({
                    "program_id": "anim",
                    "argv": ["shot", "generate"],
                    "intent_id": "intent_m3_approved"
                })
            ),
            skill_names: vec![],
        },
        ingress.clone(),
    ))
    .await?;
    let approved_request_id = pending
        .approval_request_id
        .expect("approved controlled write needs approval");
    let approved_pending_path = config_dir
        .join("pending-action-links")
        .join(format!("{approved_request_id}.json"));
    let approved_pending: Value =
        serde_json::from_slice(&std::fs::read(&approved_pending_path)?)?;
    let approved_action_id = approved_pending["actionId"]
        .as_str()
        .expect("approved actionId")
        .to_owned();
    assert!(!active_path.exists());

    Box::pin(app.task().respond_approval_from_ingress(
        approved_request_id.clone(),
        "approve".to_owned(),
        "operator approved controlled write".to_owned(),
        RespondApprovalOptions {
            requested_scope: Some(ApprovalScope::Once),
            ..Default::default()
        },
        ingress.clone(),
    ))
    .await?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while read_paid_submit_count(&workspace) == 0 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(read_paid_submit_count(&workspace), 1);
    assert!(!config_dir.join("action-link.json").exists());
    let active_path = std::fs::read_dir(active_path)?.next().unwrap()?.path();
    assert!(
        active_path.is_file(),
        "approved continuation must activate the injected action link"
    );
    let active: Value = serde_json::from_slice(&std::fs::read(&active_path)?)?;
    assert_eq!(active["schemaVersion"], "animation.zen.link/v1");
    assert_eq!(active["actionId"], approved_action_id.as_str());
    assert_eq!(active["intentId"], "intent_m3_approved");
    assert_eq!(
        active["authorizationRef"].as_str(),
        Some(approved_request_id.as_str())
    );
    assert_eq!(active["revision"], 2);
    assert!(active["zenProgramRunId"]
        .as_str()
        .is_some_and(|run_id| run_id.starts_with("run_")));

    let (_, _, denied_key_out, denied_key_err) = run_program(
        &app,
        &session.session_id,
        ingress,
        json!({
            "program_id": "anim",
            "argv": ["shot", "generate"],
            "intent_id": "intent_m3_model_key",
            "idempotency_key": "model-key-never-accepted"
        }),
        None,
    )
    .await?;
    let denied_key_text = format!("{denied_key_out:?} {denied_key_err}");
    assert!(
        denied_key_text.contains("program.idempotency_key_denied"),
        "controlled link must reject model idempotency keys, got: {denied_key_text}"
    );
    assert_eq!(read_paid_submit_count(&workspace), 1);
    Ok(())
}

#[tokio::test]
async fn e2e_read_polling_10x_no_repeat_reason_vs_write_requires_repeat_reason_and_write_mutex(
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fake_anim(&bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    std::fs::write(
        profile_dir.join("programs.toml"),
        write_recovery_program_toml("anim", "Fake Anim", &exe, &sha, 30, false, false),
    )?;

    let app = build_personal_app(
        &dir.path().join("db"),
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    // 1. Poll read command 10 consecutive times with identical argv & no repeat_reason.
    for idx in 0..10 {
        let approve = if idx == 0 {
            Some(ApprovalScope::Session)
        } else {
            None
        };
        let (submitted, _, out, err) = run_program(
            &app,
            &session.session_id,
            ingress.clone(),
            json!({"program_id": "anim", "argv": ["pipeline", "status"]}),
            approve,
        )
        .await?;
        assert!(err.is_empty(), "poll #{idx} failed: {err}");
        if idx > 0 {
            assert!(submitted.unwrap().approval_request_id.is_none());
        }
        assert_eq!(out.unwrap()["outcome"], "succeeded");
    }

    // 2. First write succeeds; duplicate identical write without repeat_reason is blocked.
    let (_, _, first_write, err) = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["shot", "generate"]}),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(err.is_empty(), "{err}");
    assert_eq!(first_write.unwrap()["outcome"], "succeeded");
    assert_eq!(read_paid_submit_count(&workspace), 1);

    let (_, _, dup_out, dup_err) = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["shot", "generate"]}),
        Some(ApprovalScope::Once),
    )
    .await?;
    let dup_text = format!("{dup_out:?} {dup_err}");
    assert!(
        dup_text.contains("program.repeat_reason_required"),
        "expected repeat_reason_required, got: {dup_text}"
    );
    assert_eq!(read_paid_submit_count(&workspace), 1);

    // 3. Passing repeat_reason allows the repeated write.
    let (_, _, repeat_write, err) = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({
            "program_id": "anim",
            "argv": ["shot", "generate"],
            "repeat_reason": "re-render after lighting tweak"
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(err.is_empty(), "{err}");
    assert_eq!(repeat_write.unwrap()["outcome"], "succeeded");
    assert_eq!(read_paid_submit_count(&workspace), 2);

    // 4. Write mutex (`program.write_in_flight`) blocks an overlapping write in
    //    the same `(workspace, session, program)` scope while allowing read polling
    //    with `write_in_flight = true`, then unblocks once the guard is released.
    let session_rec = app
        .session()
        .get_session(session.session_id.clone())
        .await?
        .expect("session snapshot");
    let lock_guard = app.hold_program_write_lock_for_test(
        &session_rec.workspace_id,
        &session.session_id,
        "anim",
    )?;
    let (_, _, inflight_out, inflight_err) = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({
            "program_id": "anim",
            "argv": ["shot", "generate"],
            "repeat_reason": "blocked while in flight"
        }),
        None,
    )
    .await?;
    let inflight_text = format!("{inflight_out:?} {inflight_err}");
    assert!(
        inflight_text.contains("program.write_in_flight"),
        "expected program.write_in_flight, got: {inflight_text}"
    );
    assert_eq!(read_paid_submit_count(&workspace), 2);

    let (_, _, read_during_write, err) = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["pipeline", "status"]}),
        None,
    )
    .await?;
    assert!(err.is_empty(), "{err}");
    assert_eq!(read_during_write.unwrap()["write_in_flight"], true);

    drop(lock_guard);
    let (_, _, after_release, err) = run_program(
        &app,
        &session.session_id,
        ingress,
        json!({
            "program_id": "anim",
            "argv": ["shot", "generate"],
            "repeat_reason": "after write mutex release"
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(err.is_empty(), "{err}");
    let after_release = after_release.expect("released write output");
    assert_eq!(after_release["outcome"], "succeeded");
    assert_eq!(after_release["write_in_flight"], false);
    assert_eq!(read_paid_submit_count(&workspace), 3);

    Ok(())
}

#[tokio::test]
async fn e2e_crash_restart_started_becomes_unknown_blocks_new_write_reconciles_and_resumes_zero_duplicate_pay(
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fake_anim(&bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    std::fs::write(
        profile_dir.join("programs.toml"),
        write_recovery_program_toml("anim", "Fake Anim", &exe, &sha, 30, false, false),
    )?;

    let app1 = build_personal_app(
        &db_dir,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let session = app1.session().start_session().await?;
    let session_rec = app1
        .session()
        .get_session(session.session_id.clone())
        .await?
        .expect("started session");
    let registry = load_program_registry_from_toml(
        &profile_dir.join("programs.toml"),
        ProgramRegistryLimits::default(),
    )?;

    // Simulate an in-flight paid write where the host crashed right after committing STARTED
    // and spawning the child (paid_submit_count == 1 persisted by the child).
    std::fs::write(
        workspace.join(".fake-anim-state.json"),
        json!({
            "paid_submit_count": 1,
            "pipelineId": "pipe_v0301",
            "localOperationId": "op_v0301",
            "idempotency_key_provided": false
        })
        .to_string(),
    )?;
    let prior_run_id = "run_crashed_prior_31";
    let prior_intent_id = "intent_crash_31";
    let sqlite_file = db_dir.join("runtime-v0200.sqlite3");
    let mut raw_conn = SqliteConnection::connect_with(
        &SqliteConnectOptions::new().filename(&sqlite_file),
    )
    .await?;
    sqlx::query(
        "INSERT INTO program_runs_v1 (\
            run_id, workspace_id, session_id, task_id, program_id, registry_digest, \
            subcommand, classification, argv_json, argv_digest, intent_id, recovery_of, \
            state, outcome, exit_code, elapsed_ms, link_json, started_at, finished_at\
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, 'STARTED', NULL, NULL, NULL, NULL, ?, NULL)",
    )
    .bind(prior_run_id)
    .bind(&session_rec.workspace_id)
    .bind(&session.session_id)
    .bind("task-crashed-31")
    .bind("anim")
    .bind(registry.registry_digest.as_str())
    .bind("shot generate")
    .bind("write")
    .bind("[\"anim\",\"--json\",\"shot\",\"generate\"]")
    .bind(zen_agent_domain::canonical_argv_digest(&["shot".to_owned(), "generate".to_owned()]).as_str())
    .bind(prior_intent_id)
    .bind("2026-12-14T00:00:00Z")
    .execute(&mut raw_conn)
    .await?;
    drop(raw_conn);
    drop(app1);

    // Restart app2 on the same fenced DB -> orphaned STARTED must become FINISHED/outcome_unknown.
    let app2 = build_personal_app(
        &db_dir,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let runs_after_restart = app2
        .list_program_runs(ProgramRunListFilter {
            workspace_id: Some(session_rec.workspace_id.clone()),
            session_id: Some(session.session_id.clone()),
            program_id: Some("anim".to_owned()),
            limit: 20,
            ..ProgramRunListFilter::default()
        })
        .await?;
    let prior = runs_after_restart
        .iter()
        .find(|run| run.run_id == prior_run_id)
        .expect("prior run retained in ledger");
    assert_eq!(prior.state, ProgramRunState::Finished);
    assert_eq!(prior.outcome, Some(ProgramOutcome::OutcomeUnknown));
    let prior_link: serde_json::Value = serde_json::from_str(
        prior
            .link_json
            .as_deref()
            .expect("startup reconciliation must backfill link_json with nextRead"),
    )?;
    assert_eq!(prior_link["lastObservation"], "outcome_unknown");
    assert_eq!(prior_link["nextRead"], "pipeline reconcile");
    assert_eq!(prior_link["intentId"], prior_intent_id);
    assert!(prior_link.get("lastRecoveryRunId").is_none());

    let events_after_restart = app2
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?;
    assert!(
        events_after_restart.iter().any(|ev| {
            ev.event_kind == "program.run.unknown" && ev.payload_json.contains(prior_run_id)
        }),
        "startup reconciliation must emit program.run.unknown"
    );

    let ingress = local_ingress();
    // 1. Direct new write is blocked by program.reconcile_required.
    let (_, _, blocked_out, blocked_err) = run_program(
        &app2,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["shot", "generate"]}),
        None,
    )
    .await?;
    let blocked_text = format!("{blocked_out:?} {blocked_err}");
    assert!(
        blocked_text.contains("program.reconcile_required"),
        "expected reconcile_required, got: {blocked_text}"
    );
    assert_eq!(read_paid_submit_count(&workspace), 1);

    // 2. Recovery write without prior intent_id (or wrong intent_id) is blocked by program.intent_required.
    for payload in [
        json!({"program_id": "anim", "argv": ["pipeline", "resume"]}),
        json!({"program_id": "anim", "argv": ["pipeline", "resume"], "intent_id": "intent_wrong"}),
    ] {
        let (_, _, intent_out, intent_err) =
            run_program(&app2, &session.session_id, ingress.clone(), payload, None).await?;
        let text = format!("{intent_out:?} {intent_err}");
        assert!(
            text.contains("program.intent_required"),
            "expected intent_required, got: {text}"
        );
    }
    assert_eq!(read_paid_submit_count(&workspace), 1);

    // 3. Run read-only `pipeline reconcile` -> server binds recovery_of, backfills link_json, and unblocks.
    let (_, _, rec_out, rec_err) = run_program(
        &app2,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["pipeline", "reconcile"]}),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(rec_err.is_empty(), "{rec_err}");
    let rec_out = rec_out.expect("reconcile output");
    assert_eq!(rec_out["outcome"], "succeeded");
    assert_eq!(rec_out["recovery_of"], prior_run_id);
    assert_eq!(rec_out["intent_id"], prior_intent_id);
    assert_eq!(read_paid_submit_count(&workspace), 1);

    let runs_after_reconcile = app2
        .list_program_runs(ProgramRunListFilter {
            session_id: Some(session.session_id.clone()),
            program_id: Some("anim".to_owned()),
            limit: 20,
            ..ProgramRunListFilter::default()
        })
        .await?;
    let reconcile_run_id = rec_out["run_id"].as_str().expect("reconcile run_id");
    let reconcile_rec = runs_after_reconcile
        .iter()
        .find(|r| r.run_id == reconcile_run_id)
        .expect("reconcile run record");
    assert_eq!(reconcile_rec.recovery_of.as_deref(), Some(prior_run_id));
    let updated_prior = runs_after_reconcile
        .iter()
        .find(|r| r.run_id == prior_run_id)
        .expect("updated prior run");
    let link_val: Value =
        serde_json::from_str(updated_prior.link_json.as_deref().expect("backfilled link_json"))?;
    assert_eq!(link_val["lastObservation"], "succeeded");
    assert_eq!(link_val["lastRecoveryRunId"], reconcile_run_id);

    // 4. Resume with original intent_id -> idempotent completion with ZERO duplicate paid writes.
    let (_, _, resume_out, resume_err) = run_program(
        &app2,
        &session.session_id,
        ingress,
        json!({
            "program_id": "anim",
            "argv": ["pipeline", "resume"],
            "intent_id": prior_intent_id
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(resume_err.is_empty(), "{resume_err}");
    let resume_out = resume_out.expect("resume output");
    assert_eq!(resume_out["outcome"], "succeeded");
    assert_eq!(resume_out["envelope"]["data"]["resumed"], true);
    assert_eq!(read_paid_submit_count(&workspace), 1);

    let events = app2
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?;
    assert!(events
        .iter()
        .any(|e| e.event_kind == "program.reconcile.required"));
    assert!(events.iter().any(|e| e.event_kind == "program.run.recovered"));

    // 5. Team edition denies list_program_runs explicitly with `program.team_edition_denied`.
    let team_db = dir.path().join("team.sqlite3");
    let team_url = format!("sqlite://{}", team_db.to_string_lossy().replace('\\', "/"));
    let team_policy_path = dir.path().join("team-risk-policy.toml");
    std::fs::write(
        &team_policy_path,
        "schema_revision = 1\n\n[risk]\nread_workspace = \"allow\"\nwrite_workspace = \"allow\"\nexecute_process = \"approve_session\"\nexternal_mutation = \"approve_once\"\nsensitive_shared = \"approve_maintainer\"\n",
    )?;
    let team_app = Box::pin(
        RuntimeBuilder::sqlite_defaults()
            .with_database_url(team_url)
            .with_workspace_root(dir.path().join("team-ws"))
            .with_team_enforced(true)
            .with_team_risk_policy_path(team_policy_path)
            .build(),
    )
    .await?;
    let team_err = team_app
        .list_program_runs(ProgramRunListFilter::default())
        .await
        .expect_err("team edition must deny list_program_runs")
        .to_string();
    assert!(
        team_err.contains("program.team_edition_denied"),
        "expected team_edition_denied, got: {team_err}"
    );
    Ok(())
}

#[tokio::test]
async fn e2e_write_timeout_becomes_outcome_unknown_and_idempotency_key_enforcement() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fake_anim(&bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    let toml_text = format!(
        "{}\n{}",
        write_recovery_program_toml("anim-short", "Short Timeout Anim", &exe, &sha, 1, false, false),
        write_recovery_program_toml("anim-idem", "Idempotent Anim", &exe, &sha, 30, true, false),
    );
    std::fs::write(profile_dir.join("programs.toml"), toml_text)?;

    let app = build_personal_app(
        &db_dir,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let ingress = local_ingress();

    // 1. Write timeout converts to outcome_unknown + next_read + blocks follow-up writes.
    let s1 = app.session().start_session().await?;
    let (_, _, timeout_out, timeout_err) = run_program(
        &app,
        &s1.session_id,
        ingress.clone(),
        json!({
            "program_id": "anim-short",
            "argv": ["shot", "generate", "--hang-ms", "5000"]
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(timeout_err.is_empty(), "{timeout_err}");
    let timeout_out = timeout_out.expect("timed-out write projection");
    assert_eq!(timeout_out["outcome"], "outcome_unknown");
    assert_eq!(timeout_out["timed_out"], true);
    assert_eq!(timeout_out["next_read"], "pipeline reconcile");

    let (_, _, blocked_out, blocked_err) = run_program(
        &app,
        &s1.session_id,
        ingress.clone(),
        json!({"program_id": "anim-short", "argv": ["shot", "generate"]}),
        None,
    )
    .await?;
    assert!(
        format!("{blocked_out:?} {blocked_err}").contains("program.reconcile_required"),
        "write timeout must block follow-up write until reconciled"
    );

    // 2. Idempotency key enforcement: rejected when unsupported, appended and redacted when supported.
    let s2 = app.session().start_session().await?;
    let (_, _, unsup_out, unsup_err) = run_program(
        &app,
        &s2.session_id,
        ingress.clone(),
        json!({
            "program_id": "anim-short",
            "argv": ["shot", "generate"],
            "idempotency_key": IDEM_KEY_SENTINEL
        }),
        None,
    )
    .await?;
    let unsup_text = format!("{unsup_out:?} {unsup_err}");
    assert!(
        unsup_text.contains("program.idempotency_unsupported"),
        "expected idempotency_unsupported, got: {unsup_text}"
    );

    let pending_idem = Box::pin(app.session().submit_prompt_from_ingress(
        SubmitPromptInput {
            session_id: s2.session_id.clone(),
            turn_id: None,
            prompt_text: format!(
                "tool:native.program.run {}",
                json!({
                    "program_id": "anim-idem",
                    "argv": ["shot", "generate"],
                    "idempotency_key": IDEM_KEY_SENTINEL
                })
            ),
            skill_names: vec![],
        },
        ingress.clone(),
    ))
    .await?;
    let req_id = pending_idem
        .approval_request_id
        .expect("idempotent write approval request");
    let snap = app
        .task()
        .get_approval_request(req_id.clone())
        .await?
        .expect("approval snapshot");
    let shape = &snap
        .sandbox_approval
        .expect("sandbox protocol")
        .execution_summary
        .argument_shape_json;
    assert!(!shape.contains(IDEM_KEY_SENTINEL));
    assert!(shape.contains("idem-k..."));

    let approved = Box::pin(app.task().respond_approval_from_ingress(
        req_id,
        "approve".to_owned(),
        "approve idempotent write".to_owned(),
        RespondApprovalOptions {
            requested_scope: Some(ApprovalScope::Once),
            ..Default::default()
        },
        ingress,
    ))
    .await?;
    let idem_out = latest_program_output_for_task(&app, &s2.session_id, &approved.task_id)
        .await?
        .expect("idempotent write output");
    assert_eq!(idem_out["outcome"], "succeeded");
    assert_eq!(idem_out["envelope"]["data"]["idempotencyKeyProvided"], true);

    let runs = app
        .list_program_runs(ProgramRunListFilter {
            session_id: Some(s2.session_id.clone()),
            program_id: Some("anim-idem".to_owned()),
            limit: 20,
            ..ProgramRunListFilter::default()
        })
        .await?;
    assert_eq!(runs.len(), 1);
    assert!(!runs[0].argv_json.contains(IDEM_KEY_SENTINEL));
    assert!(
        !runs[0]
            .link_json
            .as_deref()
            .unwrap_or_default()
            .contains(IDEM_KEY_SENTINEL)
    );
    let events = app
        .session()
        .list_runtime_events_after(s2.session_id, 0)
        .await?;
    for ev in events
        .iter()
        .filter(|e| e.event_kind.starts_with("program.run."))
    {
        assert!(
            !ev.payload_json.contains(IDEM_KEY_SENTINEL),
            "raw idempotency_key leaked into {} audit event: {}",
            ev.event_kind,
            ev.payload_json
        );
    }
    Ok(())
}

#[tokio::test]
async fn e2e_stderr_progress_streaming_redacted_and_graceful_interrupt_exit_130() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fake_anim(&bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    std::fs::write(
        profile_dir.join("programs.toml"),
        write_recovery_program_toml("anim", "Progress Anim", &exe, &sha, 30, false, true),
    )?;

    let secret_backend = InMemoryProtectedSecretBackend::default();
    let resolver = ProtectedProgramSecretResolver::new(secret_backend.clone());
    resolver
        .store_secret("animation.token", PROGRESS_SENTINEL)
        .await?;

    let app = build_personal_app(&db_dir, &profile_dir, &workspace, secret_backend).await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    // Establish reusable Session read grant so slow-progress executes directly inside an active turn.
    let (_, _, doc_out, doc_err) = run_program(
        &app,
        &session.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["doctor"]}),
        Some(ApprovalScope::Session),
    )
    .await?;
    assert!(doc_err.is_empty(), "{doc_err}");
    assert_eq!(doc_out.unwrap()["outcome"], "succeeded");

    let app_run = app.clone();
    let session_id = session.session_id.clone();
    let turn_handle = tokio::spawn(async move {
        Box::pin(app_run.session().submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id,
                turn_id: None,
                prompt_text: format!(
                    "tool:native.program.run {}",
                    json!({"program_id": "anim", "argv": ["slow-progress"]})
                ),
                skill_names: vec![],
            },
            ingress,
        ))
        .await
    });

    assert!(
        wait_for_file(
            &workspace.join(".fake-anim-slow-started"),
            Duration::from_secs(10),
        )
        .await,
        "slow-progress never started"
    );

    // Wait until at least one redacted ProgramRunProgress event arrives in the journal.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let events = app
            .session()
            .list_runtime_events_after(session.session_id.clone(), 0)
            .await?;
        if events.iter().any(|e| e.event_kind == "program.run.progress") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "expected at least one program.run.progress event"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    // Cancel active turn -> native adapter triggers two-phase graceful interrupt.
    let cancel_result = app
        .session()
        .cancel_active_session_turn(
            session.session_id.clone(),
            "e2e slow-progress interrupt".to_owned(),
            Uuid::new_v4().to_string(),
        )
        .await?;
    assert!(cancel_result.is_some(), "expected active turn to cancel");

    let _turn_res = tokio::time::timeout(Duration::from_secs(20), turn_handle)
        .await
        .expect("cancelled turn did not complete within 20s")?;

    let events = app
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?;
    let progress_events: Vec<_> = events
        .iter()
        .filter(|e| e.event_kind == "program.run.progress")
        .collect();
    assert!(!progress_events.is_empty());
    for ev in progress_events {
        assert!(!ev.payload_json.contains(PROGRESS_SENTINEL));
        assert!(ev.payload_json.contains("line_redacted"));
    }

    let runs = app
        .list_program_runs(ProgramRunListFilter {
            session_id: Some(session.session_id.clone()),
            program_id: Some("anim".to_owned()),
            limit: 20,
            ..ProgramRunListFilter::default()
        })
        .await?;
    let slow_run = runs
        .iter()
        .find(|r| r.subcommand == "slow-progress")
        .expect("slow-progress run row");
    assert_eq!(slow_run.state, ProgramRunState::Finished);
    assert_eq!(slow_run.outcome, Some(ProgramOutcome::Interrupted));
    if host_has_console() {
        assert_eq!(slow_run.exit_code, Some(130));
        assert!(workspace.join(".fake-anim-interrupted").is_file());
    }

    drop(app);
    for suffix in ["", "-wal", "-shm"] {
        let candidate = db_dir.join(format!("runtime-v0200.sqlite3{suffix}"));
        if candidate.is_file() {
            let raw = std::fs::read(&candidate)?;
            assert!(
                !raw.windows(PROGRESS_SENTINEL.len())
                    .any(|w| w == PROGRESS_SENTINEL.as_bytes()),
                "progress sentinel leaked into {}",
                candidate.display()
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn e2e_cli_validate_schema_conflict_detection_and_refresh_digest_atomic_update() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;

    let exe = copy_fake_anim(&bin_dir, "anim");
    let sha_v1 = sha256_file_hex(&exe);
    let exe_lit = toml_str(&exe.to_string_lossy());
    let toml_path = profile_dir.join("programs.toml");
    let schema_path = dir.path().join("command-schema.json");

    std::fs::write(
        &schema_path,
        json!({
            "commands": [
                {"path": ["doctor"], "sideEffects": "none"},
                {"path": ["pipeline", "status"], "readOnly": true},
                {"path": ["pipeline", "reconcile"], "readOnly": true},
                {"path": ["operation", "reconcile"], "sideEffects": "write"},
                {"path": ["shot", "generate"], "mutating": true},
                {"path": ["pipeline", "resume"], "mutating": true}
            ]
        })
        .to_string(),
    )?;

    let render_toml = |sha: &str, op_reconcile_class: &str| {
        format!(
            r#"
[programs.anim]
display_name = "Ops Anim"
executable = {exe_lit}
executable_sha256 = "{sha}"
cwd_relative = "."
allowed_origins = ["local_interactive"]
timeout_secs = 30
max_output_bytes = 262144
max_stdin_bytes = 65536
prepend_args = ["--json"]
denied_flags = ["--endpoint", "--actor", "--context", "--config-dir", "--token", "--allow-insecure", "--insecure", "--api-key", "--password"]

[programs.anim.subcommands]
"doctor" = "read"
"pipeline status" = "read"
"pipeline reconcile" = "read"
"operation reconcile" = "{op_reconcile_class}"
"shot generate" = "write"
"pipeline resume" = "write"

[programs.anim.contract]
envelope_mode = "json_envelope"
schema_version_pointer = "/schemaVersion"
expected_schema_prefix = "animation.cli."
status_pointer = "/status"
data_pointer = "/data"
{exit_codes}
"#,
        exit_codes = exit_codes_toml("anim"),
        )
    };

    // 1. Detect classification conflict (`operation reconcile` configured as `read`, schema says `write`).
    std::fs::write(&toml_path, render_toml(&sha_v1, "read"))?;
    let conflict = validate_program_against_schema(&toml_path, "anim", &schema_path)?;
    assert!(!conflict.ok);
    assert_eq!(conflict.classification_conflicts.len(), 1);
    assert_eq!(
        conflict.classification_conflicts[0].subcommand,
        "operation reconcile"
    );
    assert_eq!(conflict.classification_conflicts[0].configured, "read");
    assert_eq!(
        conflict.classification_conflicts[0].schema_expected,
        "write"
    );

    // Fix classification and verify valid report.
    std::fs::write(&toml_path, render_toml(&sha_v1, "write"))?;
    let valid = validate_program_against_schema(&toml_path, "anim", &schema_path)?;
    assert!(valid.ok, "{valid:?}");

    // 2. Run v1 binary -> upgrade binary -> verify tamper fails -> refresh_program_digest_in_toml -> reload & run v2.
    let app1 = build_personal_app(
        &db_dir,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let s1 = app1.session().start_session().await?;
    let ingress = local_ingress();
    let (_, _, doc1, err1) = run_program(
        &app1,
        &s1.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["doctor"]}),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(err1.is_empty(), "{err1}");
    assert_eq!(doc1.unwrap()["outcome"], "succeeded");

    {
        let mut f = OpenOptions::new().append(true).open(&exe)?;
        f.write_all(b"\n/*v2*/\n")?;
        f.sync_all()?;
    }
    let sha_v2 = sha256_file_hex(&exe);
    assert_ne!(sha_v1, sha_v2);

    let (_, _, stale_out, stale_err) = run_program(
        &app1,
        &s1.session_id,
        ingress.clone(),
        json!({"program_id": "anim", "argv": ["doctor"]}),
        None,
    )
    .await?;
    assert!(
        format!("{stale_out:?} {stale_err}").contains("program.executable_changed"),
        "unrefreshed binary update must fail closed"
    );
    drop(app1);

    let refreshed = refresh_program_digest_in_toml(&toml_path, "anim")?;
    assert!(refreshed.changed);
    assert_eq!(refreshed.old_sha256, sha_v1);
    assert_eq!(refreshed.new_sha256, sha_v2);

    let reloaded_reg =
        load_program_registry_from_toml(&toml_path, ProgramRegistryLimits::default())?;
    assert!(
        reloaded_reg.diagnostics.is_empty(),
        "reloaded registry diagnostics: {:?}",
        reloaded_reg.diagnostics
    );
    assert_eq!(
        reloaded_reg
            .programs
            .get("anim")
            .expect("anim registration")
            .executable_sha256
            .as_str(),
        sha_v2
    );

    let app2 = build_personal_app(
        &db_dir,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let s2 = app2.session().start_session().await?;
    let (_, _, doc2, err2) = run_program(
        &app2,
        &s2.session_id,
        ingress,
        json!({"program_id": "anim", "argv": ["doctor"]}),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(err2.is_empty(), "{err2}");
    assert_eq!(doc2.unwrap()["outcome"], "succeeded");
    Ok(())
}


fn m3_journal_receipt_count(workspace: &Path, operation_id: &str) -> Result<u64> {
    let directory = workspace.join(".animation").join("operations");
    let mut count = 0u64;
    for entry in std::fs::read_dir(directory)? {
        let path = entry?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
            continue;
        }
        let text = std::fs::read_to_string(path)?;
        for line in text.lines() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if entry["recordType"] == "receipt" && entry["localOperationId"] == operation_id {
                count += 1;
            }
        }
    }
    Ok(count)
}

#[tokio::test]
#[ignore = "requires the isolated M3 stack, real anim binary, and a pipeline workspace"]
async fn e2e_m3_real_anim_recovery_binds_prior_intent_and_fills_receipt() -> Result<()> {
    let supplied_anim = PathBuf::from(std::env::var("ZEN_E2E_ACTION_ANIM")?);
    let endpoint = std::env::var("ZEN_E2E_ACTION_ENDPOINT")?;
    let workspace = PathBuf::from(std::env::var("ZEN_E2E_ACTION_WORKSPACE")?).canonicalize()?;
    let project = std::env::var("ZEN_E2E_ACTION_PROJECT")?;
    let actor = std::env::var("ZEN_E2E_ACTION_ACTOR")?;
    let pipeline = std::env::var("ZEN_E2E_ACTION_PIPELINE")?;
    let operation_id = std::env::var("ZEN_E2E_ACTION_OPERATION")?;
    let evidence_path = PathBuf::from(std::env::var("ZEN_E2E_ACTION_EVIDENCE")?);
    anyhow::ensure!(
        endpoint.starts_with("http://127.0.0.1:"),
        "isolated recovery requires a dedicated loopback endpoint"
    );
    let endpoint_port = endpoint
        .rsplit(':')
        .next()
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or_else(|| anyhow::anyhow!("loopback endpoint is missing a port"))?;

    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let profile_dir = dir.path().join("profile");
    let config_dir = dir.path().join("trusted-config");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&config_dir)?;
    let anim = bin_dir.join("anim");
    std::fs::copy(&supplied_anim, &anim)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&anim)?.permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&anim, permissions)?;
    }
    let sha = sha256_file_hex(&anim);
    std::fs::write(
        config_dir.join("contexts.json"),
        serde_json::to_vec(&json!({
            "active": "default",
            "contexts": {
                "default": {
                    "id": "default",
                    "name": "default",
                    "endpoint": endpoint,
                    "actorRef": "M3_FIXTURE_ACTOR",
                    "tokenRef": "M3_FIXTURE_TOKEN",
                    "webBaseUrl": null
                }
            }
        }))?,
    )?;
    let config_lit = toml_str(config_dir.to_string_lossy().as_ref());
    let project_lit = toml_str(&project);
    let program_toml = format!(
        r#"
[programs.anim]
display_name = "Real Anim Recovery"
executable = {exe}
executable_sha256 = "{sha}"
cwd_relative = "."
allowed_origins = ["local_interactive"]
timeout_secs = 60
max_output_bytes = 262144
max_stdin_bytes = 0
prepend_args = ["--json", "--non-interactive"]
denied_flags = ["--endpoint", "--actor", "--context", "--config-dir", "--token", "--allow-insecure", "--insecure", "--api-key", "--password", "--project", "--batch"]
network = ["127.0.0.1:{endpoint_port}"]
read_session_grant_allowed = true
reconcile_subcommand = "pipeline reconcile"
recovery_subcommands = ["pipeline recover"]

[programs.anim.env]
ANIMATION_CLI_CONFIG_DIR = {config_lit}
ANIMATION_CLI_PROJECT = {project_lit}

[programs.anim.secret_env]
M3_FIXTURE_ACTOR = "animation.m3.actor"
M3_FIXTURE_TOKEN = "animation.m3.token"

[programs.anim.subcommands]
"pipeline status" = "read"
"pipeline reconcile" = "read"
"pipeline recover" = "write"

[programs.anim.contract]
envelope_mode = "json_envelope"
schema_version_pointer = "/schemaVersion"
expected_schema_prefix = "animation.cli."
status_pointer = "/status"
data_pointer = "/data"
blocker_pointer = "/firstBlocker"
error_pointer = "/error"
next_actions_pointer = "/nextActions"

{exit_codes}
"#,
        exe = toml_str(anim.to_string_lossy().as_ref()),
        exit_codes = exit_codes_toml("anim"),
    );
    std::fs::write(profile_dir.join("programs.toml"), program_toml)?;

    let secrets = InMemoryProtectedSecretBackend::default();
    let resolver = ProtectedProgramSecretResolver::new(secrets.clone());
    resolver.store_secret("animation.m3.actor", &actor).await?;
    resolver.store_secret("animation.m3.token", "m3-zen-token").await?;

    let app1 = build_personal_app(&db_dir, &profile_dir, &workspace, secrets.clone()).await?;
    let session = app1.session().start_session().await?;
    let session_rec = app1
        .session()
        .get_session(session.session_id.clone())
        .await?
        .expect("started session");
    let registry = load_program_registry_from_toml(
        &profile_dir.join("programs.toml"),
        ProgramRegistryLimits::default(),
    )?;
    anyhow::ensure!(
        registry.diagnostics.is_empty(),
        "program registry diagnostics: {:?}",
        registry.diagnostics
    );
    let prior_run_id = "run_m3_prior_recovery";
    let prior_intent_id = "intent_m3_recovery";
    let sqlite_file = db_dir.join("runtime-v0200.sqlite3");
    let mut raw_conn =
        SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&sqlite_file)).await?;
    let argv_digest =
        zen_agent_domain::canonical_argv_digest(&["pipeline".to_owned(), "recover".to_owned(), pipeline.clone()]);
    sqlx::query(
        "INSERT INTO program_runs_v1 (\
            run_id, workspace_id, session_id, task_id, program_id, registry_digest, \
            subcommand, classification, argv_json, argv_digest, intent_id, recovery_of, \
            state, outcome, exit_code, elapsed_ms, link_json, started_at, finished_at\
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, 'STARTED', NULL, NULL, NULL, NULL, ?, NULL)",
    )
    .bind(prior_run_id)
    .bind(&session_rec.workspace_id)
    .bind(&session.session_id)
    .bind("task-m3-prior")
    .bind("anim")
    .bind(registry.registry_digest.as_str())
    .bind("pipeline recover")
    .bind("write")
    .bind(json!(["anim", "--json", "--non-interactive", "pipeline", "recover", pipeline]).to_string())
    .bind(argv_digest.as_str())
    .bind(prior_intent_id)
    .bind("2026-12-15T00:00:00Z")
    .execute(&mut raw_conn)
    .await?;
    drop(raw_conn);
    drop(app1);

    let app2 = build_personal_app(&db_dir, &profile_dir, &workspace, secrets).await?;
    let runs = app2
        .list_program_runs(ProgramRunListFilter {
            workspace_id: Some(session_rec.workspace_id.clone()),
            session_id: Some(session.session_id.clone()),
            program_id: Some("anim".to_owned()),
            limit: 20,
            ..ProgramRunListFilter::default()
        })
        .await?;
    let prior = runs
        .iter()
        .find(|run| run.run_id == prior_run_id)
        .expect("seeded prior run");
    assert_eq!(prior.state, ProgramRunState::Finished);
    assert_eq!(prior.outcome, Some(ProgramOutcome::OutcomeUnknown));
    assert_eq!(prior.intent_id, prior_intent_id);

    let ingress = local_ingress();
    let receipts_before = m3_journal_receipt_count(&workspace, &operation_id)?;
    assert_eq!(receipts_before, 0, "fixture must start with an unresolved receipt");
    for payload in [
        json!({"program_id": "anim", "argv": ["pipeline", "recover", pipeline]}),
        json!({
            "program_id": "anim",
            "argv": ["pipeline", "recover", pipeline],
            "intent_id": "intent_m3_wrong"
        }),
    ] {
        let (_, _, output, err) =
            run_program(&app2, &session.session_id, ingress.clone(), payload, None).await?;
        let text = format!("{output:?} {err}");
        assert!(
            text.contains("program.intent_required"),
            "expected program.intent_required, got: {text}"
        );
    }
    assert_eq!(m3_journal_receipt_count(&workspace, &operation_id)?, 0);

    let (_, _, recovered, recovered_err) = run_program(
        &app2,
        &session.session_id,
        ingress,
        json!({
            "program_id": "anim",
            "argv": ["pipeline", "recover", pipeline],
            "intent_id": prior_intent_id
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(recovered_err.is_empty(), "{recovered_err}");
    let recovered = recovered.expect("real recover output");
    assert_eq!(recovered["exit_code"], 0, "{recovered}");
    assert_eq!(recovered["outcome"], "succeeded", "{recovered}");
    assert_eq!(recovered["intent_id"], prior_intent_id);
    assert_eq!(recovered["recovery_of"], prior_run_id);
    assert_eq!(recovered["envelope"]["data"]["pipelineId"], pipeline);
    let recovery_run_id = recovered["run_id"].as_str().expect("recovery run id");
    let runs_after = app2
        .list_program_runs(ProgramRunListFilter {
            workspace_id: Some(session_rec.workspace_id.clone()),
            session_id: Some(session.session_id.clone()),
            program_id: Some("anim".to_owned()),
            limit: 20,
            ..ProgramRunListFilter::default()
        })
        .await?;
    let recovery_record = runs_after
        .iter()
        .find(|run| run.run_id == recovery_run_id)
        .expect("matching recovery run record");
    assert_eq!(recovery_record.recovery_of.as_deref(), Some(prior_run_id));
    assert_eq!(recovery_record.intent_id, prior_intent_id);
    let receipts_after = m3_journal_receipt_count(&workspace, &operation_id)?;
    assert_eq!(receipts_after, 1, "matching recovery must append exactly one receipt");

    let evidence = json!({
        "pipelineId": pipeline,
        "expectedIntentId": prior_intent_id,
        "intentId": recovered["intent_id"],
        "recoveryOf": recovered["recovery_of"],
        "priorRunId": prior_run_id,
        "recoveryRunId": recovery_run_id,
        "wrongIntentRejected": true,
        "receiptsBefore": receipts_before,
        "receiptsAfter": receipts_after,
        "exitCode": recovered["exit_code"],
        "outcome": recovered["outcome"]
    });
    std::fs::write(evidence_path, serde_json::to_vec_pretty(&evidence)?)?;
    Ok(())
}

#[tokio::test]
#[ignore = "started by animation-agent-cli m3_zen_controlled_recovery_reuses_the_original_request"]
async fn e2e_m3_controlled_anim_recovery() -> Result<()> {
    let workspace = PathBuf::from(std::env::var("ZEN_E2E_ACTION_WORKSPACE")?).canonicalize()?;
    let endpoint = std::env::var("ZEN_E2E_ACTION_ENDPOINT")?;
    let port = endpoint.strip_prefix("http://127.0.0.1:").expect("loopback endpoint").parse::<u16>()?;
    let dir = tempfile::tempdir()?;
    let profile = dir.path().join("profile");
    let config = dir.path().join("config");
    std::fs::create_dir_all(&profile)?;
    std::fs::create_dir_all(&config)?;
    let exe = dir.path().join(if cfg!(windows) { "anim.exe" } else { "anim" });
    std::fs::copy(std::env::var("ZEN_E2E_ACTION_ANIM")?, &exe)?;
    std::fs::write(config.join("contexts.json"), serde_json::to_vec(&json!({
        "active":"default","contexts":{"default":{"id":"default","name":"default",
        "endpoint":endpoint,"actorRef":"ANIMATION_CLI_ACTOR_ID","tokenRef":null,"webBaseUrl":null}}
    }))?)?;
    let registration = write_action_link_program_toml("anim","Anim",&exe,&sha256_file_hex(&exe),&config,"p1","owner")
        .replace("network = []",&format!("network = [\"127.0.0.1:{port}\"]"))
        .replace("supports_idempotency_key = true","supports_idempotency_key = false")
        .replace("\"shot generate\" = \"write\"", "\"pipeline run\" = \"write\"");
    std::fs::write(profile.join("programs.toml"),registration)?;
    let app = build_personal_app(&dir.path().join("db"), &profile, &workspace,
        InMemoryProtectedSecretBackend::default()).await?;
    let session = app.session().start_session().await?;
    let run = |argv: Value| run_program(&app, &session.session_id, local_ingress(), json!({
        "program_id":"anim","intent_id":"intent_m3_bound","argv":argv
    }), Some(ApprovalScope::Once));
    let (_,_,first,err) = run(json!(["pipeline","run","--file","animation.yaml"])).await?;
    let first = first.unwrap_or_else(||panic!("missing first output {err}"));
    assert_eq!(first["exit_code"],8,"{first}");
    let pipeline = std::fs::read_dir(workspace.join(".animation/sessions"))?
        .flatten().filter_map(|f|f.file_name().to_str().map(str::to_owned))
        .find_map(|name|name.strip_suffix(".lock.json").map(str::to_owned)).unwrap();
    let (_,_,second,err) = run(json!(["pipeline","recover",pipeline])).await?;
    let second = second.unwrap_or_else(||panic!("missing recovery output {err}"));
    assert_eq!(second["exit_code"],0,"{second}");
    assert_eq!(second["recovery_of"],first["run_id"]);
    let link = |output: &Value| -> Result<Value> {
        let id = output["run_id"].as_str().unwrap();
        Ok(serde_json::from_slice(&std::fs::read(config.join("action-links").join(format!("{id}.json")))?)?)
    };
    let original = link(&first)?;
    let recovered = link(&second)?;
    for field in ["intentId","actionId","inputFingerprint","authorizationRef","executionGeneration","workspaceRef"] {
        assert_eq!(original[field],recovered[field],"{field}");
    }
    assert_eq!(recovered["recoveryOf"],first["run_id"]);
    assert!(!config.join("action-link.json").exists());
    Ok(())
}

#[cfg(windows)]
#[tokio::test]
async fn e2e_windows_action_link_and_pipeline_recover() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let config_dir = dir.path().join("trusted-config");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&config_dir)?;
    std::fs::write(
        config_dir.join("contexts.json"),
        serde_json::to_vec(&json!({
            "active": "studio_local",
            "contexts": {
                "studio_local": {
                    "id": "studio_local",
                    "name": "studio_local",
                    "endpoint": "http://127.0.0.1:8010",
                    "actorRef": "actor_m3",
                    "tokenRef": null,
                    "webBaseUrl": null
                }
            }
        }))?,
    )?;
    let exe = copy_fake_anim(&bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    std::fs::write(
        profile_dir.join("programs.toml"),
        write_action_link_program_toml(
            "anim",
            "Fake Anim",
            &exe,
            &sha,
            &config_dir,
            "project_m3",
            "actor_m3",
        ),
    )?;
    let app = build_personal_app(
        &dir.path().join("db"),
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    let pending = Box::pin(app.session().submit_prompt_from_ingress(
        SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: None,
            prompt_text: format!(
                "tool:native.program.run {}",
                json!({
                    "program_id": "anim",
                    "argv": ["shot", "generate"],
                    "intent_id": "intent_win_m3"
                })
            ),
            skill_names: vec![],
        },
        ingress.clone(),
    ))
    .await?;
    let request_id = pending
        .approval_request_id
        .expect("controlled write must require approval");
    let pending_path = config_dir
        .join("pending-action-links")
        .join(format!("{request_id}.json"));
    assert!(pending_path.is_file(), "pending action link must exist");
    let pending_link: Value = serde_json::from_slice(&std::fs::read(&pending_path)?)?;
    let action_id = pending_link["actionId"]
        .as_str()
        .expect("pending actionId")
        .to_owned();
    Box::pin(app.task().respond_approval_from_ingress(
        request_id,
        "approve".to_owned(),
        "Windows M3 action link approval".to_owned(),
        RespondApprovalOptions {
            requested_scope: Some(ApprovalScope::Once),
            ..Default::default()
        },
        ingress.clone(),
    ))
    .await?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while read_paid_submit_count(&workspace) == 0 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(read_paid_submit_count(&workspace), 1);
    let active_dir = config_dir.join("action-links");
    let active_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let first_active_path = loop {
        if let Ok(mut entries) = std::fs::read_dir(&active_dir) {
            if let Some(entry) = entries.next().and_then(Result::ok) {
                break entry.path();
            }
        }
        assert!(
            tokio::time::Instant::now() < active_deadline,
            "active action link was not created"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let first_active: Value = serde_json::from_slice(&std::fs::read(first_active_path)?)?;
    assert_eq!(first_active["schemaVersion"], "animation.zen.link/v1");
    assert_eq!(first_active["actionId"], action_id.as_str());
    assert_eq!(first_active["intentId"], "intent_win_m3");
    assert_eq!(first_active["revision"], 2);

    let (_, _, recovered, recovered_err) = run_program(
        &app,
        &session.session_id,
        ingress,
        json!({
            "program_id": "anim",
            "argv": ["pipeline", "recover", "pipe_win"],
            "intent_id": "intent_win_recover"
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(recovered_err.is_empty(), "{recovered_err}");
    let recovered = recovered.expect("pipeline recover output");
    assert_eq!(recovered["exit_code"], 0, "{recovered}");
    assert_eq!(recovered["outcome"], "succeeded", "{recovered}");
    assert_eq!(recovered["envelope"]["data"]["recovered"], true);
    assert_eq!(recovered["intent_id"], "intent_win_recover");
    assert_eq!(
        read_paid_submit_count(&workspace),
        1,
        "pipeline recover must not double-submit the paid write"
    );
    let recover_run_id = recovered["run_id"].as_str().expect("recover run id");
    let recover_link: Value = serde_json::from_slice(&std::fs::read(
        active_dir.join(format!("{recover_run_id}.json")),
    )?)?;
    assert_eq!(recover_link["schemaVersion"], "animation.zen.link/v1");
    assert_eq!(recover_link["intentId"], "intent_win_recover");
    assert!(recover_link["actionId"]
        .as_str()
        .is_some_and(|action_id| action_id.starts_with("action_")));
    assert_eq!(recover_link["zenProgramRunId"], recover_run_id);
    assert_eq!(recover_link["revision"], 2);
    Ok(())
}

#[tokio::test]
async fn e2e_v0303_presigned_url_redaction_and_m7_budget_stop_directive() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    let db_dir = dir.path().join("db");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe = copy_fake_anim(&bin_dir, "anim");
    let sha = sha256_file_hex(&exe);
    let registration = write_recovery_program_toml("anim", "Fake Anim", &exe, &sha, 30, false, false)
        .replace(
            "denied_flags = [\"--endpoint\"",
            "denied_flags = [\"--project\", \"--endpoint\"",
        )
        .replace(
            "network = []",
            "network = []\noffload_large_output = true\noutput_inline_budget_bytes = 4096\nprogram_output_offload_max_bytes = 16777216",
        )
        .replace(
            "next_actions_pointer = \"/nextActions\"",
            "next_actions_pointer = \"/nextActions\"\nunresolved_count_pointer = \"/data/unresolved\"\nblocker_code_pointer = \"/firstBlocker/code\"\nstop_blocker_codes = [\"execution_paused\", \"budget_exhausted\", \"budget_overrun_frozen\"]",
        );
    std::fs::write(profile_dir.join("programs.toml"), registration)?;
    let app = build_personal_app(
        &db_dir,
        &profile_dir,
        &workspace,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let session = app.session().start_session().await?;
    let session_rec = app
        .session()
        .get_session(session.session_id.clone())
        .await?
        .expect("started session");

    let (_, _, output, err) = run_program(
        &app,
        &session.session_id,
        local_ingress(),
        json!({
            "program_id": "anim",
            "argv": ["doctor", "--emit-bytes", "200000", "--m7-budget-stop"]
        }),
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(err.is_empty(), "{err}");
    let output = output.expect("m7 output");
    assert_eq!(output["contract_kind"], "fixed_program_result/v1");
    assert_eq!(output["content_trust"], "untrusted_external_tool_output");
    assert_eq!(output["stop_directive"]["must_stop"], true);
    assert_eq!(output["stop_directive"]["prohibit_write_suggestions"], true);
    assert_eq!(output["stop_directive"]["category"], "blocker_stop");
    assert!(output["next_read"].is_null());
    let projected_actions = output["envelope"]["nextActions"]
        .as_array()
        .expect("projected nextActions");
    assert!(projected_actions.iter().all(|item| {
        item["filtered_denied_flag"] == true
    }));
    let output_text = serde_json::to_string(&output)?;
    assert!(!output_text.contains("LTAI5tXXXX"), "{output_text}");
    assert!(!output_text.contains("abc%2Fdef%3D"), "{output_text}");
    assert!(!output_text.contains("Signature=abc"), "{output_text}");
    assert!(output_text.contains("Signature=[REDACTED]"));

    let artifacts = output
        .get("output_artifacts")
        .filter(|value| value.is_object())
        .expect("large output must be offloaded to an artifact");
    let artifact_id = artifacts["artifact_id"]
        .as_str()
        .expect("artifact_id")
        .to_owned();
    let artifact_path = profile_dir
        .join("runtime-outputs")
        .join(&session_rec.workspace_id)
        .join(&session.session_id)
        .join(format!("{artifact_id}.stdout"));
    let artifact_text = std::fs::read_to_string(&artifact_path)
        .with_context(|| format!("read artifact {}", artifact_path.display()))?;
    assert!(!artifact_text.contains("LTAI5tXXXX"));
    assert!(!artifact_text.contains("abc%2Fdef%3D"));
    assert!(!artifact_text.contains("Signature=abc"));
    assert!(artifact_text.contains("Signature=[REDACTED]"));
    assert!(artifact_text.contains("/shot(3).mp4?"));
    assert!(artifact_text.contains("x-oss-process=video"));
    Ok(())
}
