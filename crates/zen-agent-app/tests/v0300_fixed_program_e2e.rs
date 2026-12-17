use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zen_agent_adapters::{
    FilesystemSkillCatalog, InMemoryProtectedSecretBackend, ProtectedProgramSecretResolver,
    SqliteRuntimeStateStore, StubChatModel,
};
use zen_agent_app::{
    AttachSessionSkillDirectRequest, RespondApprovalOptions, RuntimeBuilder,
    SandboxRuntimeBootstrapConfig, SessionSkillOperatorSource, SubmitPromptInput,
    SubmitPromptResult, TrustedIngressContext, ZenAgentApp,
};
use zen_agent_core::{
    ApprovalProfileConfig, SandboxProfileConfig, SubagentProfileConfig,
};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, ApprovalTtlPolicy, BackendKind, ChatCompletionOutcome,
    ChatCompletionRequest, ChatCompletionResult, DelegatedTaskPlanDecision, EnvironmentPolicy,
    GrantScope, GrantScopeInput, ModelMessage, ModelToolCall, MountAccess,
    MountRule, NetworkMode, ProcessOperationKind, ResourceBinding, ResourceIdentity,
    ResourceLimits, RiskClass, SecurityDigest, ToolCallCompletedPayload, ToolSpec,
};
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelPort, ClaimChild, ModelAttemptContext,
    ReviewDelegatedPlan, SubagentRunStorePort,
};

const SENTINEL_SECRET: &str = "SENTINEL_SECRET_V0300_DO_NOT_LEAK";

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
        let dir = Box::leak(Box::new(tempfile::tempdir().expect("tempdir for fake_anim")));
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("fake_anim.rs");
        let bin_name = if cfg!(windows) {
            "fake_anim_template.exe"
        } else {
            "fake_anim_template"
        };
        let out = dir.path().join(bin_name);
        let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
        let status = std::process::Command::new(rustc)
            .arg("-O")
            .arg(&src)
            .arg("-o")
            .arg(&out)
            .status()
            .expect("invoke rustc for fake_anim fixture");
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

fn exit_codes_toml() -> &'static str {
    r#"
[programs.anim.exit_codes]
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
}

fn anim_program_entry_toml(
    section: &str,
    display_name: &str,
    exe_path: &Path,
    sha256: &str,
    config_dir: Option<&Path>,
    with_json_contract: bool,
    with_prepend_json: bool,
    with_secret: bool,
    max_file_size_bytes: u64,
) -> String {
    let exe_lit = toml_str(&exe_path.to_string_lossy());
    let prepend = if with_prepend_json {
        r#"["--json"]"#
    } else {
        "[]"
    };
    let cfg_line = config_dir
        .map(|p| format!("config_dir = {}\n", toml_str(&p.to_string_lossy())))
        .unwrap_or_default();
    let contract_block = if with_json_contract {
        format!(
            r#"
[programs.{section}.contract]
envelope_mode = "json_envelope"
schema_version_pointer = "/schemaVersion"
expected_schema_prefix = "animation.cli."
status_pointer = "/status"
data_pointer = "/data"
blocker_pointer = "/firstBlocker"
error_pointer = "/error"
next_actions_pointer = "/nextActions"
"#
        )
    } else {
        format!(
            r#"
[programs.{section}.contract]
envelope_mode = "raw"
"#
        )
    };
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
{cfg_line}timeout_secs = 30
max_output_bytes = 262144
max_stdin_bytes = 65536
max_file_size_bytes = {max_file_size_bytes}
prepend_args = {prepend}
denied_flags = ["--endpoint", "--actor", "--context", "--config-dir", "--token", "--allow-insecure", "--insecure", "--api-key", "--password"]
pass_env_allowlist = ["HTTPS_PROXY"]
network = []
read_session_grant_allowed = true

[programs.{section}.env]
ANIMATION_MODE = "managed"
{secret_block}
[programs.{section}.subcommands]
"doctor" = "read"
"pipeline status" = "read"
"project show" = "read"
"echo-secret" = "read"
"raw-echo" = "read"
"big-write" = "read"
"shot generate" = "write"
{contract_block}
"#,
        display_lit = toml_str(display_name),
    )
}

fn local_ingress() -> TrustedIngressContext {
    let addr = "127.0.0.1:50051".parse().unwrap();
    let peer = "127.0.0.1:50052".parse().unwrap();
    TrustedIngressContext::local_loopback_control_plane(addr, Some(peer)).unwrap()
}

async fn build_personal_native_app_with_store(
    db_path: &Path,
    profile_dir: &Path,
    workspace_root: &Path,
    skills_root: Option<&Path>,
    secret_backend: InMemoryProtectedSecretBackend,
) -> Result<ZenAgentApp> {
    build_personal_native_app_with_model(
        db_path, profile_dir, workspace_root, skills_root, secret_backend, StubChatModel,
    ).await
}

async fn build_personal_native_app_with_model<M: ChatModelPort + Clone + 'static>(
    db_path: &Path,
    profile_dir: &Path,
    workspace_root: &Path,
    skills_root: Option<&Path>,
    secret_backend: InMemoryProtectedSecretBackend,
    model: M,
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
        .with_skill_discovery_tools_enabled(true)
        .with_program_secret_resolver(resolver)
        .with_sandbox_runtime_bootstrap(SandboxRuntimeBootstrapConfig {
            profile_dir: profile_dir.to_path_buf(),
            sandbox: SandboxProfileConfig::default_personal_native(),
            approval: ApprovalProfileConfig::default_personal_supervised(),
        });

    if let Some(skills_dir) = skills_root {
        let catalog = FilesystemSkillCatalog::new(profile_dir.join("skills"), skills_dir.to_path_buf());
        Box::pin(builder.build_with_chat_model_and_extension_catalog(model, catalog)).await
    } else {
        Box::pin(builder.build_with_chat_model(model)).await
    }
}

async fn run_fixed_program_with_ingress(
    app: &ZenAgentApp,
    session_id: &str,
    ingress: TrustedIngressContext,
    program_id: &str,
    argv: Vec<&str>,
    approve_scope: Option<ApprovalScope>,
) -> Result<(Option<SubmitPromptResult>, Option<String>, Option<Value>, String)> {
    let args = json!({
        "program_id": program_id,
        "argv": argv,
    });
    let prompt = format!("tool:native.program.run {args}");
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
            panic!(
                "`{program_id}` unexpectedly required approval (argv: {argv:?}); \
                 pass an explicit approve_scope only when a prompt is expected"
            )
        });
        let approved = Box::pin(app.task().respond_approval_from_ingress(
            req_id,
            "approve".to_owned(),
            "e2e approve".to_owned(),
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

    let events = app
        .session()
        .list_runtime_events_after(session_id.to_owned(), 0)
        .await?;
    let completed = events
        .into_iter()
        .rev()
        .find(|event| {
            event.event_kind == "ToolCallCompleted"
                && serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json).is_ok_and(
                    |p| p.task_id == task_id && p.tool_name.starts_with("native.program.run"),
                )
        });
    let tool_output = completed.and_then(|event| {
        let payload: ToolCallCompletedPayload = serde_json::from_str(&event.payload_json).ok()?;
        serde_json::from_str::<Value>(&payload.output_json).ok()
    });
    Ok((Some(submitted), Some(task_id), tool_output, String::new()))
}

