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
        Box::pin(builder.build_with_chat_model_and_extension_catalog(StubChatModel, catalog)).await
    } else {
        Box::pin(builder.build_with_chat_model(StubChatModel)).await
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
async fn e2e_prepend_args_denied_flags_write_disabled_tamper_and_config_dir_in_workspace(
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

    // Dispatch is still closed for `write` until Task 10 wires the approved
    // continuation: the child is never spawned, so no write effect can happen.
    // The foreground failure is surfaced as the approval response error...
    let write_exec_err = write_approval_response
        .err()
        .expect("an approved write must stay fail-closed until Task 10")
        .to_string();
    assert!(
        write_exec_err.contains("program.write_disabled")
            || write_exec_err.contains("approval.execution_admission_denied"),
        "write dispatch must stay fail-closed until Task 10: {write_exec_err}"
    );

    // ...and the failed tool call is still recorded, never as a successful
    // `fixed_program_result/v1` write result.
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
    let write_text = write_out.to_string();
    assert!(
        !write_text.contains("fixed_program_result/v1"),
        "a rejected write must never project a fixed program result: {write_text}"
    );
    assert!(
        write_text.contains("program.write_disabled")
            || write_text.contains("approval.execution_admission_denied"),
        "the failed write tool call must record the fail-closed reason: {write_text}"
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

    let run_read_ref = |skill_name: &str, relative_path: &str| {
        let app = &app;
        let sid = session.session_id.clone();
        let skill = skill_name.to_owned();
        let path = relative_path.to_owned();
        async move {
            let prompt = format!(
                "tool:skill.read_reference {}",
                json!({"skill_name": skill, "relative_path": path})
            );
            let sub = app.session().submit_prompt(sid.clone(), prompt).await?;
            let events = app.session().list_runtime_events_after(sid, 0).await?;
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
            Ok::<Value, anyhow::Error>(serde_json::from_str(&payload.output_json)?)
        }
    };

    let common = run_read_ref("animation-cli", "references/common.md").await?;
    assert_eq!(common["contract_kind"], "skill_reference/v1");
    assert_eq!(
        common["content"],
        "Use anim --json pipeline status for read-only inspection.\n"
    );

    let traversal = run_read_ref("animation-cli", "../secrets.txt").await?;
    assert_eq!(traversal["state"], "degraded");
    assert_eq!(traversal["reason_code"], "skill.reference_invalid_request");

    let script = run_read_ref("animation-cli", "scripts/hack.sh").await?;
    assert_eq!(script["state"], "degraded");
    assert_eq!(script["reason_code"], "skill.reference_not_allowed");

    if symlink_created {
        let escaped = run_read_ref("symlink-skill", "references/escape.md").await?;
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
        let toctou = run_read_ref("animation-cli", "references/toctou.md").await?;
        assert_eq!(toctou["state"], "degraded");
        assert_eq!(toctou["reason_code"], "skill.reference_blocked");
        assert!(!toctou.to_string().contains("SKILL_SECRET_DO_NOT_LEAK"));
    }
    Ok(())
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