#[tokio::test]
async fn e2e_envelope_all_11_exit_codes_next_actions_invalid_envelope_and_raw_mode() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    std::fs::create_dir_all(&bin_dir)?;
    let exe_path = copy_fake_anim(&bin_dir, "anim");
    let exe_sha = sha256_file_hex(&exe_path);

    let profile_dir = dir.path().join("profile");
    std::fs::create_dir_all(&profile_dir)?;
    let toml_text = format!(
        "{}\n{}\n{}\n{}\n[programs.anim-raw.exit_codes]\n\"0\" = \"succeeded\"\n",
        anim_program_entry_toml(
            "anim",
            "Fake Animation CLI",
            &exe_path,
            &exe_sha,
            None,
            true,
            true,
            false,
            32 * 1024 * 1024,
        ),
        exit_codes_toml(),
        anim_program_entry_toml(
            "anim-nojson",
            "Fake Anim NoJson",
            &exe_path,
            &exe_sha,
            None,
            true,
            false,
            false,
            32 * 1024 * 1024,
        ),
        anim_program_entry_toml(
            "anim-raw",
            "Fake Anim Raw",
            &exe_path,
            &exe_sha,
            None,
            false,
            false,
            false,
            32 * 1024 * 1024,
        ),
    );
    std::fs::write(profile_dir.join("programs.toml"), toml_text)?;

    let app = build_personal_native_app_with_store(
        &dir.path().join("runtime.sqlite3"),
        &profile_dir,
        &dir.path().join("workspace"),
        None,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;

    let listed = app.list_registered_programs().await?;
    assert!(listed.diagnostics.is_empty(), "{:?}", listed.diagnostics);
    assert!(listed.programs.contains_key("anim"));
    assert!(listed.programs.contains_key("anim-nojson"));
    assert!(listed.programs.contains_key("anim-raw"));

    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    // First call approves Session scope; subsequent read calls reuse Session grant.
    let cases = [
        (0, "succeeded"),
        (2, "invalid"),
        (3, "auth_denied"),
        (4, "not_found"),
        (5, "conflict"),
        (6, "blocked"),
        (7, "service_unavailable"),
        (8, "outcome_unknown"),
        (9, "local_timeout"),
        (10, "approval_required"),
        (130, "interrupted"),
    ];
    for (idx, (code, expected_outcome)) in cases.iter().enumerate() {
        let exit_str = code.to_string();
        let approve = if idx == 0 {
            Some(ApprovalScope::Session)
        } else {
            None
        };
        let (submitted, _, output, err_str) = run_fixed_program_with_ingress(
            &app,
            &session.session_id,
            ingress.clone(),
            "anim",
            vec!["doctor", "--exit-code", &exit_str],
            approve,
        )
        .await?;
        assert!(err_str.is_empty(), "exit code {code} failed: {err_str}");
        if idx > 0 {
            assert!(
                submitted.as_ref().unwrap().approval_request_id.is_none(),
                "exit code {code} should reuse Session grant without prompt"
            );
        }
        let out = output.expect("ToolCallCompleted json");
        assert_eq!(out["contract_kind"], "fixed_program_result/v1");
        assert_eq!(out["outcome"], *expected_outcome);
        assert_eq!(out["exit_code"], *code);
        assert_eq!(out["network_isolation"], "none");
        assert!(out["registry_digest"]
            .as_str()
            .is_some_and(|s| s.starts_with("sha256:")));
        assert!(out["envelope"]["status"].is_string());
        assert_eq!(out["next_read"], "pipeline status");
    }

    // String-form nextActions + non-terminal/partial status variants.
    let (_, _, str_next_out, str_next_err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim",
        vec!["doctor", "--string-next"],
        None,
    )
    .await?;
    assert!(str_next_err.is_empty(), "{str_next_err}");
    let str_next_out = str_next_out.expect("string nextActions output");
    assert_eq!(str_next_out["next_read"], "pipeline status");

    for status_variant in ["needs_approval", "partial", "unknown", "not_implemented"] {
        let (_, _, variant_out, variant_err) = run_fixed_program_with_ingress(
            &app,
            &session.session_id,
            ingress.clone(),
            "anim",
            vec!["doctor", "--status", status_variant],
            None,
        )
        .await?;
        assert!(variant_err.is_empty(), "{variant_err}");
        let variant_out = variant_out.expect("status variant output");
        assert_eq!(variant_out["envelope"]["status"], status_variant);
    }

    // Without --json (anim-nojson): returns program.invalid_envelope.
    let (_, _, nojson_out, nojson_err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim-nojson",
        vec!["doctor"],
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(nojson_err.is_empty(), "{nojson_err}");
    let nojson_out = nojson_out.expect("nojson output");
    assert_eq!(nojson_out["reason_code"], "program.invalid_envelope");

    // Raw mode (anim-raw): passes raw stdout cleanly.
    let (_, _, raw_out, raw_err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress,
        "anim-raw",
        vec!["raw-echo"],
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(raw_err.is_empty(), "{raw_err}");
    let raw_out = raw_out.expect("raw output");
    assert_eq!(raw_out["outcome"], "succeeded");
    assert!(raw_out["stdout_prefix"]
        .as_str()
        .unwrap_or_default()
        .contains("PLAIN_NON_JSON_OUTPUT"));
    Ok(())
}

#[tokio::test]
async fn e2e_prepend_args_denied_flags_write_dispatch_tamper_and_config_dir_in_workspace(
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    let bad_cfg_dir = workspace.join("inside-config");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&bad_cfg_dir)?;

    let exe_path = copy_fake_anim(&bin_dir, "anim");
    let exe_sha = sha256_file_hex(&exe_path);

    let profile_dir = dir.path().join("profile");
    std::fs::create_dir_all(&profile_dir)?;
    let toml_text = format!(
        "{}\n{}\n{}",
        anim_program_entry_toml(
            "anim",
            "Fake Animation CLI",
            &exe_path,
            &exe_sha,
            None,
            true,
            true,
            false,
            32 * 1024 * 1024,
        ),
        exit_codes_toml(),
        anim_program_entry_toml(
            "anim-badcfg",
            "Bad Config Dir CLI",
            &exe_path,
            &exe_sha,
            Some(&bad_cfg_dir),
            true,
            true,
            false,
            32 * 1024 * 1024,
        ),
    );
    std::fs::write(profile_dir.join("programs.toml"), toml_text)?;

    let app = build_personal_native_app_with_store(
        &dir.path().join("runtime.sqlite3"),
        &profile_dir,
        &workspace,
        None,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    // 1. prepend_args ("--json") is automatically prepended. Approving `Session`
    //    establishes a reusable read grant in this session for the §8.1 write case.
    let (first_submitted, _, ok_out, err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim",
        vec!["doctor"],
        Some(ApprovalScope::Session),
    )
    .await?;
    assert!(err.is_empty(), "{err}");
    assert!(
        first_submitted.unwrap().approval_request_id.is_some(),
        "the first read must ask for approval"
    );
    let ok_out = ok_out.expect("doctor out");
    let echoed_args = ok_out["envelope"]["data"]["args"]
        .as_array()
        .expect("data.args");
    assert_eq!(echoed_args[0], "--json");

    // 1b. That read `Session` grant is now active in the same session.
    let (reuse_submitted, _, reuse_out, reuse_err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim",
        vec!["doctor"],
        None,
    )
    .await?;
    assert!(reuse_err.is_empty(), "{reuse_err}");
    assert!(
        reuse_submitted.unwrap().approval_request_id.is_none(),
        "a repeated read must reuse the approved Session grant without a prompt"
    );
    assert_eq!(reuse_out.expect("reuse output")["outcome"], "succeeded");

    // 2. Denied flag after `--` -> program.flag_denied.
    let (_, _, flag_out, flag_err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim",
        vec!["doctor", "--", "--token=x"],
        None,
    )
    .await?;
    let flag_text = format!("{flag_out:?} {flag_err}");
    assert!(flag_text.contains("program.flag_denied"), "{flag_text}");

    // 3. Spec §8.1: with an existing read `Session` grant in this same session, a
    //    `write` must still raise a FRESH `Once`-only approval — no Session scope
    //    is offered and no reusable grant is reused.
    let pending_write = Box::pin(app.session().submit_prompt_from_ingress(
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
    assert_eq!(
        pending_write.task_lifecycle_state, "WAITING_APPROVAL",
        "a write must never be auto-approved by a read Session grant"
    );
    let write_req_id = pending_write
        .approval_request_id
        .clone()
        .expect("write admission must request approval");
    let write_snapshot = app
        .task()
        .get_approval_request(write_req_id.clone())
        .await?
        .expect("persisted write approval request");
    let write_approval = write_snapshot
        .sandbox_approval
        .as_ref()
        .expect("sandbox approval protocol");
    // `ApproveOnce` mode is what makes `Session` illegal here: `Approve` would
    // advertise it. Assert the runtime-visible consequences of that mode.
    assert_eq!(write_approval.requested_scope, ApprovalScope::Once);
    assert_eq!(
        write_approval.legal_scopes,
        BTreeSet::from([ApprovalScope::Once]),
        "write approvals must be Once-only"
    );
    assert!(
        !write_approval.legal_scopes.contains(&ApprovalScope::Session),
        "write approvals must never offer a Session scope"
    );
    assert!(
        write_approval
            .risks
            .iter()
            .any(|risk| risk == "workspace_write"),
        "the approval card must disclose WorkspaceWrite: {:?}",
        write_approval.risks
    );
    assert_eq!(
        write_approval.policy_revision, "v0.30.1-fixed-program-write-v1",
        "write approvals must use the writable policy revision"
    );
    assert!(
        write_approval
            .execution_summary
            .argument_shape_json
            .contains("\"classification\":\"write\""),
        "approval summary must bind classification=write: {}",
        write_approval.execution_summary.argument_shape_json
    );
    assert!(
        write_approval
            .execution_summary
            .mount_summary_json
            .contains("read_write"),
        "write approval must disclose a writable /workspace mount: {}",
        write_approval.execution_summary.mount_summary_json
    );
    assert!(
        !write_approval
            .execution_summary
            .mount_summary_json
            .contains("read_only"),
        "write approval must not claim a read-only mount: {}",
        write_approval.execution_summary.mount_summary_json
    );
    assert!(
        write_approval.reusable_scope_summary.is_none(),
        "write approvals must not advertise any reusable scope"
    );

    // Task 10 wires the approved write continuation: the Once approval now
    // dispatches the fake `anim` write and projects a successful
    // `fixed_program_result/v1`.
    let write_approval_response = Box::pin(app.task().respond_approval_from_ingress(
        write_req_id,
        "approve".to_owned(),
        "e2e approve write once".to_owned(),
        RespondApprovalOptions {
            requested_scope: Some(ApprovalScope::Once),
            ..Default::default()
        },
        ingress.clone(),
    ))
    .await;
    write_approval_response.expect("an approved v0.30.1 write must dispatch");

    // The approved write is recorded as a completed managed run with a real
    // projection, never as the v0.30.0 fail-closed rejection.
    let post_approval_events = app
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?;
    let write_completed = post_approval_events
        .into_iter()
        .rev()
        .find(|event| {
            event.event_kind == "ToolCallCompleted"
                && serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json).is_ok_and(
                    |payload| {
                        payload.task_id == pending_write.task_id
                            && payload.tool_name.starts_with("native.program.run")
                    },
                )
        })
        .expect("approved write must record a ToolCallCompleted outcome");
    let write_payload: ToolCallCompletedPayload =
        serde_json::from_str(&write_completed.payload_json)?;
    let write_out: Value = serde_json::from_str(&write_payload.output_json)?;
    assert_eq!(
        write_out["contract_kind"], "fixed_program_result/v1",
        "an approved write must project the managed result: {write_out}"
    );
    assert_eq!(write_out["classification"], "write");
    assert_eq!(write_out["outcome"], "succeeded");
    assert!(
        write_out["run_id"].as_str().is_some(),
        "a dispatched write must persist a run_id: {write_out}"
    );
    assert!(
        !write_out["intent_id"].is_null(),
        "a dispatched write must persist its resolved intent_id: {write_out}"
    );

    // 4. `config_dir` inside workspace -> program.config_dir_in_workspace.
    let (_, _, cfg_out, cfg_err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim-badcfg",
        vec!["doctor"],
        None,
    )
    .await?;
    let cfg_text = format!("{cfg_out:?} {cfg_err}");
    assert!(
        cfg_text.contains("program.config_dir_in_workspace"),
        "{cfg_text}"
    );

    // 5. Post-start binary replacement -> program.executable_changed.
    std::fs::write(&exe_path, b"TAMPERED_EXECUTABLE_BYTES")?;
    let (_, _, tamper_out, tamper_err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress,
        "anim",
        vec!["doctor"],
        None,
    )
    .await?;
    let tamper_text = format!("{tamper_out:?} {tamper_err}");
    assert!(
        tamper_text.contains("program.executable_changed"),
        "{tamper_text}"
    );
    Ok(())
}

#[tokio::test]
async fn e2e_zero_leak_sentinel_redaction_and_persistence_scan() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    std::fs::create_dir_all(&bin_dir)?;
    let exe_path = copy_fake_anim(&bin_dir, "anim");
    let exe_sha = sha256_file_hex(&exe_path);

    let profile_dir = dir.path().join("profile");
    std::fs::create_dir_all(&profile_dir)?;
    let toml_text = format!(
        "{}\n{}",
        anim_program_entry_toml(
            "anim",
            "Secret CLI",
            &exe_path,
            &exe_sha,
            None,
            true,
            true,
            true,
            32 * 1024 * 1024,
        ),
        exit_codes_toml()
    );
    std::fs::write(profile_dir.join("programs.toml"), toml_text)?;

    let secret_backend = InMemoryProtectedSecretBackend::default();
    let resolver = ProtectedProgramSecretResolver::new(secret_backend.clone());
    resolver
        .store_secret("animation.token", SENTINEL_SECRET)
        .await?;

    let db_path = dir.path().join("runtime.sqlite3");
    let app = build_personal_native_app_with_store(
        &db_path,
        &profile_dir,
        &dir.path().join("workspace"),
        None,
        secret_backend,
    )
    .await?;

    let listed = app.list_registered_programs().await?;
    let listed_json = serde_json::to_string(&listed)?;
    assert!(!listed_json.contains(SENTINEL_SECRET));

    let session = app.session().start_session().await?;
    let ingress = local_ingress();
    let pending_submit = Box::pin(app.session().submit_prompt_from_ingress(
        SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: None,
            prompt_text: format!(
                "tool:native.program.run {}",
                json!({"program_id": "anim", "argv": ["echo-secret"]})
            ),
            skill_names: vec![],
        },
        ingress.clone(),
    ))
    .await?;
    let req_id = pending_submit
        .approval_request_id
        .clone()
        .expect("fixed program run must request approval");
    let approval_snapshot = app
        .task()
        .get_approval_request(req_id.clone())
        .await?
        .expect("persisted approval request");
    let approval_debug = format!("{approval_snapshot:?}");
    assert!(
        !approval_debug.contains(SENTINEL_SECRET),
        "sentinel leaked into approval request snapshot: {approval_debug}"
    );
    let exec_summary = &approval_snapshot
        .sandbox_approval
        .as_ref()
        .expect("sandbox approval protocol")
        .execution_summary;
    for field in [
        &exec_summary.safe_action,
        &exec_summary.argument_shape_json,
        &exec_summary.mount_summary_json,
        &exec_summary.network_summary_json,
        &exec_summary.resource_summary_json,
        &exec_summary.environment_names_json,
    ] {
        assert!(
            !field.contains(SENTINEL_SECRET),
            "sentinel leaked into approval summary field: {field}"
        );
    }
    assert!(
        exec_summary.argument_shape_json.contains("ANIMATION_CLI_TOKEN")
            && exec_summary.environment_names_json.contains("ANIMATION_CLI_TOKEN"),
        "expected secret name in FixedProgram approval summary: arg={}, env={}",
        exec_summary.argument_shape_json,
        exec_summary.environment_names_json
    );
    let approved = Box::pin(app.task().respond_approval_from_ingress(
        req_id,
        "approve".to_owned(),
        "e2e approve zero-leak".to_owned(),
        RespondApprovalOptions {
            requested_scope: Some(ApprovalScope::Once),
            ..Default::default()
        },
        ingress,
    ))
    .await?;
    let task_id = Some(approved.task_id.clone());
    let completed_ev = app
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?
        .into_iter()
        .rev()
        .find(|event| {
            event.event_kind == "ToolCallCompleted"
                && serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json).is_ok_and(
                    |p| p.task_id == approved.task_id && p.tool_name.starts_with("native.program.run"),
                )
        })
        .expect("ToolCallCompleted event");
    let completed_payload: ToolCallCompletedPayload =
        serde_json::from_str(&completed_ev.payload_json)?;
    let out: Value = serde_json::from_str(&completed_payload.output_json)?;
    let out_str = out.to_string();
    assert!(
        !out_str.contains(SENTINEL_SECRET),
        "sentinel leaked into tool output: {out_str}"
    );
    assert!(
        out["redacted_secret_count"].as_u64().unwrap_or(0) >= 2,
        "expected >= 2 redactions across stdout + stderr: {out_str}"
    );
    assert!(out["stderr_tail"]
        .as_str()
        .unwrap_or_default()
        .contains("[REDACTED]"));
    assert!(out["envelope"]["data"]["echo"]
        .as_str()
        .unwrap_or_default()
        .contains("[REDACTED]"));

    // Scan runtime events, task tool calls, approval request, and raw SQLite files on disk.
    let events = app
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?;
    for event in &events {
        assert!(
            !event.payload_json.contains(SENTINEL_SECRET),
            "sentinel leaked into runtime event {}: {}",
            event.event_kind,
            event.payload_json
        );
    }
    if let Some(tid) = task_id {
        let calls = app.task().list_task_tool_calls(tid).await?;
        for call in calls {
            assert!(
                !format!("{call:?}").contains(SENTINEL_SECRET),
                "sentinel leaked into tool call record"
            );
        }
    }

    drop(app);
    let mut scanned_db_files = 0usize;
    for base in [db_path.clone(), db_path.join("runtime-v0200.sqlite3")] {
        for suffix in ["", "-wal", "-shm"] {
            let candidate = PathBuf::from(format!("{}{}", base.display(), suffix));
            if candidate.is_file() {
                scanned_db_files += 1;
                let raw = std::fs::read(&candidate)?;
                assert!(
                    !raw.windows(SENTINEL_SECRET.len())
                        .any(|w| w == SENTINEL_SECRET.as_bytes()),
                    "sentinel leaked into persisted SQLite file {}",
                    candidate.display()
                );
            }
        }
    }
    assert!(scanned_db_files >= 1, "expected persisted sqlite file under {}", db_path.display());
    Ok(())
}

#[tokio::test]
async fn e2e_session_read_reuse_registry_digest_invalidation_and_domain_write_rejection(
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    std::fs::create_dir_all(&bin_dir)?;
    let exe_path = copy_fake_anim(&bin_dir, "anim");
    let exe_sha = sha256_file_hex(&exe_path);

    let profile_dir = dir.path().join("profile");
    let workspace = dir.path().join("workspace");
    let db_path = dir.path().join("runtime.sqlite3");
    std::fs::create_dir_all(&profile_dir)?;

    let make_toml = |title: &str| {
        format!(
            "{}\n{}",
            anim_program_entry_toml(
                "anim",
                title,
                &exe_path,
                &exe_sha,
                None,
                true,
                true,
                false,
                32 * 1024 * 1024,
            ),
            exit_codes_toml()
        )
    };
    std::fs::write(profile_dir.join("programs.toml"), make_toml("Anim V1"))?;

    let app_v1 = build_personal_native_app_with_store(
        &db_path,
        &profile_dir,
        &workspace,
        None,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let session = app_v1.session().start_session().await?;
    let ingress = local_ingress();

    // 1. First `pipeline status` awaits approval -> approve Session.
    let (first_sub, _, first_out, err1) = run_fixed_program_with_ingress(
        &app_v1,
        &session.session_id,
        ingress.clone(),
        "anim",
        vec!["pipeline", "status"],
        Some(ApprovalScope::Session),
    )
    .await?;
    assert!(err1.is_empty(), "{err1}");
    assert!(first_sub.unwrap().approval_request_id.is_some());
    assert_eq!(first_out.unwrap()["next_read"], "project show");

    // 2. Second `pipeline status` reuses Session grant automatically (no approval prompt).
    let (second_sub, _, second_out, err2) = run_fixed_program_with_ingress(
        &app_v1,
        &session.session_id,
        ingress.clone(),
        "anim",
        vec!["pipeline", "status"],
        None,
    )
    .await?;
    assert!(err2.is_empty(), "{err2}");
    assert!(second_sub.unwrap().approval_request_id.is_none());
    assert_eq!(second_out.unwrap()["outcome"], "succeeded");
    drop(app_v1);

    // 3. Mutate `programs.toml` -> `registry_digest` changes -> old Session grant invalidates.
    std::fs::write(profile_dir.join("programs.toml"), make_toml("Anim V2"))?;
    let app_v2 = build_personal_native_app_with_store(
        &db_path,
        &profile_dir,
        &workspace,
        None,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let third = app_v2
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session.session_id.clone(),
                turn_id: None,
                prompt_text:
                    r#"tool:native.program.run {"program_id":"anim","argv":["pipeline","status"]}"#
                        .to_owned(),
                skill_names: vec![],
            },
            ingress,
        )
        .await?;
    assert_eq!(third.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(third.approval_request_id.is_some());

    // 4. Domain invariant: GrantScope rejects WorkspaceWrite on FixedProgram Session grant.
    let digest = SecurityDigest::parse(
        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    )?;
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    fn normalized_display(path: &Path) -> String {
        let mut s = path.to_string_lossy().replace('\\', "/");
        if let Some(stripped) = s.strip_prefix("//?/") {
            s = stripped.to_owned();
        }
        if s.len() >= 2 && s.as_bytes()[1] == b':' {
            let upper = (s.as_bytes()[0] as char).to_ascii_uppercase();
            s = format!("{upper}{}", &s[1..]);
        }
        s
    }
    let exe_binding = ResourceBinding::new(
        normalized_display(&exe_path),
        ResourceIdentity::snapshot(digest.clone())?,
    )?;
    let root_binding = ResourceBinding::new(
        normalized_display(&workspace),
        ResourceIdentity::snapshot(digest.clone())?,
    )?;
    let env_policy = EnvironmentPolicy::new(BTreeSet::new(), BTreeSet::new())?;
    let now = time::OffsetDateTime::now_utc();
    let domain_err = GrantScope::new(
        GrantScopeInput {
            schema_revision: 1,
            policy_revision: "v0.30.0-fixed-program-readonly-v1".to_owned(),
            scope: ApprovalScope::Session,
            session_id: Some(session.session_id),
            workspace_id: "default".to_owned(),
            allowed_tool_family: "native.program.run:anim:write".to_owned(),
            allowed_tool_family_digest: digest.clone(),
            process_operation: Some(ProcessOperationKind::FixedProgram),
            process_executable: Some(exe_binding),
            process_contract_digest: Some(digest),
            allowed_risk_classes: BTreeSet::from([RiskClass::WorkspaceWrite]),
            approval_ceiling: ApprovalMode::Approve,
            backend: if cfg!(windows) {
                BackendKind::WindowsNative
            } else {
                BackendKind::LinuxNative
            },
            backend_trust_revision: "sha256:bbbb".to_owned(),
            authorization_root: root_binding.clone(),
            mount_ceiling: vec![MountRule::new(
                root_binding,
                "/workspace",
                MountAccess::ReadOnly,
                None,
                None,
            )?],
            network_ceiling: NetworkMode::None,
            environment_ceiling: env_policy,
            resource_ceiling: ResourceLimits::bounded_defaults(),
            brokered_writeback: false,
            normalized_action_digest: None,
            expires_at: now + time::Duration::seconds(600),
        },
        now,
        &ttl,
    );
    assert!(
        domain_err.is_err(),
        "FixedProgram Session grant must reject WorkspaceWrite"
    );
    Ok(())
}

#[tokio::test]
async fn e2e_skill_references_read_and_escape_rejection() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let skills_root = dir.path().join("skills");
    let pkg_dir = skills_root.join("animation-cli");
    std::fs::create_dir_all(pkg_dir.join("references"))?;
    std::fs::create_dir_all(pkg_dir.join("scripts"))?;
    std::fs::write(
        pkg_dir.join("SKILL.md"),
        "---\nname: animation-cli\ndescription: Operate anim CLI.\nversion: 1.0.0\ncategory: cli\n---\n\n# Animation CLI\n",
    )?;
    std::fs::write(
        pkg_dir.join("references/common.md"),
        "Use anim --json pipeline status for read-only inspection.\n",
    )?;
    let toctou_path = pkg_dir.join("references/toctou.md");
    std::fs::write(&toctou_path, "initial safe reference\n")?;
    std::fs::write(pkg_dir.join("scripts/hack.sh"), "#!/bin/sh\necho hack\n")?;
    std::fs::write(dir.path().join("secrets.txt"), "SKILL_SECRET_DO_NOT_LEAK\n")?;

    let symlink_pkg = skills_root.join("symlink-skill");
    std::fs::create_dir_all(symlink_pkg.join("references"))?;
    std::fs::write(
        symlink_pkg.join("SKILL.md"),
        "---\nname: symlink-skill\ndescription: Symlink skill.\nversion: 1.0.0\ncategory: cli\n---\n\n# Symlink\n",
    )?;
    let target = dir.path().join("secrets.txt");
    let link = symlink_pkg.join("references/escape.md");
    #[cfg(unix)]
    let symlink_created = std::os::unix::fs::symlink(&target, &link).is_ok();
    #[cfg(windows)]
    let symlink_created = std::os::windows::fs::symlink_file(&target, &link).is_ok();

    let app = build_personal_native_app_with_store(
        &dir.path().join("runtime.sqlite3"),
        &dir.path().join("profile"),
        &dir.path().join("workspace"),
        Some(&skills_root),
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;

    let session = app.session().start_session().await?;
    app.attach_session_skill_direct_for_test(AttachSessionSkillDirectRequest {
        session_id: session.session_id.clone(),
        skill_name: "animation-cli".to_owned(),
        expected_revision: 0,
        operator_source: SessionSkillOperatorSource::Api,
    })
    .await?;
    app.attach_session_skill_direct_for_test(AttachSessionSkillDirectRequest {
        session_id: session.session_id.clone(),
        skill_name: "symlink-skill".to_owned(),
        expected_revision: 1,
        operator_source: SessionSkillOperatorSource::Api,
    })
    .await?;

    let common = run_read_ref(&app, &session.session_id, "animation-cli", "references/common.md").await?;
    assert_eq!(common["contract_kind"], "skill_reference/v1");
    assert_eq!(
        common["content"],
        "Use anim --json pipeline status for read-only inspection.\n"
    );

    let missing = run_read_ref(&app, &session.session_id, "animation-cli", "references/production.md").await?;
    assert_eq!(missing["reason_code"], "skill.reference_not_allowed");
    assert!(missing["content"].is_null());

    let traversal = run_read_ref(&app, &session.session_id, "animation-cli", "../secrets.txt").await?;
    assert_eq!(traversal["state"], "degraded");
    assert_eq!(traversal["reason_code"], "skill.reference_invalid_request");

    let script = run_read_ref(&app, &session.session_id, "animation-cli", "scripts/hack.sh").await?;
    assert_eq!(script["state"], "degraded");
    assert_eq!(script["reason_code"], "skill.reference_not_allowed");

    if symlink_created {
        let escaped = run_read_ref(&app, &session.session_id, "symlink-skill", "references/escape.md").await?;
        assert_eq!(escaped["state"], "degraded");
        assert_eq!(escaped["reason_code"], "skill.reference_not_allowed");
        assert!(!escaped.to_string().contains("SKILL_SECRET_DO_NOT_LEAK"));

        // Replace an attached, pre-scanned reference file with a symlink post-attach to test TOCTOU block.
        std::fs::remove_file(&toctou_path)?;
        #[cfg(unix)]
        let swapped = std::os::unix::fs::symlink(&target, &toctou_path).is_ok();
        #[cfg(windows)]
        let swapped = std::os::windows::fs::symlink_file(&target, &toctou_path).is_ok();
        assert!(swapped);
        let toctou = run_read_ref(&app, &session.session_id, "animation-cli", "references/toctou.md").await?;
        assert_eq!(toctou["state"], "degraded");
        // The new package identity fails the attachment check before reference I/O.
        assert_eq!(toctou["reason_code"], "skill.reference_not_allowed");
        assert!(!toctou.to_string().contains("SKILL_SECRET_DO_NOT_LEAK"));
    }
    Ok(())
}

#[tokio::test]
async fn e2e_skill_reference_animation_contract_layout_reads_allowlisted_and_rejects_other_root_files(
) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let skills_root = dir.path().join("skills");
    let pkg_dir = skills_root.join("quality-reviewer");
    std::fs::create_dir_all(&pkg_dir)?;
    std::fs::write(
        pkg_dir.join("SKILL.md"),
        "---\nname: quality-reviewer\ndescription: Review shots\nversion: 0.8.0\ncategory: production\n---\n\nRead [input](input.schema.json), [output](output.schema.json) and [examples](examples.json).\n",
    )?;
    let contract_files = [
        (
            "input.schema.json",
            r#"{"type":"object","properties":{"shot":{"type":"string"}}}"#,
        ),
        (
            "output.schema.json",
            r#"{"type":"object","required":["verdict"]}"#,
        ),
        ("examples.json", r#"[{"id":"ex1","verdict":"pass"}]"#),
    ];
    for (path, content) in contract_files {
        std::fs::write(pkg_dir.join(path), content)?;
    }
    for (path, content) in [
        (".env", "SECRET=1"),
        ("secret.json", r#"{"token":"do-not-leak"}"#),
        ("run.ps1", "Write-Host hi"),
    ] {
        std::fs::write(pkg_dir.join(path), content)?;
    }

    let app = build_personal_native_app_with_store(
        &dir.path().join("runtime.sqlite3"),
        &dir.path().join("profile"),
        &dir.path().join("workspace"),
        Some(&skills_root),
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let session = app.session().start_session().await?;
    app.attach_session_skill_direct_for_test(AttachSessionSkillDirectRequest {
        session_id: session.session_id.clone(),
        skill_name: "quality-reviewer".to_owned(),
        expected_revision: 0,
        operator_source: SessionSkillOperatorSource::Api,
    })
    .await?;

    for (path, content) in contract_files {
        let read = run_read_ref(&app, &session.session_id, "quality-reviewer", path).await?;
        assert_eq!(read["contract_kind"], "skill_reference/v1");
        assert_eq!(read["kind"], "reference");
        assert_eq!(read["relative_path"], path);
        assert_eq!(read["content"], content);
        assert_eq!(
            read["content_digest"],
            format!("sha256:{:x}", Sha256::digest(content.as_bytes()))
        );
        assert_eq!(read["truncated"], false);
    }

    for path in [".env", "secret.json", "run.ps1"] {
        let denied = run_read_ref(&app, &session.session_id, "quality-reviewer", path).await?;
        assert_eq!(denied["state"], "degraded", "path={path}");
        assert_eq!(
            denied["reason_code"], "skill.reference_not_allowed",
            "path={path}"
        );
        assert!(!denied.to_string().contains("do-not-leak"), "path={path}");
    }

    // Removing a scanned contract invalidates the attachment content identity;
    // the re-read must fail closed without serving stale or other content.
    std::fs::remove_file(pkg_dir.join("output.schema.json"))?;
    let missing =
        run_read_ref(&app, &session.session_id, "quality-reviewer", "output.schema.json").await?;
    assert_eq!(missing["state"], "degraded");
    assert_eq!(missing["reason_code"], "skill.reference_not_allowed");
    assert!(missing["content"].is_null());
    Ok(())
}

async fn run_read_ref(
    app: &ZenAgentApp,
    session_id: &str,
    skill: &str,
    relative_path: &str,
) -> Result<Value> {
    let prompt = format!(
        "tool:skill.read_reference {}",
        json!({"skill_name": skill, "relative_path": relative_path})
    );
    let sub = Box::pin(app.session().submit_prompt_from_ingress(
        SubmitPromptInput {
            session_id: session_id.to_owned(),
            turn_id: None,
            prompt_text: prompt,
            skill_names: vec![],
        },
        local_ingress(),
    ))
    .await?;
    let events = app.session().list_runtime_events_after(session_id.to_owned(), 0).await?;
    let completed = events
        .into_iter()
        .rev()
        .find(|e| {
            e.event_kind == "ToolCallCompleted"
                && serde_json::from_str::<ToolCallCompletedPayload>(&e.payload_json)
                    .is_ok_and(|p| p.task_id == sub.task_id && p.tool_name == "skill.read_reference")
        })
        .expect("skill.read_reference ToolCallCompleted");
    let payload: ToolCallCompletedPayload = serde_json::from_str(&completed.payload_json)?;
    Ok(serde_json::from_str(&payload.output_json)?)
}


#[derive(Clone, Default)]
struct RecordingToolsModel {
    captured_tools: Arc<Mutex<Vec<Vec<ToolSpec>>>>,
    captured_child_tools: Arc<Mutex<Vec<Vec<ToolSpec>>>>,
    spawn_once: Arc<Mutex<bool>>,
}

#[async_trait]
impl ChatModelPort for RecordingToolsModel {
    fn supports_tools(&self) -> bool {
        true
    }

    fn supports_bounded_attempts(&self) -> bool {
        true
    }

    fn max_context_units(&self) -> Option<u32> {
        Some(131_072)
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        _attempt: &ModelAttemptContext,
        _max_output_tokens: u32,
    ) -> Result<ChatCompletionWithUsage> {
        Ok(ChatCompletionWithUsage {
            completion: self.complete(request).await?,
            usage: None,
        })
    }

    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.captured_tools
            .lock()
            .unwrap()
            .push(request.tools.clone());
        if request
            .messages
            .first()
            .is_some_and(|m| m.content.contains("Perform the delegated read-only task"))
        {
            self.captured_child_tools
                .lock()
                .unwrap()
                .push(request.tools.clone());
        }
        let has_spawn_tool = request.tools.iter().any(|t| t.name == "native.agent.spawn");
        if has_spawn_tool && *self.spawn_once.lock().unwrap() {
            *self.spawn_once.lock().unwrap() = false;
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "spawn-1".to_owned(),
                        tool_name: "native.agent.spawn".to_owned(),
                        arguments_json: json!({
                            "title": "readonly check",
                            "task": "Inspect read-only workspace state",
                            "context": "",
                            "preset": "readonly"
                        })
                        .to_string(),
                    }],
                },
            });
        }
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("done"),
            },
        })
    }
}

#[tokio::test]
async fn e2e_boundary_isolation_team_docker_origin_subagent_plan_mode() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    std::fs::create_dir_all(&bin_dir)?;
    let exe_path = copy_fake_anim(&bin_dir, "anim");
    let exe_sha = sha256_file_hex(&exe_path);

    let profile_dir = dir.path().join("profile");
    std::fs::create_dir_all(&profile_dir)?;
    let toml_text = format!(
        "{}\n{}",
        anim_program_entry_toml(
            "anim",
            "Boundary Anim CLI",
            &exe_path,
            &exe_sha,
            None,
            true,
            true,
            false,
            32 * 1024 * 1024,
        ),
        exit_codes_toml()
    );
    std::fs::write(profile_dir.join("programs.toml"), toml_text)?;

    let ingress = local_ingress();

    // 1. Team edition denies native.program.run with `program.team_edition_denied`.
    {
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
        let s = team_app.session().start_session().await?;
        let (_, _, out, err) = run_fixed_program_with_ingress(
            &team_app,
            &s.session_id,
            ingress.clone(),
            "anim",
            vec!["doctor"],
            None,
        )
        .await?;
        assert!(
            format!("{out:?} {err}").contains("program.team_edition_denied"),
            "{out:?} {err}"
        );
    }

    // 2. Non-native / no native backend rejects with `program.backend_unsupported`.
    {
        let non_native_db = dir.path().join("non-native.sqlite3");
        let non_native_url =
            format!("sqlite://{}", non_native_db.to_string_lossy().replace('\\', "/"));
        let non_native_app = RuntimeBuilder::sqlite_defaults()
            .with_database_url(non_native_url)
            .with_workspace_root(dir.path().join("non-native-ws"))
            .build()
            .await?;
        let s = non_native_app.session().start_session().await?;
        let (_, _, out, err) = run_fixed_program_with_ingress(
            &non_native_app,
            &s.session_id,
            ingress.clone(),
            "anim",
            vec!["doctor"],
            None,
        )
        .await?;
        assert!(
            format!("{out:?} {err}").contains("program.backend_unsupported"),
            "{out:?} {err}"
        );
    }

    // 3. Origin matrix: Scheduler/Channel/Unclassified -> program.origin_denied; RemoteHttp -> remote.tool.not_allowed; ACP -> Once-only.
    {
        let db_path = dir.path().join("origin.sqlite3");
        let app = build_personal_native_app_with_store(
            &db_path,
            &profile_dir,
            &dir.path().join("origin-ws"),
            None,
            InMemoryProtectedSecretBackend::default(),
        )
        .await?;
        for (denied_ingress, expected_reason) in [
            (TrustedIngressContext::scheduler(), "program.origin_denied"),
            (TrustedIngressContext::channel(), "program.origin_denied"),
            (
                TrustedIngressContext::unclassified_control_plane(),
                "program.origin_denied",
            ),
            (TrustedIngressContext::remote_http(), "remote.tool.not_allowed"),
        ] {
            let s = app.session().start_session().await?;
            let (_, _, out, err) = run_fixed_program_with_ingress(
                &app,
                &s.session_id,
                denied_ingress,
                "anim",
                vec!["doctor"],
                None,
            )
            .await?;
            assert!(
                format!("{out:?} {err}").contains(expected_reason),
                "expected {expected_reason}, got {out:?} {err}"
            );
        }

        // Positive ACP admission: Once approval is permitted, Session scope is not offered.
        let acp_session = app.session().start_session().await?;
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
        let acp_req_id = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if let Some(snap) = app.task().get_task(acp_submit.task_id.clone()).await? {
                    if snap.lifecycle_state == "WAITING_APPROVAL" {
                        break Ok::<_, anyhow::Error>(
                            snap.latest_approval_request_id
                                .expect("ACP approval request id"),
                        );
                    }
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .context("ACP fixed_program approval wait timed out")??;
        let acp_req = app
            .task()
            .get_approval_request(acp_req_id.clone())
            .await?
            .expect("ACP approval request");
        let acp_sandbox = acp_req.sandbox_approval.expect("ACP sandbox approval");
        assert_eq!(acp_sandbox.requested_scope, ApprovalScope::Once);
        assert!(!acp_sandbox.legal_scopes.contains(&ApprovalScope::Session));
        Box::pin(app.task().respond_approval_from_ingress(
            acp_req_id,
            "approve".to_owned(),
            "acp once approve".to_owned(),
            RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::Once),
                ..Default::default()
            },
            TrustedIngressContext::acp_bridge(),
        ))
        .await?;
        let acp_events = app
            .session()
            .list_runtime_events_after(acp_session.session_id, 0)
            .await?;
        assert!(acp_events.iter().any(|ev| {
            ev.event_kind == "ToolCallCompleted"
                && serde_json::from_str::<ToolCallCompletedPayload>(&ev.payload_json).is_ok_and(
                    |p| p.task_id == acp_submit.task_id
                        && serde_json::from_str::<Value>(&p.output_json)
                            .is_ok_and(|v| v["outcome"] == "succeeded"),
                )
        }));
    }

    // 4. Plan Mode hides `native.program.run` from model tools and blocks execution.
    {
        let db_path = dir.path().join("plan.sqlite3");
        let plan_ws = dir.path().join("plan-ws");
        std::fs::create_dir_all(&plan_ws)?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db_path, ttl).await?;
        let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
        let model = RecordingToolsModel::default();
        let app = Box::pin(
            RuntimeBuilder::sqlite_defaults()
                .with_database_url(db_url)
                .with_sqlite_runtime_state_store(store)
                .with_workspace_root(plan_ws)
                .with_plan_mode_default(true)
                .with_sandbox_runtime_bootstrap(SandboxRuntimeBootstrapConfig {
                    profile_dir: profile_dir.clone(),
                    sandbox: SandboxProfileConfig::default_personal_native(),
                    approval: ApprovalProfileConfig::default_personal_supervised(),
                })
                .build_with_chat_model(model.clone()),
        )
        .await?;
        let s = app.session().start_session().await?;
        app.session()
            .submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id: s.session_id.clone(),
                    turn_id: None,
                    prompt_text: "inspect available tools".to_owned(),
                    skill_names: vec![],
                },
                ingress.clone(),
            )
            .await?;
        {
            let tools = model.captured_tools.lock().unwrap();
            assert!(!tools.is_empty());
            assert!(!tools[0].is_empty());
            assert!(tools[0].iter().all(|t| t.name != "native.program.run"));
        }
        let (_, _, out, err) = run_fixed_program_with_ingress(
            &app,
            &s.session_id,
            ingress.clone(),
            "anim",
            vec!["doctor"],
            None,
        )
        .await?;
        assert!(
            format!("{out:?} {err}").contains("plan_mode.mutation_blocked"),
            "{out:?} {err}"
        );
    }

    // 5. Subagent toolset omits `native.program.run`.
    {
        let db_path = dir.path().join("subagent.sqlite3");
        let subagent_ws = dir.path().join("subagent-ws");
        std::fs::create_dir_all(&subagent_ws)?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db_path, ttl).await?;
        let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
        let sub_config = SubagentProfileConfig {
            enabled: true,
            ..Default::default()
        };
        let model = RecordingToolsModel {
            captured_tools: Arc::new(Mutex::new(Vec::new())),
            captured_child_tools: Arc::new(Mutex::new(Vec::new())),
            spawn_once: Arc::new(Mutex::new(true)),
        };
        let app = Box::pin(
            RuntimeBuilder::sqlite_defaults()
                .with_database_url(db_url.clone())
                .with_sqlite_runtime_state_store(store.clone())
                .with_workspace_root(subagent_ws)
                .with_subagents(sub_config.clone())
                .with_sandbox_runtime_bootstrap(SandboxRuntimeBootstrapConfig {
                    profile_dir: profile_dir.clone(),
                    sandbox: SandboxProfileConfig::default_personal_native(),
                    approval: ApprovalProfileConfig::default_personal_supervised(),
                })
                .build_with_chat_model(model.clone()),
        )
        .await?;
        let s = app.session().start_session().await?;
        let spawn_ingress = ingress.clone().with_readonly_subagents()?;
        let parent_app = app.clone();
        let sid = s.session_id.clone();
        let parent_handle = tokio::spawn(async move {
            parent_app
                .session()
                .submit_prompt_from_ingress(
                    SubmitPromptInput {
                        session_id: sid,
                        turn_id: None,
                        prompt_text: "spawn readonly subagent".to_owned(),
                        skill_names: vec![],
                    },
                    spawn_ingress,
                )
                .await
        });

        let mut db = SqliteConnection::connect_with(
            &SqliteConnectOptions::new().filename(db_path.join("runtime-v0200.sqlite3")),
        )
        .await?;
        let plan_id: String = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if let Some(id) = sqlx::query_scalar(
                    "SELECT plan_id FROM delegated_task_plans WHERE state='drafted' LIMIT 1",
                )
                .fetch_optional(&mut db)
                .await?
                {
                    break Ok::<_, sqlx::Error>(id);
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .context("expected drafted subagent plan")??;

        app.review_subagent_plan(ReviewDelegatedPlan {
            plan_id: zen_agent_domain::DelegatedTaskPlanId(Uuid::parse_str(&plan_id)?),
            session_id: zen_agent_domain::SessionId(Uuid::parse_str(&s.session_id)?),
            owner_id: Uuid::nil(),
            decision: DelegatedTaskPlanDecision::Approve,
            review_reason: "e2e readonly subagent".to_owned(),
            now: time::OffsetDateTime::now_utc(),
        })
        .await?;

        let lease = SubagentRunStorePort::claim_child(
            &store,
            ClaimChild {
                worker: Uuid::new_v4(),
                now: time::OffsetDateTime::now_utc(),
                max_running: 1,
                lease_secs: u32::try_from(sub_config.lease_secs)?,
            },
        )
        .await?
        .context("expected claimable subagent child")?;
        let _child_state = app
            .execute_delegated_child(&store, lease, &sub_config, CancellationToken::new())
            .await?;
        let _ = parent_handle.await;

        let child_captured = model.captured_child_tools.lock().unwrap();
        assert!(
            !child_captured.is_empty(),
            "expected at least one delegated child model turn"
        );
        for child_tools in child_captured.iter() {
            assert!(
                !child_tools.is_empty(),
                "subagent readonly toolset should expose readonly tools"
            );
            assert!(
                child_tools.iter().all(|t| t.name != "native.program.run"),
                "subagent toolset must exclude native.program.run"
            );
        }
    }

    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn e2e_linux_large_file_write_under_32mib_fsize() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin_dir = dir.path().join("bin");
    let workspace = dir.path().join("workspace");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&workspace)?;
    let exe_path = copy_fake_anim(&bin_dir, "anim");
    let exe_sha = sha256_file_hex(&exe_path);

    let profile_dir = dir.path().join("profile");
    std::fs::create_dir_all(&profile_dir)?;
    let toml_text = format!(
        "{}\n{}",
        anim_program_entry_toml(
            "anim",
            "Large Write Anim",
            &exe_path,
            &exe_sha,
            None,
            true,
            true,
            false,
            32 * 1024 * 1024,
        ),
        exit_codes_toml()
    );
    std::fs::write(profile_dir.join("programs.toml"), toml_text)?;

    let app = build_personal_native_app_with_store(
        &dir.path().join("runtime.sqlite3"),
        &profile_dir,
        &workspace,
        None,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let session = app.session().start_session().await?;
    let (_, _, output, err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        local_ingress(),
        "anim",
        vec!["big-write", "big.bin"],
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(err.is_empty(), "{err}");
    let out = output.expect("big-write output");
    assert_eq!(out["outcome"], "succeeded");
    assert_eq!(out["exit_code"], 0);
    let meta = std::fs::metadata(workspace.join("big.bin"))?;
    assert_eq!(meta.len(), 18 * 1024 * 1024);
    Ok(())
}


#[cfg(target_os = "linux")]
#[derive(Clone)]
struct M1RealModel {
    provider: zen_agent_adapters::OpenAiCompatibleChatModel,
    decision: Arc<Mutex<Option<M1Decision>>>,
}

#[cfg(target_os = "linux")]
#[derive(Clone)]
struct M1Decision {
    pipeline_id: String,
    status: Value,
    recovery_rules: String,
    proposed: Option<ModelToolCall>,
    final_report: Option<String>,
}

#[cfg(target_os = "linux")]
#[async_trait]
impl ChatModelPort for M1RealModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let decision = self.decision.lock().unwrap().clone();
        let Some(decision) = decision else {
            return StubChatModel.complete(request).await;
        };
        let tool = request.tools.into_iter()
            .find(|tool| tool.name == "native.program.run" || tool.name.starts_with("native_program_run__"))
            .context("Zen did not expose the registered fixed program tool")?;
        let zen_tool_name = tool.name.clone();
        let mut provider_tool = tool;
        provider_tool.name = "run_registered_program".into();
        provider_tool.description = "Run an allowlisted Animation CLI read. The project, identity, endpoint and workspace are already bound. Provide the command as argv without project, identity or context overrides.".into();
        provider_tool.input_schema.raw_json_schema = Some(json!({
            "type": "object",
            "properties": {
                "program_id": {"type": "string", "enum": ["anim"]},
                "argv": {"type": "array", "items": {"type": "string"}}
            },
            "required": ["program_id", "argv"],
            "additionalProperties": false
        }));
        // This opt-in validation sends only the synthetic status, the resulting
        // receipt projection and the fixed program tool schema to the provider.
        let mut messages = vec![
            ModelMessage::system(format!(
                "你在一个只读 Animation 工作区。每个原操作只查询一次，每轮最多调用一个只读工具。已有状态回执来自刚完成的查询。项目已绑定，禁止附加项目覆盖参数。若查证仍未解决，报告阻塞代码和未解决数量，然后停止。
已加载的技能引用节选：
{}",
                decision.recovery_rules
            )),
            ModelMessage::user(format!("状态已查过。上次制作启动的回执丢了，请先查清原操作是否有结果，再告诉我卡在哪里。
已有机器回执 {}", decision.status)),
        ];
        if let Some(mut call) = decision.proposed.clone() {
            let receipt = request.messages.iter().rev()
                .filter_map(|message| serde_json::from_str::<Value>(&message.content).ok())
                .find(|value| value["subcommand"] == "pipeline reconcile")
                .context("Zen did not return the original reconcile receipt to the model")?;
            call.tool_name = provider_tool.name.clone();
            let call_id = call.tool_call_id.clone();
            messages.push(ModelMessage::assistant_tool_calls(vec![call]));
            messages.push(ModelMessage::tool(call_id, Some(provider_tool.name.clone()), json!({
                "exitCode": receipt["exit_code"],
                "pipelineId": receipt["envelope"]["data"]["pipelineId"],
                "unresolved": receipt["envelope"]["data"]["unresolved"],
                "firstBlocker": receipt["envelope"]["firstBlocker"],
                "nextRead": receipt["next_read"],
            }).to_string()));
        }

        let route = zen_agent_ports::ModelRouteDescriptor::from_metadata(self.provider.capability_metadata());
        let attempt = ModelAttemptContext::for_route("m1", "m1", 1, 1, None, &route);
        let mut response = self.provider.complete_bounded_attempt(
            ChatCompletionRequest { messages, tools: vec![provider_tool] },
            &attempt,
            512,
        ).await?;
        println!("provider usage {:?}", response.usage);
        let mut state = self.decision.lock().unwrap();
        let current = state.as_mut().context("M1 model validation state missing")?;
        match (&mut response.completion.outcome, decision.proposed.is_some()) {
            (ChatCompletionOutcome::ToolCalls { tool_calls }, false) => {
                let [call] = tool_calls.as_mut_slice() else {
                    anyhow::bail!("expected one model-selected read, got {}", tool_calls.len());
                };
                let args: Value = serde_json::from_str(&call.arguments_json)?;
                anyhow::ensure!(
                    call.tool_name == "run_registered_program" && args == json!({
                        "program_id": "anim",
                        "argv": ["pipeline", "reconcile", decision.pipeline_id]
                    }),
                    "real model proposed a different command: {args}"
                );
                call.tool_name = zen_tool_name;
                current.proposed = Some(call.clone());
            }
            (ChatCompletionOutcome::FinalAssistantMessage { assistant_message }, true) => {
                current.final_report = Some(assistant_message.content.clone());
            }
            _ => anyhow::bail!("real model did not choose one read and then stop"),
        }
        Ok(response.completion)
    }
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a real Animation CLI binary and a loopback client-info fixture"]
fn e2e_linux_real_anim_binds_trusted_context() -> Result<()> {
    std::thread::Builder::new()
        .name("animation-read-only-session".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(Box::pin(linux_real_anim_binds_trusted_context()))
        })?
        .join()
        .map_err(|_| anyhow::anyhow!("Animation CLI integration test thread panicked"))?
}

#[cfg(target_os = "linux")]
async fn linux_real_anim_binds_trusted_context() -> Result<()> {
    let supplied_binary = std::env::var_os("ZEN_E2E_ANIM_BINARY")
        .context("set ZEN_E2E_ANIM_BINARY to a built Animation CLI binary")?;
    let endpoint = std::env::var("ZEN_E2E_ANIM_ENDPOINT")
        .context("set ZEN_E2E_ANIM_ENDPOINT to a loopback client-info fixture")?;
    let url = url::Url::parse(&endpoint)?;
    anyhow::ensure!(
        url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.port().is_some()
            && url.path() == "/"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "use a dedicated loopback HTTP fixture"
    );
    let expected_exit = std::env::var("ZEN_E2E_ANIM_DOCTOR_EXIT")
        .unwrap_or_else(|_| "0".into())
        .parse::<i32>()?;

    let dir = tempfile::tempdir()?;
    let bin = dir.path().join("程序 路径");
    let config = dir.path().join("可信 配置");
    let profile = dir.path().join("zen");
    let fixture_workspace = dir.path().join("动画 工程");
    let live = std::env::var("ZEN_E2E_ANIM_PROJECT").ok();
    let workspace = match live {
        Some(_) => PathBuf::from(std::env::var("ZEN_E2E_ANIM_WORKSPACE")?).canonicalize()?,
        None => fixture_workspace.clone(),
    };
    for path in [&bin, &config, &profile, &fixture_workspace] {
        std::fs::create_dir(path)?;
    }
    let anim = bin.join("anim");
    std::fs::copy(supplied_binary, &anim)?;
    let digest = sha256_file_hex(&anim);
    let actor =
        std::env::var("ZEN_E2E_ANIM_ACTOR").unwrap_or_else(|_| "m1-fixture-operator".into());
    let context_id = if live.is_some() { "default" } else { "m1" };
    let bound_project = live
        .as_ref()
        .map(|p| format!("ANIMATION_CLI_PROJECT = {}", toml_str(p)))
        .unwrap_or_default();
    let token = "m1-fixture-secret";
    std::fs::write(
        config.join("contexts.json"),
        serde_json::to_vec(&json!({
            "active": context_id,
            "contexts": {(context_id): {
                "id": context_id,
                "name": context_id,
                "endpoint": endpoint,
                "actorRef": "M1_FIXTURE_ACTOR",
                "tokenRef": "M1_FIXTURE_TOKEN"
            }}
        }))?,
    )?;
    let endpoint_port = url.port().unwrap();
    let registration = format!(
        r#"
[programs.anim]
executable = {}
executable_sha256 = "{}"
cwd_relative = "."
allowed_origins = ["local_interactive"]
config_dir = {}
timeout_secs = 30
max_output_bytes = 262144
offload_large_output = true
output_inline_budget_bytes = 4096
max_stdin_bytes = 0
prepend_args = ["--json", "--non-interactive"]
denied_flags = ["--endpoint", "--actor", "--context", "--config-dir", "--token", "--allow-insecure", "--insecure", "--api-key", "--password", "--project", "--batch"]
network = ["127.0.0.1:{endpoint_port}"]
read_session_grant_allowed = true

[programs.anim.env]
ANIMATION_CLI_CONFIG_DIR = "{{config_dir}}"
{bound_project}

[programs.anim.secret_env]
M1_FIXTURE_ACTOR = "animation.m1.actor"
M1_FIXTURE_TOKEN = "animation.m1.token"

[programs.anim.subcommands]
"doctor" = "read"
"schema" = "read"
"project show" = "read"
"pipeline status" = "read"
"pipeline reconcile" = "read"

[programs.anim.contract]
envelope_mode = "json_envelope"
schema_version_pointer = "/schemaVersion"
expected_schema_version = "animation.cli.result/v1"
status_pointer = "/status"
data_pointer = "/data"
blocker_pointer = "/firstBlocker"
error_pointer = "/error"
next_actions_pointer = "/nextActions"

{}
"#,
        toml_str(anim.to_str().unwrap()),
        digest,
        toml_str(config.to_str().unwrap()),
        exit_codes_toml()
    );
    let escaped_workspace = fixture_workspace.join("escape");
    if live.is_none() {
        std::os::unix::fs::symlink(&config, &escaped_workspace)?;
    }
    let escape_registration = registration
        .replace("[programs.anim", "[programs.anim-escape")
        .replace(r#"cwd_relative = ".""#, r#"cwd_relative = "escape""#);
    std::fs::write(
        profile.join("programs.toml"),
        format!("{registration}\n{escape_registration}"),
    )?;
    let secrets = InMemoryProtectedSecretBackend::default();
    let resolver = ProtectedProgramSecretResolver::new(secrets.clone());
    resolver.store_secret("animation.m1.actor", &actor).await?;
    resolver.store_secret("animation.m1.token", token).await?;
    let skills_root = if let Some(source) = std::env::var_os("ZEN_E2E_ANIM_SKILLS") {
        let source = PathBuf::from(source).join("animation-cli");
        let root = dir.path().join("skills");
        let package = root.join("animation-cli");
        std::fs::create_dir_all(package.join("references"))?;
        std::fs::copy(source.join("SKILL.md"), package.join("SKILL.md"))?;
        for file in std::fs::read_dir(source.join("references"))? {
            let file = file?;
            if file.file_type()?.is_file() && file.path().extension().is_some_and(|ext| ext == "md") {
                std::fs::copy(file.path(), package.join("references").join(file.file_name()))?;
            }
        }
        Some(root)
    } else {
        None
    };
    let db = dir.path().join("runtime.sqlite3");
    let real_model = if std::env::var_os("ZEN_E2E_ANIM_REAL_MODEL").is_some() {
        anyhow::ensure!(live.as_deref() == Some("p1") && std::env::var_os("ZEN_E2E_ANIM_RECONCILE").is_some(),
                        "real model opt-in requires the synthetic production recovery fixture");
        Some(M1RealModel {
            provider: zen_agent_adapters::OpenAiCompatibleChatModel::new(
                "https://api.siliconflow.cn/v1".into(), "deepseek-ai/DeepSeek-V4.1-Flash".into(),
                std::env::var("SILICONFLOW_API_KEY").context("configured provider credential unavailable")?,
                Duration::from_secs(60),
            )?,
            decision: Arc::new(Mutex::new(None)),
        })
    } else {
        None
    };
    let app = if let Some(model) = real_model.clone() {
        build_personal_native_app_with_model(&db, &profile, &workspace, skills_root.as_deref(), secrets, model).await?
    } else {
        build_personal_native_app_with_store(&db, &profile, &workspace, skills_root.as_deref(), secrets).await?
    };
    let registry = app.list_registered_programs().await?;
    assert!(
        registry.diagnostics.is_empty(),
        "{:?}",
        registry.diagnostics
    );
    let registered = &registry.programs["anim"];
    assert_eq!(registered.executable, anim.to_str().unwrap());
    assert_eq!(registered.executable_sha256.as_str(), digest);
    assert_eq!(registered.config_dir.as_deref(), config.to_str());
    assert!(registry.programs.contains_key("anim-escape"));

    let session = app.session().start_session().await?;
    let ingress = local_ingress();
    let (submitted, _, output, err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim",
        vec!["doctor"],
        Some(ApprovalScope::Session),
    )
    .await?;
    assert!(err.is_empty(), "{err}");
    let approval_id = submitted
        .unwrap()
        .approval_request_id
        .expect("first invocation requires approval");
    let approval = app
        .task()
        .get_approval_request(approval_id)
        .await?
        .expect("approval record");
    let approval = approval.sandbox_approval.expect("sandbox approval");
    assert_eq!(approval.backend, BackendKind::LinuxNative);
    let approval_json = approval.execution_summary.argument_shape_json;
    let approval_args: Value = serde_json::from_str(&approval_json)?;
    assert_eq!(approval_args["cwd"], workspace.to_str().unwrap());
    assert_eq!(
        approval_args["network"],
        format!("127.0.0.1:{endpoint_port}")
    );
    assert_eq!(
        approval_args["argv"],
        json!([
            anim.to_str().unwrap(),
            "--json",
            "--non-interactive",
            "doctor"
        ])
    );
    assert!(!approval_json.contains(token) && !approval_json.contains(&actor));
    let output = output.expect("real doctor tool result");
    assert_eq!(output["contract_kind"], "fixed_program_result/v1");
    assert_eq!(output["program_id"], "anim");
    assert_eq!(output["exit_code"], expected_exit, "{output}");
    assert_eq!(
        output["envelope"]["schemaVersion"],
        "animation.cli.result/v1"
    );
    if expected_exit == 7 {
        assert!(output["envelope"]["data"]["clientInfo"].is_null());
        return Ok(());
    }
    let info = &output["envelope"]["data"]["clientInfo"];
    assert_eq!(info["schemaVersion"], "animation.cli.client-info/v1");
    assert_eq!(info["contract"]["package"], "animation.v1");
    assert_eq!(
        info["contract"]["schemaVersion"],
        "animation.control.contract/v1"
    );
    if expected_exit == 3 {
        assert_eq!(info["preflight"]["actorAuthorized"], "forbidden");
        return Ok(());
    }
    assert_eq!(info["preflight"]["actorAuthorized"], "authorized");
    assert!(!output["envelope"]["data"]["blockers"]
        .as_array()
        .unwrap()
        .is_empty());
    println!(
        "doctor receipt {}",
        json!({
            "exitCode": expected_exit, "runId": output["run_id"],
            "projectId": output["envelope"]["context"]["projectId"],
            "blockers": output["envelope"]["data"]["blockers"],
            "firstBlocker": output["envelope"]["firstBlocker"],
        })
    );
    assert!(output["envelope"]["data"]["blockers"].is_array());
    assert_eq!(output["envelope"]["data"]["directories"]["config"], true);

    let (submitted, _, output, err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim",
        vec!["schema", "--command", "pipeline run"],
        Some(ApprovalScope::Once),
    )
    .await?;
    assert!(err.is_empty(), "{err}");
    assert!(submitted.is_some());
    let output = output.expect("real schema tool result");
    assert_eq!(output["exit_code"], 0, "{output}");
    assert_eq!(output["envelope"]["data"]["commandPath"], "pipeline run");
    for flag in [
        "--endpoint",
        "--actor",
        "--context",
        "--config-dir",
        "--token",
        "--project",
        "--batch",
    ] {
        let argv = format!("{flag}=untrusted");
        let (submitted, _, output, err) = run_fixed_program_with_ingress(
            &app,
            &session.session_id,
            ingress.clone(),
            "anim",
            vec!["doctor", &argv],
            None,
        )
        .await?;
        assert!(submitted.is_none() || submitted.unwrap().approval_request_id.is_none());
        assert!(
            format!("{output:?} {err}").contains("program.flag_denied"),
            "{err} {output:?}"
        );
    }
    let (_, _, output, err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim",
        vec!["shot", "generate"],
        None,
    )
    .await?;
    let denied = format!("{output:?} {err}");
    assert!(denied.contains("program.subcommand_unknown"), "{denied}");
    if let Some(project) = live {
        let pipeline = std::env::var("ZEN_E2E_ANIM_PIPELINE")?;
        let mut reads = Vec::new();
        for argv in [
            vec!["project", "show"],
            vec!["pipeline", "status", &pipeline],
        ] {
            let (_, _, output, err) = run_fixed_program_with_ingress(
                &app,
                &session.session_id,
                ingress.clone(),
                "anim",
                argv,
                Some(ApprovalScope::Once),
            )
            .await?;
            assert!(err.is_empty(), "{err}");
            let output = output.expect("real project or pipeline tool result");
            assert_eq!(output["exit_code"], 0, "{output}");
            assert_eq!(output["stdout_truncated"], false);
            assert_eq!(
                output["envelope"]["schemaVersion"],
                "animation.cli.result/v1"
            );
            assert_eq!(output["envelope"]["data"]["projectId"], project);
            reads.push(output);
        }
        assert!(reads[0]["envelope"]["data"]["version"].is_number());
        assert_eq!(reads[1]["envelope"]["data"]["pipelineId"], pipeline);
        assert_eq!(reads[1]["envelope"]["context"]["projectId"], project);
        for field in ["stage", "completedThrough"] {
            assert_eq!(
                reads[1]["envelope"]["data"][field],
                reads[1]["envelope"]["context"][field]
            );
        }
        for output in &reads {
            let envelope = &output["envelope"];
            for field in [
                "schemaVersion",
                "command",
                "status",
                "context",
                "data",
                "firstBlocker",
                "error",
                "nextActions",
            ] {
                assert!(envelope.get(field).is_some(), "missing {field}");
            }
            println!(
                "read receipt {}",
                json!({
                    "runId": output["run_id"], "exitCode": output["exit_code"],
                    "command": envelope["command"], "status": envelope["status"],
                    "projectId": envelope["data"]["projectId"], "version": envelope["data"]["version"],
                    "pipelineId": envelope["data"]["pipelineId"], "stage": envelope["context"]["stage"],
                    "completedThrough": envelope["context"]["completedThrough"], "firstBlocker": envelope["firstBlocker"],
                })
            );
        }
        if let Some(skills_root) = skills_root {
            app.attach_session_skill_direct_for_test(AttachSessionSkillDirectRequest {
                session_id: session.session_id.clone(),
                skill_name: "animation-cli".to_owned(),
                expected_revision: 0,
                operator_source: SessionSkillOperatorSource::Api,
            }).await?;
            let package = skills_root.join("animation-cli");
            let manifest_digest = sha256_file_hex(&package.join("SKILL.md"));
            let mut recovery_rules = None;
            for path in ["references/common.md", "references/production.md"] {
                let reference = run_read_ref(&app, &session.session_id, "animation-cli", path).await?;
                assert_eq!(reference["contract_kind"], "skill_reference/v1");
                let digest = sha256_file_hex(&package.join(path));
                assert_eq!(reference["content_digest"], digest, "{reference}");
                assert_eq!(reference["content"], std::fs::read_to_string(package.join(path))?);
                if path == "references/common.md" {
                    let body = reference["content"].as_str().context("common reference content")?;
                    recovery_rules = Some(body.lines().filter(|line| {
                        line.starts_with("For unknown8,") || line.starts_with("If reconcile reports unresolved")
                    }).collect::<Vec<_>>().join("\n"));
                }
                println!("skill receipt {}", json!({
                    "manifestDigest": manifest_digest, "path": path, "contentDigest": digest
                }));
            }
            if std::env::var_os("ZEN_E2E_ANIM_RECONCILE").is_some() {
                let status = &reads[1];
                assert_eq!(status["next_read"], "pipeline reconcile");
                let original_args = json!(["pipeline", "reconcile", pipeline]);
                assert!(status["envelope"]["nextActions"]
                    .as_array()
                    .is_some_and(|actions| actions.iter().any(|action| action["args"] == original_args)));

                let reply = if let Some(model) = &real_model {
                    let envelope = &status["envelope"];
                    *model.decision.lock().unwrap() = Some(M1Decision {
                        pipeline_id: pipeline.clone(),
                        status: json!({
                            "schemaVersion": envelope["schemaVersion"],
                            "command": envelope["command"],
                            "context": {"projectId": project, "stage": envelope["context"]["stage"]},
                            "data": {"pipelineId": pipeline},
                            "firstBlocker": envelope["firstBlocker"],
                            "nextActions": envelope["nextActions"],
                        }),
                        recovery_rules: recovery_rules.context("read-only recovery skill rules absent")?,
                        proposed: None,
                        final_report: None,
                    });
                    let prompt = Box::pin(app.session().submit_prompt_from_ingress(SubmitPromptInput {
                        session_id: session.session_id.clone(),
                        turn_id: None,
                        prompt_text: "状态已查过。上次制作启动的回执丢了，请先查清原操作是否有结果，再告诉我卡在哪里。".into(),
                        skill_names: vec![],
                    }, ingress.clone())).await?;
                    if let Some(approval_id) = prompt.approval_request_id {
                        Box::pin(app.task().respond_approval_from_ingress(
                            approval_id, "approve".into(), "approve the verified original read".into(),
                            RespondApprovalOptions::default(), ingress.clone(),
                        )).await?;
                    }
                    let decision = model.decision.lock().unwrap().take().context("missing model decision")?;
                    let report = decision.final_report.context("real model did not report the final blocker")?;
                    assert!(report.contains("original_operation_unresolved") && report.contains('1'), "{report}");
                    assert!(!report.contains("pipeline resume"), "write advice in a read-only report: {report}");
                    println!("model report {}", json!({"model": "deepseek-ai/DeepSeek-V4.1-Flash", "text": report}));
                    let events = app.session().list_runtime_events_after(session.session_id.clone(), 0).await?;
                    events.into_iter().rev().find_map(|event| {
                        if event.event_kind != "ToolCallCompleted" {
                            return None;
                        }
                        let payload: ToolCallCompletedPayload = serde_json::from_str(&event.payload_json).ok()?;
                        let result: Value = serde_json::from_str(&payload.output_json).ok()?;
                        (result["subcommand"] == "pipeline reconcile").then_some(result)
                    }).context("original pipeline reconcile did not run in Zen")?
                } else {
                    let (_, _, reply, err) = run_fixed_program_with_ingress(
                        &app, &session.session_id, ingress.clone(), "anim",
                        vec!["pipeline", "reconcile", &pipeline], Some(ApprovalScope::Once),
                    ).await?;
                    assert!(err.is_empty(), "{err}");
                    reply.expect("original pipeline reconcile receipt")
                };
                assert_eq!(reply["exit_code"], 0);
                assert_eq!(reply["stdout_truncated"], false);
                assert!(reply["next_read"].is_null(), "only a write was suggested");
                let envelope = &reply["envelope"];
                assert_eq!(envelope["context"]["projectId"], project);
                assert_eq!(envelope["data"]["pipelineId"], pipeline);
                assert_eq!(envelope["data"]["unresolved"], 1);
                assert_eq!(envelope["firstBlocker"]["code"], "original_operation_unresolved");
                println!("reconcile receipt {}", json!({
                    "runId": reply["run_id"],
                    "pipelineId": envelope["data"]["pipelineId"],
                    "unresolved": envelope["data"]["unresolved"],
                    "firstBlocker": envelope["firstBlocker"],
                    "nextRead": reply["next_read"],
                }));
            }
            let common = run_read_ref(&app, &session.session_id, "animation-cli", "references/common.md").await?;
            assert_eq!(common["content_digest"], sha256_file_hex(&package.join("references/common.md")));
            std::fs::remove_file(package.join("references/production.md"))?;
            let missing = run_read_ref(&app, &session.session_id, "animation-cli", "references/production.md").await?;
            assert_eq!(missing["reason_code"], "skill.reference_not_allowed");
            assert!(missing["content"].is_null());
            println!("skill denial {}", json!({
                "path": "references/production.md", "reasonCode": missing["reason_code"],
                "contentReturned": false, "repeatedCommonDigest": common["content_digest"]
            }));
        }
        return Ok(());
    }
    let (_, _, output, err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim-escape",
        vec!["doctor"],
        None,
    )
    .await?;
    let escaped = format!("{output:?} {err}");
    assert!(escaped.contains("program.cwd_escape"), "{escaped}");
    std::fs::remove_file(escaped_workspace)?;

    for decision in ["deny", "approve"] {
        let session = app.session().start_session().await?;
        let pending = Box::pin(app.session().submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session.session_id.clone(),
                turn_id: None,
                prompt_text: format!(
                    "tool:native.program.run {}",
                    json!({"program_id": "anim", "argv": ["doctor"]}),
                ),
                skill_names: vec![],
            },
            ingress.clone(),
        ))
        .await?;
        if decision == "approve" {
            use std::io::Write;

            let replacement = bin.join("replacement");
            std::fs::copy(&anim, &replacement)?;
            std::fs::OpenOptions::new()
                .append(true)
                .open(&replacement)?
                .write_all(b"replaced after approval request")?;
            std::fs::rename(replacement, &anim)?;
        }
        let response = Box::pin(
            app.task().respond_approval_from_ingress(
                pending
                    .approval_request_id
                    .expect("fresh session requires approval"),
                decision.to_owned(),
                "Linux binding regression".to_owned(),
                RespondApprovalOptions::default(),
                ingress.clone(),
            ),
        )
        .await;
        if decision == "deny" {
            assert_eq!(response?.approval_state, "DENIED");
        } else {
            let error = response.expect_err("replacement must block approval continuation");
            assert_eq!(error.to_string(), "execution.runtime_failed");
        }
    }
    assert_eq!(std::fs::read_dir(&workspace)?.count(), 0);
    Ok(())
}

#[cfg(windows)]
#[tokio::test]
async fn e2e_windows_cjk_space_path_and_junction_cwd_escape() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let base = dir.path().join("动画 工作 区");
    let bin_dir = base.join("可执行 目录");
    let workspace = base.join("workspace root");
    let config = base.join("配置 目录");
    let profile_dir = base.join("profile");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&workspace)?;
    std::fs::create_dir_all(&config)?;
    std::fs::create_dir_all(&profile_dir)?;
    let exe_path = copy_fake_anim(&bin_dir, "anim");
    let exe_sha = sha256_file_hex(&exe_path);

    let entry = anim_program_entry_toml(
        "anim",
        "CJK Space Anim",
        &exe_path,
        &exe_sha,
        Some(&config),
        true,
        true,
        false,
        32 * 1024 * 1024,
    )
    .replace(
        r#"denied_flags = ["--endpoint""#,
        r#"denied_flags = ["--project", "--endpoint""#,
    );
    let junction = workspace.join("escape");
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(&config)
        .status()?;
    anyhow::ensure!(status.success(), "failed to create Windows junction");
    struct JunctionGuard(std::path::PathBuf);
    impl Drop for JunctionGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir(&self.0);
        }
    }
    let _junction_guard = JunctionGuard(junction.clone());
    let escape_registration = entry
        .replace("[programs.anim", "[programs.anim-escape")
        .replace(r#"cwd_relative = ".""#, r#"cwd_relative = "escape""#);
    let toml_text = format!("{entry}\n{escape_registration}\n{}", exit_codes_toml());
    std::fs::write(profile_dir.join("programs.toml"), toml_text)?;

    let app = build_personal_native_app_with_store(
        &base.join("runtime.sqlite3"),
        &profile_dir,
        &workspace,
        None,
        InMemoryProtectedSecretBackend::default(),
    )
    .await?;
    let registry = app.list_registered_programs().await?;
    assert!(registry.diagnostics.is_empty(), "{:?}", registry.diagnostics);
    let session = app.session().start_session().await?;
    let ingress = local_ingress();

    let (_, _, output, err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim",
        vec!["doctor"],
        Some(ApprovalScope::Session),
    )
    .await?;
    assert!(err.is_empty(), "{err}");
    let output = output.expect("doctor output");
    assert_eq!(output["outcome"], "succeeded");
    assert_eq!(output["exit_code"], 0);

    let (_, _, denied_out, denied_err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress.clone(),
        "anim",
        vec!["doctor", "--project", "evil"],
        None,
    )
    .await?;
    let denied_text = format!("{denied_out:?} {denied_err}");
    assert!(denied_text.contains("program.flag_denied"), "{denied_text}");

    let (_, _, escaped_out, escaped_err) = run_fixed_program_with_ingress(
        &app,
        &session.session_id,
        ingress,
        "anim-escape",
        vec!["doctor"],
        None,
    )
    .await?;
    let escaped_text = format!("{escaped_out:?} {escaped_err}");
    assert!(escaped_text.contains("program.cwd_escape"), "{escaped_text}");

    drop(_junction_guard);
    Ok(())
}
