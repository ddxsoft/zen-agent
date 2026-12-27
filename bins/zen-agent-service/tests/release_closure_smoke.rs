use anyhow::Result;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use time::{Duration, OffsetDateTime};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_ports::StewardshipStorePort;
use zen_agent_proto::control::{
    session_control_client::SessionControlClient, StartSessionRequest, SubmitPromptRequest,
};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .to_path_buf()
}

fn read_workspace_file(relative: &str) -> String {
    std::fs::read_to_string(workspace_root().join(relative)).expect(relative)
}

fn read_grpc_module_sources(root_file: &Path) -> String {
    let mut parts = vec![std::fs::read_to_string(root_file).expect("gRPC module source")];
    let mut subfiles: Vec<_> = std::fs::read_dir(root_file.with_extension(""))
        .expect("gRPC module directory")
        .map(|entry| entry.expect("gRPC source entry").path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("rs"))
        .collect();
    subfiles.sort();
    for path in subfiles {
        parts.push(std::fs::read_to_string(path).expect("gRPC submodule source"));
    }
    parts.join("\n")
}

#[test]
fn grpc_boundary_audit_reads_all_split_modules() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("grpc.rs");
    std::fs::write(&root, "ROOT_MARKER\n").unwrap();
    let modules = dir.path().join("grpc");
    std::fs::create_dir(&modules).unwrap();
    for name in [
        "session_skill_control",
        "chat_model",
        "channel_stewardship_control",
        "task_knowledge_diagnostics_control",
        "ingress_skill_mappers",
        "runtime_extension_control",
        "diagnostics_ecosystem_mappers",
        "ecosystem_event_mappers",
    ] {
        std::fs::write(
            modules.join(format!("{name}.rs")),
            format!("{name}_MARKER\n"),
        )
        .unwrap();
    }
    std::fs::write(modules.join("ignored.txt"), "IGNORED_MARKER").unwrap();
    let source = read_grpc_module_sources(&root);
    assert!(source.starts_with("ROOT_MARKER"));
    for entry in std::fs::read_dir(&modules).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            let marker = std::fs::read_to_string(&path).unwrap();
            assert!(
                source.contains(marker.trim()),
                "audit omitted {}",
                path.display()
            );
        }
    }
    assert!(!source.contains("IGNORED_MARKER"));
    assert!(source.find("chat_model_MARKER") < source.find("session_skill_control_MARKER"));
}

#[test]
fn v0_17_release_documents_freeze_governed_skill_contracts() {
    const DOCUMENTS: [&str; 7] = [
        "docs/operations/2026-07-31-zen-agent-v0.17.0-governed-skills-operator-guide.md",
        "docs/operations/2026-07-31-zen-agent-v0.17.0-known-limitations.md",
        "docs/operations/2026-07-31-zen-agent-v0.17.0-rollback-boundary.md",
        "docs/operations/README.md",
        "docs/quality/test-coverage-matrix.md",
        "docs/plans/v0.17.0/2026-07-31-zen-agent-v0.17.0-implementation-evidence.md",
        "docs/architecture/v0.17/v0.17.0/2026-07-31-zen-agent-v0.17.0-release-closure.md",
    ];
    let corpus = DOCUMENTS
        .iter()
        .map(|path| read_workspace_file(path))
        .collect::<Vec<_>>()
        .join("\n");

    for statement in [
        "preview is not attachment",
        "session attachment persists until explicit detach",
        "natural-language confirmation does not mutate state",
        "instructions are unavailable before confirmation and enter prompt only after attachment",
        "attachment does not enable executables",
        "legacy --skill is per-turn only",
        "rollback preserves stored session and lifecycle data",
        "workspace-wide readiness is evidence-dependent",
    ] {
        assert!(corpus.contains(statement), "missing statement: {statement}");
    }

    let closure = read_workspace_file(
        "docs/architecture/v0.17/v0.17.0/2026-07-31-zen-agent-v0.17.0-release-closure.md",
    );
    assert!(closure.contains("Status: Implemented / Conditional"));
    assert!(!closure.contains("workspace gates PASS"));
    assert!(!closure.contains("release-ready"));
}

#[test]
fn v0_17_1_release_documents_freeze_early_ack_contracts() {
    const DOCUMENTS: [&str; 7] = [
        "docs/operations/2026-08-07-zen-agent-v0.17.1-acp-early-ack-operator-note.md",
        "docs/operations/2026-08-07-zen-agent-v0.17.1-known-limitations.md",
        "docs/operations/2026-08-07-zen-agent-v0.17.1-rollback-boundary.md",
        "docs/operations/README.md",
        "docs/quality/test-coverage-matrix.md",
        "docs/plans/v0.17.1/2026-08-07-zen-agent-v0.17.1-implementation-evidence.md",
        "docs/architecture/v0.17/v0.17.1/2026-08-07-zen-agent-v0.17.1-release-closure.md",
    ];
    let corpus = DOCUMENTS
        .iter()
        .map(|path| read_workspace_file(path))
        .collect::<Vec<_>>()
        .join("\n");

    for needle in [
        "acp.event.prebuffer_overflow",
        "0.17.1",
        "PLANNED",
        "early-ack",
        "128",
    ] {
        assert!(corpus.contains(needle), "missing needle: {needle}");
    }
    assert!(
        !corpus.contains("prebuffer_max_events = 256"),
        "must not raise production prebuffer as the fix"
    );

    let closure_relative =
        "docs/architecture/v0.17/v0.17.1/2026-08-07-zen-agent-v0.17.1-release-closure.md";
    let closure_path = workspace_root().join(closure_relative);
    let closure = read_workspace_file(closure_relative);
    assert!(closure.contains("Status: Implemented / Conditional"));
    assert!(closure.contains("NOT RUN"));
    assert!(!closure.contains("release-ready"));
    for target in [
        "../../../plans/v0.17.1/2026-08-07-zen-agent-v0.17.1-implementation-evidence.md",
        "../../../operations/2026-08-07-zen-agent-v0.17.1-acp-early-ack-operator-note.md",
        "../../../operations/2026-08-07-zen-agent-v0.17.1-known-limitations.md",
        "../../../operations/2026-08-07-zen-agent-v0.17.1-rollback-boundary.md",
    ] {
        assert!(
            closure.contains(target),
            "missing valid closure link: {target}"
        );
        assert!(
            closure_path
                .parent()
                .expect("closure parent")
                .join(target)
                .exists(),
            "closure link target does not exist: {target}"
        );
    }
}

#[tokio::test]
async fn local_profile_release_validation_covers_status_extensions_compatibility_and_diagnostics(
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let status =
        zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone()))
            .await?;
    let extensions =
        zen_agent_cli::run_extensions_command_with_profile(None, Some(layout.profile_dir.clone()))
            .await?;
    let compatibility = zen_agent_cli::run_compatibility_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
    )
    .await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint,
        session_id.clone(),
        "tool:native.echo {\"text\":\"release diagnostics\"}",
    )
    .await?;

    let diagnostics = zen_agent_cli::run_inspect_session_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
        session_id,
        0,
        12,
    )
    .await?;

    assert!(status.contains("p5-m5"));
    assert!(extensions.contains("gateway.loopback"));
    assert!(compatibility.contains("tool.echo_alias"));
    assert!(diagnostics.contains("consumed_tool_units"));
    assert!(diagnostics.contains("ToolCallCompleted"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn local_profile_release_validation_covers_filesystem_skills_and_direct_prompt_injection(
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let extensions =
        zen_agent_cli::run_extensions_command_with_profile(None, Some(layout.profile_dir.clone()))
            .await?;
    let session_id = start_session(endpoint).await?;
    let prompt = zen_agent_cli::run_prompt_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
        session_id.clone(),
        "summarize".to_owned(),
        vec!["skill.safe-execution".to_owned()],
    )
    .await?;
    let diagnostics = zen_agent_cli::run_inspect_session_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
        session_id,
        0,
        12,
    )
    .await?;

    assert!(extensions.contains("skill.safe-execution"));
    assert!(prompt.contains("skills: skill.safe-execution"));
    assert!(diagnostics.contains("SkillContextAttached"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn v0_3_release_validation_covers_streaming_context_provider_and_approval_safety(
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_v0_3_profile(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let status =
        zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone()))
            .await?;
    assert!(status.contains("WatchSessionEvents"));
    assert!(status.contains("GetProviderStatus"));
    assert!(status.contains("SwitchModel"));
    assert!(status.contains("ListRememberedApprovals"));

    let session_id = start_session(endpoint.clone()).await?;
    let streaming = zen_agent_cli::run_streaming_prompt_command_with_skills(
        endpoint.clone(),
        session_id.clone(),
        "hello v0.3 streaming".to_owned(),
        vec!["skill.safe-execution".to_owned()],
        16,
    )
    .await?;
    assert!(streaming.contains("AssistantDelta"));
    assert!(streaming.contains("ModelCallStarted"));
    assert!(streaming.contains("AssistantTurnCompleted"));
    assert!(streaming.contains("assistant:"));

    let diagnostics = zen_agent_cli::run_inspect_session_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
        session_id.clone(),
        0,
        64,
    )
    .await?;
    assert!(diagnostics.contains("context:"));
    assert!(diagnostics.contains("memory recall"));
    assert!(diagnostics.contains("recovery"));
    assert!(diagnostics.contains("SkillContextAttached"));

    let models = zen_agent_cli::run_models_command(endpoint.clone()).await?;
    assert!(models.contains("model: stub"));
    let switched =
        zen_agent_cli::run_switch_model_command(endpoint.clone(), "stub-alt".to_owned()).await?;
    assert!(switched.contains("active_model: stub-alt"));

    let shell_command = if cfg!(windows) {
        "[Console]::Out.WriteLine('hello')"
    } else {
        "printf 'hello\\n'"
    };
    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        format!(
            "tool:native.shell.run {{\"command\":{}}}",
            serde_json::to_string(shell_command)?
        ),
    )
    .await?;
    let approval_id = extract_field(&waiting, "approval_request_id");
    let inspected =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 64).await?;
    assert!(
        inspected.contains("operator_explanation: Legacy approval; raw details are storage-only.")
    );
    assert!(!inspected.contains("sandbox_profile: WORKSPACE_SHELL"));
    assert!(!inspected.contains("[Console]::Out.WriteLine"));
    assert!(!inspected.contains("printf 'hello"));

    let approval_result = zen_agent_cli::run_approve_command_with_remember(
        endpoint.clone(),
        approval_id,
        "release validation".to_owned(),
        true,
    )
    .await;
    match approval_result {
        Ok(approved) => assert!(approved.contains("approval_state: APPROVED")),
        Err(error) => assert!(
            error
                .to_string()
                .contains("approval.execution_admission_denied"),
            "{error}"
        ),
    }
    let remembered = zen_agent_cli::run_remembered_approvals_command(endpoint).await?;
    assert!(remembered.contains("native.shell.run"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn v0_3_2_release_validation_freezes_provider_contract() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_v0_3_2_provider_profile(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let provider_status = zen_agent_cli::run_provider_status_command(endpoint.clone()).await?;
    assert!(provider_status.contains("provider: stub"));
    assert!(provider_status.contains("active_model: stub"));
    assert!(provider_status.contains("tool_calls_state: supported"));

    let models = zen_agent_cli::run_models_command(endpoint.clone()).await?;
    assert!(models.contains("model: stub"));
    assert!(models.contains("model: stub-alt"));
    assert!(models.contains("tool_calls_unsupported_reason: model_unsupported"));

    let switched =
        zen_agent_cli::run_switch_model_command(endpoint.clone(), "stub-alt".to_owned()).await?;
    assert!(switched.contains("active_model: stub-alt"));
    assert!(switched.contains("tool_calls_state: unsupported"));
    assert!(switched.contains("tool_calls_unsupported_reason: model_unsupported"));

    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");
    let error = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "hello provider contract".to_owned(),
    )
    .await
    .expect_err("stub-alt should reject unsupported tool-capability path");
    let classified = zen_agent_cli::format_operator_error(&error.to_string());
    assert!(classified.contains("category: provider/profile"));

    let diagnostics =
        zen_agent_cli::run_inspect_session_command(endpoint, session_id, 0, 64).await?;
    assert!(diagnostics.contains("active_provider: stub"));
    assert!(diagnostics.contains("active_model: stub-alt"));
    assert!(diagnostics.contains("provider_error: unsupported_capability"));
    assert!(diagnostics.contains("stub/stub-alt"));
    assert!(diagnostics.contains("requested capability"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn v0_3_3_release_validation_covers_resilience_diagnostics_and_degradation() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_v0_3_profile(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");

    let _ = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "please call a failing tool".to_owned(),
    )
    .await
    .expect_err("failing tool should fail during release validation");

    let diagnostics =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id.clone(), 0, 64)
            .await?;
    assert!(diagnostics.contains("latest_failure_chain"));
    assert!(diagnostics.contains("latest tool:"));
    assert!(diagnostics.contains("FAILED"));
    assert!(diagnostics.contains("contract=tool_failed"));
    assert!(diagnostics.contains("not_executed=false"));

    let watch =
        zen_agent_cli::run_watch_events_command(endpoint.clone(), session_id.clone(), 0, 64, 64)
            .await?;
    assert!(watch.contains("ToolCallCompleted"));
    assert!(watch.contains("tool_failed"));

    let resumed = zen_agent_cli::run_resume_session_command(endpoint, session_id).await?;
    assert!(resumed.contains("lifecycle_state: IDLE"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn v0_4_release_validation_covers_learning_profile_candidate_and_lifecycle_evidence(
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");

    zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "Create a concise implementation plan for cargo test validation".to_owned(),
    )
    .await?;
    zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "Create a concise implementation plan for workspace validation".to_owned(),
    )
    .await?;

    let diagnostics =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id.clone(), 0, 64)
            .await?;
    assert!(diagnostics.contains("latest_experience:"));
    assert!(diagnostics.contains("profile context:"));

    let profiles = zen_agent_cli::run_profile_list_command(endpoint.clone(), None, 20).await?;
    assert!(profiles.contains("profile_fact_id:"));

    let candidates = zen_agent_cli::run_skill_candidate_list_command(
        endpoint.clone(),
        Some("NEEDS_REVIEW".to_owned()),
        20,
    )
    .await?;
    let candidate_id = extract_field(&candidates, "skill_candidate_id");
    let accepted = zen_agent_cli::run_skill_candidate_review_command(
        endpoint.clone(),
        candidate_id,
        "ACCEPTED".to_owned(),
        "release validation".to_owned(),
    )
    .await?;
    let accepted_candidate_id = extract_field(&accepted, "skill_candidate_id");

    let imported = zen_agent_cli::run_skill_lifecycle_import_command(
        endpoint.clone(),
        accepted_candidate_id,
        "release import".to_owned(),
    )
    .await?;
    assert!(imported.contains("rollout_state: INACTIVE"));
    let entry_id = extract_field(&imported, "skill_registry_entry_id");
    let version_id = extract_field(&imported, "skill_version_id");

    let activated = zen_agent_cli::run_skill_lifecycle_activate_command(
        endpoint.clone(),
        entry_id.clone(),
        version_id.clone(),
    )
    .await?;
    assert!(activated.contains("active_version_id:"));
    assert!(activated.contains(&version_id));

    zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "use active lifecycle release evidence".to_owned(),
    )
    .await?;
    let lifecycle_diagnostics =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 64).await?;
    assert!(lifecycle_diagnostics.contains("active skill versions:"));
    assert!(lifecycle_diagnostics.contains(&version_id));
    assert!(lifecycle_diagnostics.contains("skill context: OK"));

    let lifecycle =
        zen_agent_cli::run_skill_lifecycle_list_command(endpoint, Some("ACTIVE".to_owned()), 20)
            .await?;
    assert!(lifecycle.contains("usage_count:"));
    assert!(lifecycle.contains(&entry_id));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn v0_5_release_validation_covers_channel_stewardship_and_autonomy_surfaces() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let status =
        zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone()))
            .await?;
    assert!(status.contains("ListChannels"));
    assert!(status.contains("CreateStewardshipGoal"));
    assert!(status.contains("SetAutonomyLevel"));

    let channels = zen_agent_cli::run_channel_list_command(endpoint.clone()).await?;
    assert!(channels.contains("adapter_id: feishu.default"));
    assert!(channels.contains("adapter_id: email.default"));

    let test =
        zen_agent_cli::run_channel_test_command(endpoint.clone(), "feishu.default".to_owned())
            .await?;
    assert!(test.contains("status: CONTRACT_READY"));

    let enabled = zen_agent_cli::run_channel_set_enabled_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        true,
    )
    .await?;
    assert!(enabled.contains("adapter_id: feishu.default"));
    assert!(enabled.contains("state: ENABLED"));

    let submit = zen_agent_cli::run_channel_submit_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        "msg-1".to_owned(),
        "thread-1".to_owned(),
        "user-1".to_owned(),
        "hello from release validation".to_owned(),
    )
    .await?;
    assert!(submit.contains("binding_state: REVIEW_NEEDED"));
    assert!(submit.contains("created_session: false"));

    let approved = zen_agent_cli::run_channel_approve_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        "user-1".to_owned(),
        "thread-1".to_owned(),
        "default".to_owned(),
        None,
        "approved during release validation".to_owned(),
        "operator:test".to_owned(),
    )
    .await?;
    assert!(approved.contains("decision_kind: APPROVED"));

    let accepted = zen_agent_cli::run_channel_submit_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        "msg-2".to_owned(),
        "thread-1".to_owned(),
        "user-1".to_owned(),
        "hello after approval".to_owned(),
    )
    .await?;
    let session_id = extract_field(&accepted, "session_id");
    assert!(accepted.contains("binding_state: ACTIVE"));
    assert!(!session_id.is_empty());

    let threads = zen_agent_cli::run_channel_threads_command(endpoint.clone(), None).await?;
    assert!(threads.contains("adapter_id: feishu.default"));
    assert!(threads.contains(&session_id));

    let goal = zen_agent_cli::run_stewardship_goal_create_command(
        endpoint.clone(),
        "Track reply".to_owned(),
        "Draft after follow-up".to_owned(),
        "Draft only".to_owned(),
    )
    .await?;
    let goal_id = extract_field(&goal, "goal_id");
    assert!(goal.contains("state: ACTIVE"));

    let follow_up = zen_agent_cli::run_follow_up_create_command(
        endpoint.clone(),
        goal_id.clone(),
        session_id.clone(),
        "Prepare draft".to_owned(),
    )
    .await?;
    let follow_up_id = extract_field(&follow_up, "follow_up_task_id");
    assert!(follow_up.contains("state: PENDING"));

    let explain =
        zen_agent_cli::run_follow_up_explain_command(endpoint.clone(), follow_up_id.clone())
            .await?;
    assert!(explain.contains("follow_up_task_id:"));

    let trigger = zen_agent_cli::run_trigger_create_time_command(
        endpoint.clone(),
        goal_id.clone(),
        follow_up_id.clone(),
        "2026-05-14T09:00:00Z".to_owned(),
    )
    .await?;
    assert!(trigger.contains("kind: TIME"));

    let tick = zen_agent_cli::run_trigger_tick_command(endpoint.clone(), 20).await?;
    assert!(tick.contains("fired_trigger_count:"));
    assert!(tick.contains("ready_follow_up_count:"));

    let resumed = zen_agent_cli::run_trigger_resume_command(
        endpoint.clone(),
        follow_up_id.clone(),
        "operator resumed".to_owned(),
    )
    .await?;
    assert!(resumed.contains("state: READY"));

    let level = zen_agent_cli::run_autonomy_level_set_command(
        endpoint.clone(),
        "default".to_owned(),
        "ASK_BEFORE_ACTION".to_owned(),
    )
    .await?;
    assert!(level.contains("level: ASK_BEFORE_ACTION"));

    let granted = zen_agent_cli::run_delegation_grant_command(
        endpoint.clone(),
        zen_agent_cli::client::GrantDelegationScopeCommand {
            workspace_id: "default".to_owned(),
            goal_id: goal_id.clone(),
            autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
            allowed_actions: vec!["DRAFT_RESPONSE".to_owned()],
            allowed_tools: vec![],
            allowed_channels: vec!["feishu.default".to_owned()],
            starts_at: String::new(),
            expires_at: (OffsetDateTime::now_utc() + Duration::hours(1))
                .format(&time::format_description::well_known::Rfc3339)?,
            grant_reason: "bounded draft delegation".to_owned(),
        },
    )
    .await?;
    let delegation_scope_id = extract_field(&granted, "delegation_scope_id");
    assert!(granted.contains("autonomy_level: SCOPED_AUTO_ACTION"));

    let decision = zen_agent_cli::run_autonomy_decide_command(
        endpoint.clone(),
        zen_agent_cli::client::DecideAutonomyCommand {
            workspace_id: "default".to_owned(),
            action_kind: "DRAFT_RESPONSE".to_owned(),
            goal_id: Some(goal_id),
            session_id: Some(session_id),
            channel_adapter_id: Some("feishu.default".to_owned()),
            tool_name: None,
            reason: "release validation".to_owned(),
        },
    )
    .await?;
    assert!(decision.contains("decision_kind:"));
    assert!(decision.contains("action_kind: DRAFT_RESPONSE"));

    let audit =
        zen_agent_cli::run_autonomy_audit_list_command(endpoint.clone(), "default".to_owned(), 20)
            .await?;
    assert!(audit.contains("event_kind: LEVEL_SET"));
    assert!(audit.contains("event_kind: DELEGATION_GRANTED"));

    let revoked = zen_agent_cli::run_delegation_revoke_command(
        endpoint,
        delegation_scope_id,
        "operator revoked".to_owned(),
    )
    .await?;
    assert!(revoked.contains("state: REVOKED"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn v0_5_1_release_validation_covers_hardened_channel_delivery_audit_and_triggers(
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let status =
        zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone()))
            .await?;
    assert!(status.contains("SubmitChannelIngress"));
    assert!(status.contains("TickChannelDelivery"));
    assert!(status.contains("ListAutonomyAuditEvents"));
    assert!(status.contains("ListWatchTriggers"));

    let _ = zen_agent_cli::run_channel_set_enabled_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        true,
    )
    .await?;

    let review = zen_agent_cli::run_channel_submit_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        "m4-msg-1".to_owned(),
        "m4-thread-1".to_owned(),
        "m4-user-1".to_owned(),
        "review-first release validation".to_owned(),
    )
    .await?;
    assert!(review.contains("binding_state: REVIEW_NEEDED"));
    assert!(review.contains("created_session: false"));

    let approved = zen_agent_cli::run_channel_approve_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        "m4-user-1".to_owned(),
        "m4-thread-1".to_owned(),
        "default".to_owned(),
        None,
        "approve for v0.5.1 release validation".to_owned(),
        "operator:m4".to_owned(),
    )
    .await?;
    assert!(approved.contains("decision_kind: APPROVED"));

    let active = zen_agent_cli::run_channel_submit_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        "m4-msg-2".to_owned(),
        "m4-thread-1".to_owned(),
        "m4-user-1".to_owned(),
        "active release validation".to_owned(),
    )
    .await?;
    let session_id = extract_field(&active, "session_id");
    assert!(active.contains("binding_state: ACTIVE"));
    assert!(!session_id.is_empty());

    let duplicate = zen_agent_cli::run_channel_submit_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        "m4-msg-2".to_owned(),
        "m4-thread-1".to_owned(),
        "m4-user-1".to_owned(),
        "duplicate release validation".to_owned(),
    )
    .await?;
    assert!(duplicate.contains("duplicate_ingress: true"));
    assert!(duplicate.contains("duplicate_reason:"));

    let diagnostics = zen_agent_cli::run_channel_ingress_diagnostics_command(
        endpoint.clone(),
        Some("feishu.default".to_owned()),
        20,
    )
    .await?;
    assert!(diagnostics.contains("external_message_id: m4-msg-2"));
    assert!(diagnostics.contains("duplicate_reason:"));
    assert!(diagnostics.contains("binding_decision_id:"));

    let delivery_tick =
        zen_agent_cli::run_channel_delivery_tick_command(endpoint.clone(), 20).await?;
    assert!(delivery_tick.contains("processed_attempts:"));
    assert!(delivery_tick.contains("retry_scheduled:"));

    let goal = zen_agent_cli::run_stewardship_goal_create_command(
        endpoint.clone(),
        "v0.5.1 release trigger".to_owned(),
        "ready only, no auto action".to_owned(),
        "trigger hardening".to_owned(),
    )
    .await?;
    let goal_id = extract_field(&goal, "goal_id");
    let follow_up = zen_agent_cli::run_follow_up_create_command(
        endpoint.clone(),
        goal_id.clone(),
        session_id.clone(),
        "inspect ready trigger".to_owned(),
    )
    .await?;
    let follow_up_id = extract_field(&follow_up, "follow_up_task_id");

    let mut stewardship =
        zen_agent_proto::control::stewardship_control_client::StewardshipControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    let created = stewardship
        .create_watch_trigger(zen_agent_proto::control::CreateWatchTriggerRequest {
            goal_id: goal_id.clone(),
            follow_up_task_id: follow_up_id.clone(),
            kind: "CHANNEL_MESSAGE".to_owned(),
            due_at: String::new(),
            channel_adapter_id: "feishu.default".to_owned(),
            external_thread_id: "m4-thread-1".to_owned(),
            task_id: String::new(),
        })
        .await?
        .into_inner();
    assert_eq!(
        created.trigger.expect("watch trigger").kind,
        "CHANNEL_MESSAGE"
    );

    let fired = zen_agent_cli::run_channel_submit_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        "m4-msg-3".to_owned(),
        "m4-thread-1".to_owned(),
        "m4-user-1".to_owned(),
        "fire channel message trigger".to_owned(),
    )
    .await?;
    assert!(fired.contains("binding_state: ACTIVE"));

    let triggers = zen_agent_cli::run_trigger_list_command(endpoint.clone(), goal_id, 20).await?;
    assert!(triggers.contains("kind: CHANNEL_MESSAGE"));
    assert!(triggers.contains("state: FIRED"));
    assert!(triggers.contains("fire_reason:"));
    assert!(triggers.contains("m4-msg-3"));

    let inspected =
        zen_agent_cli::run_follow_up_inspect_command(endpoint.clone(), follow_up_id.clone())
            .await?;
    assert!(inspected.contains("state: READY"));
    assert!(inspected.contains("ready_reason:"));
    assert!(inspected.contains("CHANNEL_MESSAGE"));

    let explained =
        zen_agent_cli::run_follow_up_explain_command(endpoint.clone(), follow_up_id).await?;
    assert!(explained.contains("follow_up_task_id:"));

    let level = zen_agent_cli::run_autonomy_level_set_command(
        endpoint.clone(),
        "default".to_owned(),
        "ASK_BEFORE_ACTION".to_owned(),
    )
    .await?;
    assert!(level.contains("workspace_id: default"));
    assert!(level.contains("level: ASK_BEFORE_ACTION"));

    let audit =
        zen_agent_cli::run_autonomy_audit_list_command(endpoint.clone(), "default".to_owned(), 20)
            .await?;
    assert!(audit.contains("workspace_id: default"));
    assert!(audit.contains("event_kind: LEVEL_SET"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn v0_5_2_release_validation_covers_transport_prompt_draft_goal_and_aggregate() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let status =
        zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone()))
            .await?;
    assert!(status.contains("SubmitChannelIngress"));
    assert!(status.contains("GetTaskDiagnostics"));
    assert!(status.contains("ListWatchTriggers"));

    let enabled = zen_agent_cli::run_channel_set_enabled_command(
        endpoint.clone(),
        "email.default".to_owned(),
        true,
    )
    .await?;
    assert!(enabled.contains("adapter_id: email.default"));

    let transport = zen_agent_cli::run_channel_transport_test_command(
        endpoint.clone(),
        "email.default".to_owned(),
    )
    .await?;
    assert!(transport.contains("status: PILOT_READY"));

    let review = zen_agent_cli::run_channel_transport_poll_command(
        endpoint.clone(),
        "email.default".to_owned(),
        None,
        10,
    )
    .await?;
    assert!(review.contains("polled_messages: 1"));
    assert!(review.contains("review_needed: 1"));

    let _approved = zen_agent_cli::run_channel_approve_command(
        endpoint.clone(),
        "email.default".to_owned(),
        "pilot@example.com".to_owned(),
        "subject:v0.5.2-pilot".to_owned(),
        "default".to_owned(),
        None,
        "approve v0.5.2 pilot sender".to_owned(),
        "operator:m5".to_owned(),
    )
    .await?;

    let accepted_poll = zen_agent_cli::run_channel_transport_poll_command(
        endpoint.clone(),
        "email.default".to_owned(),
        None,
        10,
    )
    .await?;
    assert!(accepted_poll.contains("accepted_messages: 1"));
    assert!(accepted_poll.contains("review_needed: 0"));

    let accepted = zen_agent_cli::run_channel_submit_command(
        endpoint.clone(),
        "email.default".to_owned(),
        "m5-msg-1".to_owned(),
        "subject:v0.5.2-pilot".to_owned(),
        "pilot@example.com".to_owned(),
        "pilot evidence for release validation".to_owned(),
    )
    .await?;
    let session_id = extract_field(&accepted, "session_id");
    let task_id = extract_field(&accepted, "task_id");
    assert!(accepted.contains("binding_state: ACTIVE"));
    assert!(!session_id.is_empty());
    assert!(!task_id.is_empty());

    let task = zen_agent_cli::run_inspect_task_command(endpoint.clone(), task_id, 0, 50).await?;
    assert!(task.contains("channel_source.adapter_id: email.default"));
    assert!(task.contains("channel_source.external_thread_id: subject:v0.5.2-pilot"));
    assert!(task.contains("channel_source.external_message_id: m5-msg-1"));

    let goal = zen_agent_cli::run_stewardship_goal_create_command(
        endpoint.clone(),
        "v0.5.2 release goal".to_owned(),
        "pilot evidence is linked".to_owned(),
        "release closure".to_owned(),
    )
    .await?;
    let goal_id = extract_field(&goal, "goal_id");

    let follow_up = zen_agent_cli::run_follow_up_create_command(
        endpoint.clone(),
        goal_id.clone(),
        session_id.clone(),
        "prepare a draft reply".to_owned(),
    )
    .await?;
    let follow_up_id = extract_field(&follow_up, "follow_up_task_id");

    let level = zen_agent_cli::run_autonomy_level_set_command(
        endpoint.clone(),
        "default".to_owned(),
        "DRAFT_ONLY".to_owned(),
    )
    .await?;
    assert!(level.contains("level: DRAFT_ONLY"));

    let ready = zen_agent_cli::run_trigger_resume_command(
        endpoint.clone(),
        follow_up_id.clone(),
        "release validation ready".to_owned(),
    )
    .await?;
    assert!(ready.contains("state: READY"));

    let draft = zen_agent_cli::run_follow_up_draft_resume_command(
        endpoint.clone(),
        follow_up_id,
        "prepare release validation draft".to_owned(),
    )
    .await?;
    let draft_task_id = extract_field(&draft, "draft_task_id");
    assert!(draft.contains("draft_status: DRAFT_CREATED"));
    assert!(!draft_task_id.is_empty());

    let delivery = zen_agent_cli::run_channel_delivery_command(endpoint.clone(), 20).await?;
    assert!(!delivery.contains(&draft_task_id));

    let memory = zen_agent_cli::run_goal_memory_list_command(endpoint.clone(), goal_id, 20).await?;
    assert!(memory.contains("FOLLOW_UP_TASK"));
    assert!(memory.contains("TASK"));

    let aggregate = zen_agent_cli::run_aggregated_diagnostics_command(
        endpoint.clone(),
        Some(session_id.clone()),
        None,
        None,
        20,
    )
    .await?;
    assert!(aggregate.contains("scope_kind: SESSION"));
    assert!(aggregate.contains("latest_channel_adapter_id: email.default"));
    assert!(aggregate.contains("latest_draft_status: DRAFT_CREATED"));
    assert!(aggregate.contains("goal_memory_link_count: "));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[tokio::test]
async fn v0_5_3_release_validation_covers_proactive_learning_schedule_automation_and_diagnostics(
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;
    zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone())).await?;

    let database_url = layout.database_url();
    let direct_service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&database_url)
        .with_workspace_root(temp.path().join("v0.5.3-runtime-workspace"))
        .build_app()
        .await?;

    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");
    let goal = zen_agent_cli::run_stewardship_goal_create_command(
        endpoint.clone(),
        "v0.5.3 release proactive runtime".to_owned(),
        "proactive learning schedule automation diagnostics are visible".to_owned(),
        "release closure".to_owned(),
    )
    .await?;
    let goal_id = extract_field(&goal, "goal_id");
    zen_agent_cli::run_follow_up_create_command(
        endpoint.clone(),
        goal_id.clone(),
        session_id.clone(),
        "Collect proactive release evidence".to_owned(),
    )
    .await?;

    zen_agent_cli::run_autonomy_level_set_command(
        endpoint.clone(),
        "default".to_owned(),
        "OBSERVE_ONLY".to_owned(),
    )
    .await?;
    zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "\nLEARNING_INTENT: kind=PROFILE_FACT_UPDATE; confidence=88; risk=LOW; dedupe=profile:v053.release; content=Prefer proactive release diagnostics."
            .to_owned(),
    )
    .await?;
    zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.echo {\"text\":\"v0.5.3 release compaction evidence\"}".to_owned(),
    )
    .await?;

    let schedule = zen_agent_cli::run_schedule_intent_create_command(
        endpoint.clone(),
        "default".to_owned(),
        Some(goal_id.clone()),
        "daily at 09:00 UTC observe scheduled automation".to_owned(),
        None,
        vec![],
        "OBSERVE_ONLY".to_owned(),
    )
    .await?;
    let schedule_intent_id = schedule
        .lines()
        .find_map(|line| line.split('|').nth(2).map(str::trim))
        .expect("schedule_intent_id")
        .to_owned();
    direct_service
        .stewardship()
        .approve_schedule_intent(
            &schedule_intent_id,
            "release validation approval".to_owned(),
        )
        .await?
        .expect("approved schedule intent");
    let activated = direct_service
        .stewardship()
        .activate_schedule_intent(zen_agent_app::ActivateScheduleIntentRequest {
            schedule_intent_id,
            operator_note: "release validation activate".to_owned(),
        })
        .await?;
    let due = force_recurring_trigger_due(&database_url, &activated.watch_trigger_id).await?;

    let tick = zen_agent_cli::run_trigger_tick_command(endpoint.clone(), 20).await?;
    assert!(tick.contains("fired_trigger_count:"));
    let automation = zen_agent_cli::run_scheduled_automation_tick_command(
        endpoint.clone(),
        "default".to_owned(),
        20,
    )
    .await?;
    assert!(automation.contains("observed_count:"));

    let aggregate = zen_agent_cli::run_aggregated_diagnostics_command(
        endpoint.clone(),
        Some(session_id.clone()),
        None,
        None,
        20,
    )
    .await?;
    assert!(aggregate.contains("learning_intents:"));
    assert!(aggregate.contains("memory_evidence:"));
    assert!(aggregate.contains("schedule_intents:"));
    assert!(aggregate.contains("recurring_trigger_count:"));
    assert!(aggregate.contains("scheduled_automation:"));
    assert!(aggregate.contains("prompt_guard:"));
    assert!(aggregate.contains("tool_compaction:"));
    assert!(aggregate.contains("latest_scheduled_automation_state: OBSERVED"));

    assert!(due < OffsetDateTime::now_utc());
    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[test]
fn v0_5_3_release_closure_links_proactive_runtime_evidence_limitations_and_rollback() {
    let closure = read_workspace_file(
        "docs/architecture/v0.5/v0.5.3/2026-05-18-zen-agent-v0.5.3-release-closure.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.5/v0.5.3/2026-05-15-zen-agent-v0.5.3-development-milestones.md",
    );
    let design =
        read_workspace_file("docs/architecture/v0.5/v0.5.3/2026-05-15-zen-agent-v0.5.3-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-18-zen-agent-v0.5.3-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-18-zen-agent-v0.5.3-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-18-zen-agent-v0.5.3-rollback-boundary.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Milestone Evidence"));
    for milestone in [
        "V0.5.3-M1",
        "V0.5.3-M2",
        "V0.5.3-M3",
        "V0.5.3-M4",
        "V0.5.3-M5",
        "V0.5.3-M6",
        "V0.5.3-M8",
    ] {
        assert!(closure.contains(milestone), "missing {milestone}");
    }
    for term in [
        "prompt guard",
        "tool compaction",
        "learning intent",
        "memory evidence",
        "schedule intent",
        "recurring trigger",
        "scheduler gate",
        "scheduled automation",
    ] {
        assert!(closure.contains(term), "missing {term}");
    }
    assert!(closure.contains("## M7 Defer Boundary"));
    assert!(closure.contains("## v0.6 Entry Criteria"));
    assert!(milestones.contains("2026-05-18-zen-agent-v0.5.3-release-closure.md"));
    assert!(design.contains("M7 defer boundary"));
    assert!(operator.contains("Proactive Diagnostics"));
    assert!(limitations.contains("Memory Evidence Tree Lite"));
    assert!(rollback.contains("Preserve During Rollback"));
}

#[test]
fn v0_6_0_release_closure_links_backend_filesystem_boundary_limitations_and_rollback() {
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.0/2026-05-20-zen-agent-v0.6.0-release-closure.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.0/2026-05-20-zen-agent-v0.6.0-development-milestones.md",
    );
    let design =
        read_workspace_file("docs/architecture/v0.6/v0.6.0/2026-05-20-zen-agent-v0.6.0-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-20-zen-agent-v0.6.0-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-20-zen-agent-v0.6.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-20-zen-agent-v0.6.0-rollback-boundary.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Milestone Evidence"));
    for milestone in ["V0.6.0-M1", "V0.6.0-M2", "V0.6.0-M3", "V0.6.0-M4"] {
        assert!(closure.contains(milestone), "missing {milestone}");
    }
    for term in [
        "backend-aware dispatch",
        "native.fs.list",
        "native.fs.glob",
        "native.fs.grep",
        "large output boundary",
        "filesystem_grep_summary",
        "JsonFieldPrune",
        "registered=8",
    ] {
        assert!(closure.contains(term), "missing {term}");
    }
    assert!(closure.contains("## Deferred Capabilities"));
    assert!(closure.contains("## v0.6.1 Entry Criteria"));

    assert!(milestones.contains("2026-05-20-zen-agent-v0.6.0-release-closure.md"));
    assert!(milestones.contains("2026-05-20-zen-agent-v0.6.0-operator-guide.md"));
    assert!(milestones.contains("2026-05-20-zen-agent-v0.6.0-known-limitations.md"));
    assert!(milestones.contains("2026-05-20-zen-agent-v0.6.0-rollback-boundary.md"));
    assert!(milestones.contains("**状态：** 已实现。2026-05-20"));

    assert!(design.contains("v0.6.0` release closure freezes backend dispatch"));
    assert!(operator.contains("native.fs.grep"));
    assert!(operator.contains("returned_bytes"));
    assert!(operator.contains("GetSessionDiagnostics"));
    assert!(limitations.contains("no write/patch/git mutation"));
    assert!(limitations.contains("no artifact store productization"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("tool output projections"));
}

#[test]
fn v0_6_1_release_closure_links_readiness_json_shell_path_limits_and_rollback() {
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.1/2026-05-21-zen-agent-v0.6.1-release-closure.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.1/2026-05-21-zen-agent-v0.6.1-development-milestones.md",
    );
    let design =
        read_workspace_file("docs/architecture/v0.6/v0.6.1/2026-05-21-zen-agent-v0.6.1-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.1-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.1-rollback-boundary.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Milestone Evidence"));
    for milestone in ["V0.6.1-M1", "V0.6.1-M2", "V0.6.1-M3", "V0.6.1-M4"] {
        assert!(closure.contains(milestone), "missing {milestone}");
    }
    for term in [
        "service-owned readiness snapshot",
        "side-effect-free dry-run",
        "DiagnosticsControl.GetReadiness",
        "zen readiness --json",
        "shell/path hardening",
        "readiness.path.sensitive_path",
        "readiness.shell",
    ] {
        assert!(closure.contains(term), "missing {term}");
    }
    assert!(closure.contains("## Deferred Capabilities"));
    assert!(closure.contains("## Verification Status"));
    assert!(closure.contains("v0.6.1.5 Entry Criteria"));

    assert!(milestones.contains("2026-05-21-zen-agent-v0.6.1-release-closure.md"));
    assert!(milestones.contains("2026-05-21-zen-agent-v0.6.1-operator-guide.md"));
    assert!(milestones.contains("2026-05-21-zen-agent-v0.6.1-known-limitations.md"));
    assert!(milestones.contains("2026-05-21-zen-agent-v0.6.1-rollback-boundary.md"));

    assert!(design.contains("Dry-run Readiness + Shell/Path Hardening"));
    assert!(operator.contains("zen readiness --json"));
    assert!(operator.contains("GetReadiness"));
    assert!(limitations.contains("no MCP"));
    assert!(limitations.contains("no credential pool"));
    assert!(limitations.contains("no write/patch/git mutation"));
    assert!(limitations.contains("no long-session microcompact"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("Older clients may ignore readiness fields"));
}

#[test]
fn v0_6_1_5_release_closure_links_compression_retry_limits_and_rollback() {
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.1.5/2026-05-21-zen-agent-v0.6.1.5-release-closure.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.1.5/2026-05-21-zen-agent-v0.6.1.5-development-milestones.md",
    );
    let design = read_workspace_file(
        "docs/architecture/v0.6/v0.6.1.5/2026-05-21-zen-agent-v0.6.1.5-design.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.1.5-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.1.5-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.1.5-rollback-boundary.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Milestone Evidence"));
    for milestone in ["V0.6.1.5-M1", "V0.6.1.5-M2", "V0.6.1.5-M3", "V0.6.1.5-M4"] {
        assert!(closure.contains(milestone), "missing {milestone}");
    }
    for term in [
        "Long-session Compression Layering",
        "microcompact",
        "session_memory_checkpoint",
        "reactive_retry_compaction",
        "prompt_too_long",
        "checkpoint gap",
        "side_effects=none",
    ] {
        assert!(closure.contains(term), "missing {term}");
    }
    assert!(closure.contains("## Deferred Capabilities"));
    assert!(closure.contains("## Verification Status"));
    assert!(closure.contains("v0.6.2 Entry Criteria"));

    assert!(milestones.contains("2026-05-21-zen-agent-v0.6.1.5-release-closure.md"));
    assert!(milestones.contains("2026-05-21-zen-agent-v0.6.1.5-operator-guide.md"));
    assert!(milestones.contains("2026-05-21-zen-agent-v0.6.1.5-known-limitations.md"));
    assert!(milestones.contains("2026-05-21-zen-agent-v0.6.1.5-rollback-boundary.md"));

    assert!(design.contains("Long-session Compression Layering"));
    assert!(operator.contains("checkpoint="));
    assert!(operator.contains("retry=succeeded"));
    assert!(operator.contains("GetSessionDiagnostics"));
    assert!(limitations.contains("no MCP"));
    assert!(limitations.contains("no credential pool"));
    assert!(limitations.contains("no write/patch/git mutation"));
    assert!(limitations.contains("no Hermes parity claim"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("compaction checkpoint rows"));
    assert!(rollback.contains("retry attempt evidence"));
}

#[test]
fn v0_6_2_release_closure_links_mcp_pilot_limits_and_rollback() {
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.2/2026-05-21-zen-agent-v0.6.2-release-closure.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.2/2026-05-21-zen-agent-v0.6.2-development-milestones.md",
    );
    let design =
        read_workspace_file("docs/architecture/v0.6/v0.6.2/2026-05-21-zen-agent-v0.6.2-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.2-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.2-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.2-rollback-boundary.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Milestone Evidence"));
    for milestone in ["V0.6.2-M1", "V0.6.2-M2", "V0.6.2-M3", "V0.6.2-M4"] {
        assert!(closure.contains(milestone), "missing {milestone}");
    }
    for term in [
        "MCP stdio read-only tool source pilot",
        "mcp.static_config",
        "normalized MCP catalog",
        "CompositeToolRegistry",
        "mcp_resource_read",
        "mcp_tool_output",
        "ToolExecutorPort",
        "side_effects=none",
        "No Hermes parity claim",
    ] {
        assert!(closure.contains(term), "missing {term}");
    }
    assert!(closure.contains("## Deferred Capabilities"));
    assert!(closure.contains("## Verification Status"));
    assert!(closure.contains("v0.6.3 Entry Criteria"));

    assert!(milestones.contains("2026-05-21-zen-agent-v0.6.2-release-closure.md"));
    assert!(milestones.contains("2026-05-21-zen-agent-v0.6.2-operator-guide.md"));
    assert!(milestones.contains("2026-05-21-zen-agent-v0.6.2-known-limitations.md"));
    assert!(milestones.contains("2026-05-21-zen-agent-v0.6.2-rollback-boundary.md"));

    assert!(design.contains("MCP Stdio Read-only Tool Source Pilot"));
    assert!(operator.contains("mcp: servers="));
    assert!(operator.contains("zen readiness --json"));
    assert!(operator.contains("GetSessionDiagnostics"));
    assert!(limitations.contains("no credential pool"));
    assert!(limitations.contains("no OAuth"));
    assert!(limitations.contains("no HTTP/SSE"));
    assert!(limitations.contains("no write/patch/git mutation"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("MCP invoke audit evidence"));
}

#[test]
fn v0_6_3_release_closure_links_credential_profile_trust_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.6/v0.6.3/2026-05-22-zen-agent-v0.6.3-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.3/2026-05-22-zen-agent-v0.6.3-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.3/2026-05-22-zen-agent-v0.6.3-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-22-zen-agent-v0.6.3-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-22-zen-agent-v0.6.3-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-22-zen-agent-v0.6.3-rollback-boundary.md");

    assert!(milestones.contains(
        "2026-05-22-zen-agent-v0.6.3-m4-external-source-trust-policy-release-closure-implementation-plan.md"
    ));
    assert!(closure.contains("credential pool"));
    assert!(closure.contains("provider profile"));
    assert!(closure.contains("external source trust policy"));
    assert!(closure.contains("cargo test -q -j 1"));
    assert!(operator.contains("credential.metadata"));
    assert!(operator.contains("provider_profile.active"));
    assert!(operator.contains("external_source_trust.policy"));
    assert!(limitations.contains("no OAuth"));
    assert!(limitations.contains("no MCP HTTP/SSE"));
    assert!(limitations.contains("no remote marketplace"));
    assert!(limitations.contains("no plugin tools"));
    assert!(limitations.contains("no write/patch/git"));
    assert!(limitations.contains("no provider/channel expansion"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("credential references"));
    assert!(rollback.contains("provider profile rows"));
    assert!(rollback.contains("trust policy rows"));
    assert!(rollback.contains("redaction guarantees"));
    assert!(design.contains(
        "v0.6.3` release closure freezes credential pool, provider profile, and external source trust policy"
    ));
}

#[test]
fn v0_6_4_release_closure_links_hook_governance_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.6/v0.6.4/2026-05-22-zen-agent-v0.6.4-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.4/2026-05-22-zen-agent-v0.6.4-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.4/2026-05-22-zen-agent-v0.6.4-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-22-zen-agent-v0.6.4-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-22-zen-agent-v0.6.4-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-22-zen-agent-v0.6.4-rollback-boundary.md");

    assert!(milestones.contains(
        "2026-05-22-zen-agent-v0.6.4-m4-hook-lifecycle-release-closure-implementation-plan.md"
    ));
    assert!(closure.contains("hook lifecycle governance baseline"));
    assert!(closure.contains("audit-only observation"));
    assert!(closure.contains("cargo test -q -j 1"));
    assert!(operator.contains("hook.lifecycle"));
    assert!(operator.contains("hook audit"));
    assert!(limitations.contains("no hook execution"));
    assert!(limitations.contains("no plugin tools"));
    assert!(limitations.contains("no write/patch/git"));
    assert!(limitations.contains("no OAuth"));
    assert!(limitations.contains("no MCP HTTP/SSE"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("hook definitions"));
    assert!(rollback.contains("hook enabled/disabled state"));
    assert!(rollback.contains("hook audit-only observations"));
    assert!(rollback.contains("trust policy rows"));
    assert!(rollback.contains("redaction guarantees"));
    assert!(design.contains("Hooks Baseline + Lifecycle Audit/Readiness"));
}

#[test]
fn v0_6_5_release_closure_links_mcp_skills_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.6/v0.6.5/2026-05-23-zen-agent-v0.6.5-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.5/2026-05-23-zen-agent-v0.6.5-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.5/2026-05-23-zen-agent-v0.6.5-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-23-zen-agent-v0.6.5-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-23-zen-agent-v0.6.5-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-23-zen-agent-v0.6.5-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-23-zen-agent-v0.6.5-m4-release-validation-notes.md",
    );

    assert!(milestones.contains(
        "2026-05-23-zen-agent-v0.6.5-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(closure.contains("MCP + Skills hardening and readiness closure"));
    assert!(closure.contains("mcp.static_config"));
    assert!(closure.contains("skills.packages"));
    assert!(closure.contains("skills.lifecycle"));
    assert!(closure.contains("cargo test -q -j 1"));
    assert!(operator.contains("MCP Readiness Evidence"));
    assert!(operator.contains("Skill Package Readiness"));
    assert!(operator.contains("Skill Lifecycle Readiness"));
    assert!(limitations.contains("no MCP HTTP/SSE"));
    assert!(limitations.contains("no OAuth"));
    assert!(limitations.contains("no remote marketplace"));
    assert!(limitations.contains("no plugin tools"));
    assert!(limitations.contains("no skill executable tools"));
    assert!(limitations.contains("no write/patch/git"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("MCP config files"));
    assert!(rollback.contains("MCP resource read evidence"));
    assert!(rollback.contains("skill package state rows"));
    assert!(rollback.contains("skill lifecycle history"));
    assert!(rollback.contains("credential references"));
    assert!(rollback.contains("external source trust policy rows"));
    assert!(rollback.contains("redaction guarantees"));
    assert!(validation.contains("Serialized Workspace Validation"));
    assert!(design.contains("MCP + Skills Hardening and Readiness Closure"));
}

#[test]
fn v0_6_6_release_closure_links_executable_pilot_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.6/v0.6.6/2026-05-24-zen-agent-v0.6.6-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.6/2026-05-24-zen-agent-v0.6.6-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.6/2026-05-24-zen-agent-v0.6.6-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-24-zen-agent-v0.6.6-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-24-zen-agent-v0.6.6-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-24-zen-agent-v0.6.6-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-24-zen-agent-v0.6.6-m4-release-validation-notes.md",
    );

    assert!(milestones.contains(
        "2026-05-24-zen-agent-v0.6.6-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(closure.contains("Local Plugin and Skill Executable Tool Pilot"));
    assert!(closure.contains("executable_sources.local"));
    assert!(closure.contains("plugins.local"));
    assert!(closure.contains("skills.executable"));
    assert!(closure.contains("local_plugin_executable"));
    assert!(closure.contains("local_skill_executable"));
    assert!(closure.contains("ToolExecutorPort"));
    assert!(closure.contains("cargo test -q -j 1"));
    assert!(operator.contains("Executable Source Readiness"));
    assert!(operator.contains("Local Plugin Executable Tools"));
    assert!(operator.contains("Local Skill Executable Tools"));
    assert!(operator.contains("Latest Execution Evidence"));
    assert!(limitations.contains("no remote marketplace"));
    assert!(limitations.contains("no OAuth"));
    assert!(limitations.contains("no MCP HTTP/SSE"));
    assert!(limitations.contains("no write/patch/git"));
    assert!(limitations.contains("no hook execution"));
    assert!(limitations.contains("no arbitrary script execution"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("executable source config"));
    assert!(rollback.contains("manifest snapshots"));
    assert!(rollback.contains("tool outcome evidence"));
    assert!(rollback.contains("trust policy rows"));
    assert!(rollback.contains("redaction guarantees"));
    assert!(validation.contains("Serialized Workspace Validation"));
    assert!(design.contains("Local Plugin and Skill Executable Tool Pilot"));
}

#[test]
fn v0_6_7_release_closure_links_coder_mutation_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.6/v0.6.7/2026-05-24-zen-agent-v0.6.7-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.7/2026-05-24-zen-agent-v0.6.7-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.7/2026-05-25-zen-agent-v0.6.7-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.6.7-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.6.7-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.6.7-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-25-zen-agent-v0.6.7-m4-release-validation-notes.md",
    );

    assert!(milestones.contains(
        "2026-05-25-zen-agent-v0.6.7-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(closure.contains("Write/Patch/Git Mutating Coder Tools Baseline"));
    assert!(closure.contains("native.fs.edit"));
    assert!(closure.contains("native.fs.patch"));
    assert!(closure.contains("native.git.status"));
    assert!(closure.contains("native.git.log"));
    assert!(closure.contains("native.git.diff"));
    assert!(closure.contains("native.git.show"));
    assert!(closure.contains("approval preview"));
    assert!(closure.contains("rollback hint"));
    assert!(closure.contains("readonly_git_summary"));
    assert!(closure.contains("cargo test -q -j 1"));
    assert!(operator.contains("Coder Mutation Readiness"));
    assert!(operator.contains("Approving Edit And Patch"));
    assert!(operator.contains("Readonly Git Context"));
    assert!(operator.contains("Manual Rollback From Hints"));
    assert!(limitations.contains("no Git commit/push/reset"));
    assert!(limitations.contains("no automatic rollback execution"));
    assert!(limitations.contains("no remote SCM or PR integration"));
    assert!(limitations.contains("no package manager mutation"));
    assert!(limitations.contains("no AST-aware refactor"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("before_hash"));
    assert!(rollback.contains("after_hash"));
    assert!(rollback.contains("rollback hint"));
    assert!(rollback.contains("approval evidence"));
    assert!(rollback.contains("tool outcome evidence"));
    assert!(validation.contains("Serialized Workspace Validation"));
    assert!(design.contains("Write/Patch/Git Mutating Coder Tools Baseline"));
}

#[test]
fn v0_7_0_release_closure_links_ecosystem_operator_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.7/v0.7.0/2026-05-25-zen-agent-v0.7.0-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.0/2026-05-25-zen-agent-v0.7.0-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.0/2026-05-25-zen-agent-v0.7.0-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.7.0-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.7.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.7.0-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-25-zen-agent-v0.7.0-m4-release-validation-notes.md",
    );

    assert!(milestones.contains(
        "2026-05-25-zen-agent-v0.7.0-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(closure.contains("Local Tools Ecosystem Productization"));
    assert!(closure.contains("local ecosystem snapshot"));
    assert!(closure.contains("skill authoring diagnostics"));
    assert!(closure.contains("MCP operator workflow"));
    assert!(closure.contains("executable source lifecycle"));
    assert!(closure.contains("service-owned snapshots"));
    assert!(closure.contains("cargo test -q -j 1"));
    assert!(operator.contains("Inspect Local Ecosystem"));
    assert!(operator.contains("Skill Authoring Diagnostics"));
    assert!(operator.contains("MCP Server Operator Workflow"));
    assert!(operator.contains("Executable Source Lifecycle"));
    assert!(operator.contains("Rollback Evidence"));
    assert!(limitations.contains("no MCP HTTP/SSE"));
    assert!(limitations.contains("no MCP OAuth"));
    assert!(limitations.contains("no remote marketplace"));
    assert!(limitations.contains("no subagent"));
    assert!(limitations.contains("no scheduler"));
    assert!(limitations.contains("no browser"));
    assert!(limitations.contains("no provider/channel expansion"));
    assert!(limitations.contains("no automatic rollback execution"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("source config snapshots"));
    assert!(rollback.contains("manifest digests"));
    assert!(rollback.contains("lifecycle history"));
    assert!(rollback.contains("tool outcome evidence"));
    assert!(rollback.contains("credential refs"));
    assert!(rollback.contains("trust policy rows"));
    assert!(validation.contains("Serialized Workspace Validation"));
    assert!(design.contains("Skills + MCP"));
}

#[test]
fn v0_7_1_release_closure_links_transport_operator_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.7/v0.7.1/2026-05-25-zen-agent-v0.7.1-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.1/2026-05-25-zen-agent-v0.7.1-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.1/2026-05-25-zen-agent-v0.7.1-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.7.1-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.7.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.7.1-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-25-zen-agent-v0.7.1-m4-release-validation-notes.md",
    );

    assert!(milestones.contains(
        "2026-05-25-zen-agent-v0.7.1-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(closure.contains("MCP HTTP/SSE Transport Expansion"));
    assert!(closure.contains("transport-aware config"));
    assert!(closure.contains("HTTP/SSE MCP client adapters"));
    assert!(closure.contains("explicit check evidence"));
    assert!(closure.contains("catalog normalization"));
    assert!(closure.contains("visible tool filtering"));
    assert!(closure.contains("service-owned snapshots"));
    assert!(closure.contains("cargo test -q -j 1"));
    assert!(operator.contains("Configure HTTP/SSE MCP Server"));
    assert!(operator.contains("Inspect Transport-Aware MCP Source"));
    assert!(operator.contains("Check HTTP/SSE MCP Server"));
    assert!(operator.contains("Interpret Transport Failures"));
    assert!(operator.contains("Disable Unsafe Endpoint"));
    assert!(operator.contains("Rollback Evidence"));
    assert!(limitations.contains("no MCP OAuth"));
    assert!(limitations.contains("no remote marketplace"));
    assert!(limitations.contains("no remote registry"));
    assert!(limitations.contains("no remote install"));
    assert!(limitations.contains("no automatic endpoint discovery"));
    assert!(limitations.contains("no subagent"));
    assert!(limitations.contains("no scheduler"));
    assert!(limitations.contains("no browser"));
    assert!(limitations.contains("no provider/channel expansion"));
    assert!(limitations.contains("no automatic rollback execution"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("transport-aware config digest"));
    assert!(rollback.contains("transport evidence"));
    assert!(rollback.contains("trust policy rows"));
    assert!(rollback.contains("credential refs"));
    assert!(rollback.contains("latest check evidence"));
    assert!(rollback.contains("tool outcome evidence"));
    assert!(validation.contains("Serialized Workspace Validation"));
    assert!(design.contains("MCP HTTP/SSE Transport Expansion"));
}

#[test]
fn v0_7_2_release_closure_links_remote_registry_operator_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.7/v0.7.2/2026-05-26-zen-agent-v0.7.2-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.2/2026-05-26-zen-agent-v0.7.2-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.2/2026-05-26-zen-agent-v0.7.2-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-26-zen-agent-v0.7.2-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-26-zen-agent-v0.7.2-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-26-zen-agent-v0.7.2-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-26-zen-agent-v0.7.2-m4-release-validation-notes.md",
    );

    assert!(milestones.contains(
        "2026-05-26-zen-agent-v0.7.2-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(closure.contains("Remote Registry / Marketplace Governance"));
    assert!(closure.contains("remote registry refresh"));
    assert!(closure.contains("install review"));
    assert!(closure.contains("staged proposal"));
    assert!(closure.contains("service-owned snapshots"));
    assert!(closure.contains("cargo test -q -j 1"));
    assert!(closure.contains(
        "docs/operations/2026-05-26-zen-agent-v0.7.2-m1-registry-vocabulary-and-trust-foundation-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-05-26-zen-agent-v0.7.2-m2-read-only-catalog-refresh-and-evidence-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-05-26-zen-agent-v0.7.2-m3-install-review-and-staged-proposal-surfaces-notes.md"
    ));
    assert!(operator.contains("Configure Remote Registry Source"));
    assert!(operator.contains("Inspect Remote Registry Readiness"));
    assert!(operator.contains("Refresh Remote Registry Catalog"));
    assert!(operator.contains("Inspect Remote Registry Entry"));
    assert!(operator.contains("Review Remote Registry Install"));
    assert!(operator.contains("Inspect Staged Proposal"));
    assert!(limitations.contains("no remote install"));
    assert!(limitations.contains("no remote execution"));
    assert!(limitations.contains("no marketplace search/ranking/recommendation"));
    assert!(limitations.contains("no MCP OAuth"));
    assert!(limitations.contains("no endpoint autodiscovery"));
    assert!(limitations.contains("no subagent"));
    assert!(limitations.contains("no scheduler"));
    assert!(limitations.contains("no browser/computer"));
    assert!(limitations.contains("no provider/channel expansion"));
    assert!(limitations.contains("no automatic rollback execution"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("source config digest"));
    assert!(rollback.contains("refresh evidence"));
    assert!(rollback.contains("catalog snapshots"));
    assert!(rollback.contains("review decisions"));
    assert!(rollback.contains("staged proposals"));
    assert!(validation.contains("Serialized Workspace Validation"));
    assert!(design.contains("Remote Registry / Marketplace Governance"));
}

#[test]
fn v0_7_3_release_closure_links_task_graph_operator_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.7/v0.7.3/2026-05-26-zen-agent-v0.7.3-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.3/2026-05-26-zen-agent-v0.7.3-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.3/2026-05-26-zen-agent-v0.7.3-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-26-zen-agent-v0.7.3-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-26-zen-agent-v0.7.3-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-26-zen-agent-v0.7.3-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-26-zen-agent-v0.7.3-m4-release-validation-notes.md",
    );

    assert!(milestones.contains(
        "2026-05-26-zen-agent-v0.7.3-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(closure.contains("Delegation / Subagent Task Graph Baseline"));
    assert!(closure.contains("task graph vocabulary"));
    assert!(closure.contains("delegated task plan"));
    assert!(closure.contains("scope narrowing"));
    assert!(closure.contains("graph diagnostics"));
    assert!(closure.contains("service-owned snapshots"));
    assert!(closure.contains("bounded parent resume projection"));
    assert!(closure.contains("cargo test -q -j 1"));
    assert!(closure.contains(
        "docs/operations/2026-05-26-zen-agent-v0.7.3-m2-delegated-task-planning-and-isolation-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-05-26-zen-agent-v0.7.3-m3-graph-progress-diagnostics-and-operator-surfaces-notes.md"
    ));
    assert!(operator.contains("Inspect Task Graph"));
    assert!(operator.contains("Create Delegated Task Plan"));
    assert!(operator.contains("Review Delegated Task Plan"));
    assert!(operator.contains("Inspect Child Task Diagnostics"));
    assert!(operator.contains("Cancel Child Or Graph"));
    assert!(operator.contains("Resume Parent From Graph Evidence"));
    assert!(limitations.contains("no free subagent"));
    assert!(limitations.contains("no cross-workspace delegation"));
    assert!(limitations.contains("no scheduler/cron"));
    assert!(limitations.contains("no raw child transcript merge"));
    assert!(limitations.contains("no automatic rollback execution"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("task graph edges"));
    assert!(rollback.contains("delegated plan decisions"));
    assert!(rollback.contains("child task records"));
    assert!(rollback.contains("task events"));
    assert!(rollback.contains("approval requests"));
    assert!(rollback.contains("budget charges"));
    assert!(validation.contains("Serialized Workspace Validation"));
    assert!(design.contains("Delegation / Subagent Task Graph Baseline"));
}

#[test]
fn v0_7_4_release_closure_links_scheduler_operator_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.7/v0.7.4/2026-05-27-zen-agent-v0.7.4-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.4/2026-05-27-zen-agent-v0.7.4-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.4/2026-05-27-zen-agent-v0.7.4-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-27-zen-agent-v0.7.4-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-27-zen-agent-v0.7.4-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-27-zen-agent-v0.7.4-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-27-zen-agent-v0.7.4-m4-release-validation-notes.md",
    );

    assert!(milestones.contains(
        "2026-05-27-zen-agent-v0.7.4-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(closure.contains("Scheduler / Cron Productization"));
    assert!(closure.contains("service-owned scheduler tick"));
    assert!(closure.contains("schedule authorization snapshot"));
    assert!(closure.contains("side-effect-free next-run preview"));
    assert!(closure.contains("stable scheduled automation dedupe"));
    assert!(closure.contains("missed-run policy"));
    assert!(closure.contains("retry/degraded evidence"));
    assert!(closure.contains("bounded task graph handoff"));
    assert!(closure.contains("cargo test -q -j 1"));
    assert!(closure.contains(
        "docs/operations/2026-05-27-zen-agent-v0.7.4-m1-scheduler-vocabulary-and-authorization-foundation-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-05-27-zen-agent-v0.7.4-m2-schedule-review-preview-and-lifecycle-surfaces-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-05-27-zen-agent-v0.7.4-m3-due-run-execution-dedupe-and-graph-handoff-notes.md"
    ));
    assert!(operator.contains("## Preview Schedule"));
    assert!(operator.contains("## Approve Or Reject Schedule"));
    assert!(operator.contains("## Activate Recurring Schedule"));
    assert!(operator.contains("## Pause Resume Or Cancel Schedule"));
    assert!(operator.contains("## Run Scheduler Tick"));
    assert!(operator.contains("## Inspect Scheduled Automation Run"));
    assert!(operator.contains("## Inspect Task Graph Handoff Evidence"));
    assert!(limitations.contains("no arbitrary cron shell"));
    assert!(limitations.contains("no model-created hidden schedule"));
    assert!(limitations.contains("no unapproved recurring job"));
    assert!(limitations.contains("no scheduled subagent executor"));
    assert!(limitations.contains("no agent pool"));
    assert!(limitations.contains("no cross-workspace scheduled execution"));
    assert!(limitations.contains("no child task permission widening"));
    assert!(limitations.contains("no provider/channel expansion"));
    assert!(limitations.contains("no MCP OAuth"));
    assert!(limitations.contains("no marketplace auto-install"));
    assert!(limitations.contains("no auto-update"));
    assert!(limitations.contains("no publisher identity, signature, rating, or review"));
    assert!(limitations.contains("no remote package payload download"));
    assert!(limitations.contains("no browser/computer/voice/vision/image"));
    assert!(limitations.contains("no ACP adapter"));
    assert!(limitations.contains("no remote SCM, PR, review comment, or CI integration"));
    assert!(limitations.contains("no Git mutating tools"));
    assert!(limitations.contains("no automatic rollback execution"));
    assert!(limitations.contains("no package manager mutation"));
    assert!(limitations.contains("no AST-aware refactor"));
    assert!(limitations.contains("no arbitrary shell repair"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("schedule intents"));
    assert!(rollback.contains("authorization decisions"));
    assert!(rollback.contains("watch triggers"));
    assert!(rollback.contains("scheduled automation runs"));
    assert!(rollback.contains("delivery attempts"));
    assert!(rollback.contains("tool calls"));
    assert!(rollback.contains("approval requests"));
    assert!(rollback.contains("budget charges"));
    assert!(rollback.contains("runtime events"));
    assert!(rollback.contains("task graph handoff evidence"));
    assert!(validation.contains("## Serialized Workspace Validation"));
    assert!(design.contains("Scheduler / Cron Productization"));
}

#[test]
fn v0_7_5_release_closure_links_anthropic_provider_operator_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.7/v0.7.5/2026-05-27-zen-agent-v0.7.5-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.5/2026-05-27-zen-agent-v0.7.5-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.5/2026-05-28-zen-agent-v0.7.5-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-28-zen-agent-v0.7.5-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-28-zen-agent-v0.7.5-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-28-zen-agent-v0.7.5-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-28-zen-agent-v0.7.5-m4-release-validation-notes.md",
    );

    assert!(milestones.contains(
        "2026-05-28-zen-agent-v0.7.5-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(closure.contains("Anthropic Provider Family Pilot"));
    assert!(closure.contains("provider API format vocabulary"));
    assert!(closure.contains("Anthropic-compatible chat model adapter"));
    assert!(closure.contains("explicit provider check"));
    assert!(closure.contains("latest provider check evidence"));
    assert!(closure.contains("service-owned provider profile snapshots"));
    assert!(closure.contains("readiness remains side-effect-free"));
    assert!(closure.contains("cargo test -q -j 1"));
    assert!(closure.contains(
        "docs/operations/2026-05-27-zen-agent-v0.7.5-m1-provider-vocabulary-and-profile-readiness-foundation-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-05-27-zen-agent-v0.7.5-m2-anthropic-adapter-and-runtime-integration-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-05-28-zen-agent-v0.7.5-m3-provider-check-and-operator-surfaces-notes.md"
    ));
    assert!(operator.contains("## Configure Anthropic Provider Profile"));
    assert!(operator.contains("## Configure Credential Reference"));
    assert!(operator.contains("## Review Provider Trust Policy"));
    assert!(operator.contains("## Inspect Provider Readiness"));
    assert!(operator.contains("## Run Explicit Provider Check"));
    assert!(operator.contains("## Switch Active Provider Or Model"));
    assert!(operator.contains("## Interpret Provider Errors"));
    assert!(operator.contains("## Confirm Thin Client Posture"));
    assert!(limitations.contains("no channel expansion"));
    assert!(limitations.contains("no Gemini"));
    assert!(limitations.contains("no Bedrock"));
    assert!(limitations.contains("no OpenRouter"));
    assert!(limitations.contains("no OAuth"));
    assert!(limitations.contains("no streaming runtime"));
    assert!(limitations.contains("no vision/image/audio/computer use"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("provider profiles"));
    assert!(rollback.contains("credential refs"));
    assert!(rollback.contains("trust policy evidence"));
    assert!(rollback.contains("provider check evidence"));
    assert!(rollback.contains("provider error diagnostics"));
    assert!(validation.contains("## Serialized Workspace Validation"));
    assert!(design.contains("Anthropic provider family pilot"));
}

#[test]
fn v0_7_6_release_closure_links_feishu_channel_operator_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.7/v0.7.6/2026-05-28-zen-agent-v0.7.6-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.6/2026-05-28-zen-agent-v0.7.6-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.6/2026-05-28-zen-agent-v0.7.6-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-28-zen-agent-v0.7.6-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-28-zen-agent-v0.7.6-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-28-zen-agent-v0.7.6-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-28-zen-agent-v0.7.6-m4-release-validation-notes.md",
    );

    assert!(milestones.contains(
        "2026-05-28-zen-agent-v0.7.6-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(closure.contains("Feishu Channel Production Pilot"));
    assert!(closure.contains("credential references only"));
    assert!(closure.contains("readiness remains side-effect-free"));
    assert!(closure.contains("explicit transport check"));
    assert!(closure.contains("callback verification"));
    assert!(closure.contains("outbound text delivery"));
    assert!(closure.contains("service-owned channel snapshots"));
    assert!(closure.contains("cargo test -q -j 1"));
    assert!(closure.contains(
        "docs/operations/2026-05-28-zen-agent-v0.7.6-m1-feishu-config-credential-trust-readiness-foundation-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-05-28-zen-agent-v0.7.6-m2-feishu-inbound-callback-and-binding-review-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-05-28-zen-agent-v0.7.6-m3-feishu-outbound-delivery-and-operator-surfaces-notes.md"
    ));
    assert!(operator.contains("## Configure Feishu Channel Profile"));
    assert!(operator.contains("## Configure Credential References"));
    assert!(operator.contains("## Configure Callback Posture"));
    assert!(operator.contains("## Inspect Feishu Readiness"));
    assert!(operator.contains("## Run Explicit Feishu Transport Check"));
    assert!(operator.contains("## Review Binding Queue"));
    assert!(operator.contains("## Queue And Tick Outbound Delivery"));
    assert!(operator.contains("## Confirm Thin Client Posture"));
    assert!(limitations.contains("no DingTalk"));
    assert!(limitations.contains("no WeCom"));
    assert!(limitations.contains("no OAuth"));
    assert!(limitations.contains("no rich text"));
    assert!(limitations.contains("no long-connection receiver"));
    assert!(limitations.contains("no provider streaming runtime"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("channel config"));
    assert!(rollback.contains("credential refs"));
    assert!(rollback.contains("callback evidence"));
    assert!(rollback.contains("binding decisions"));
    assert!(rollback.contains("delivery attempts"));
    assert!(validation.contains("## Serialized Workspace Validation"));
    assert!(design.contains("Feishu channel production pilot"));
}

#[test]
fn v0_7_7_release_closure_links_provider_runtime_operator_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.7/v0.7.7/2026-06-03-zen-agent-v0.7.7-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.7/2026-06-03-zen-agent-v0.7.7-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.7/2026-06-04-zen-agent-v0.7.7-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-04-zen-agent-v0.7.7-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-04-zen-agent-v0.7.7-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-04-zen-agent-v0.7.7-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-04-zen-agent-v0.7.7-m3-release-validation-notes.md",
    );

    assert!(closure.contains("Taiyi Provider Runtime Pilot"));
    assert!(closure.contains("default taiyi"));
    assert!(closure.contains("ZEN_AGENT_LLM_PROVIDER_IMPL=legacy"));
    assert!(closure.contains("streaming evidence"));
    assert!(closure.contains("thinking isolation"));
    assert!(closure.contains("provider usage/cost evidence"));
    assert!(closure.contains("fallback evidence"));
    assert!(closure.contains("thin-client status surfaces"));
    assert!(closure.contains(
        "docs/operations/2026-06-03-zen-agent-v0.7.7-m1-provider-runtime-foundation-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-06-03-zen-agent-v0.7.7-m2-provider-streaming-runtime-notes.md"
    ));
    assert!(operator.contains("## Inspect Provider Runtime Status"));
    assert!(operator.contains("## Confirm Streaming Evidence"));
    assert!(operator.contains("## Inspect Thinking Isolation"));
    assert!(operator.contains("## Inspect Provider Usage And Cost Evidence"));
    assert!(operator.contains("## Inspect Fallback Evidence"));
    assert!(operator.contains("## Run Provider Check"));
    assert!(operator.contains("## Confirm Thin Client Posture"));
    assert!(operator.contains("## Use Legacy Rollback"));
    assert!(operator.contains("## Confirm Redaction Guarantees"));
    assert!(limitations.contains("no Ollama production provider"));
    assert!(limitations.contains("no Gemini, Bedrock, OpenRouter, or provider family expansion"));
    assert!(limitations.contains("no taiyi-llm v0.5 governance features"));
    assert!(limitations.contains("no provider marketplace, remote vault, or policy router"));
    assert!(limitations.contains("no catalog enforcement by default"));
    assert!(limitations.contains("no provider cost-to-budget charging policy yet"));
    assert!(limitations.contains("no CLI/TUI local provider endpoint calls"));
    assert!(limitations.contains("no CLI/TUI secret reads"));
    assert!(limitations.contains("no vision/image/audio/computer use"));
    assert!(limitations.contains("no Feishu/channel expansion beyond v0.7.6"));
    assert!(limitations.contains("no automatic rollback execution"));
    assert!(limitations.contains("no remote SCM/PR/CI integration"));
    assert!(limitations.contains("no Git or package manager mutation"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("provider profiles"));
    assert!(rollback.contains("credential refs"));
    assert!(rollback.contains("provider check evidence"));
    assert!(rollback.contains("runtime events"));
    assert!(rollback.contains("streaming text/thinking/usage/cost/fallback/error evidence"));
    assert!(rollback.contains("diagnostics"));
    assert!(rollback.contains("transcripts"));
    assert!(rollback.contains("approvals"));
    assert!(rollback.contains("sandbox"));
    assert!(rollback.contains("budget"));
    assert!(rollback.contains("audit evidence"));
    assert!(rollback.contains("must not delete evidence rows"));
    assert!(rollback.contains("must not call provider endpoints from CLI/TUI"));
    assert!(rollback.contains("must not run provider checks automatically"));
    assert!(validation.contains("M3 Release Validation"));
    assert!(milestones.contains("M3"));
    assert!(design.contains("Taiyi Provider Runtime Pilot"));
}

#[test]
fn v0_7_8_release_closure_links_managed_runtime_operator_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.7/v0.7.8/2026-06-04-zen-agent-v0.7.8-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.8/2026-06-04-zen-agent-v0.7.8-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.8/2026-06-05-zen-agent-v0.7.8-release-closure.md",
    );
    let m1_notes = read_workspace_file(
        "docs/operations/2026-06-04-zen-agent-v0.7.8-m1-runtime-resolver-foundation-notes.md",
    );
    let m2_notes = read_workspace_file(
        "docs/operations/2026-06-05-zen-agent-v0.7.8-m2-managed-runtime-bootstrap-and-cache-notes.md",
    );
    let m3_notes = read_workspace_file(
        "docs/operations/2026-06-05-zen-agent-v0.7.8-m3-skill-mcp-runtime-integration-notes.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-05-zen-agent-v0.7.8-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-05-zen-agent-v0.7.8-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-05-zen-agent-v0.7.8-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-05-zen-agent-v0.7.8-m4-release-validation-notes.md",
    );

    assert!(closure.contains("Progressive Managed Runtime Bootstrap"));
    assert!(closure.contains("Node.js `22.x`"));
    assert!(closure.contains("Python `3.12.x`"));
    assert!(closure.contains("side-effect-free readiness"));
    assert!(closure.contains("auto_download_fallback = false"));
    assert!(closure.contains("explicit bootstrap workflow"));
    assert!(closure.contains("checksum"));
    assert!(closure.contains("managed cache manifest"));
    assert!(closure.contains("lock"));
    assert!(closure.contains("staging"));
    assert!(closure.contains("atomic install"));
    assert!(closure.contains("runtime-declared skill executable"));
    assert!(closure.contains("MCP stdio"));
    assert!(closure.contains("service-owned gRPC/CLI/TUI runtime status"));
    assert!(closure.contains("no default download"));
    assert!(closure.contains("no npm/pip/uv/pnpm/yarn"));
    assert!(closure.contains("no cache prune"));
    assert!(closure.contains("no Docker"));
    assert!(closure.contains("no remote marketplace execution"));
    assert!(closure.contains("disable auto-download"));
    assert!(closure.contains("manual/system path"));
    assert!(closure.contains("cargo test -q"));
    assert!(closure.contains(
        "docs/operations/2026-06-04-zen-agent-v0.7.8-m1-runtime-resolver-foundation-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-06-05-zen-agent-v0.7.8-m2-managed-runtime-bootstrap-and-cache-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-06-05-zen-agent-v0.7.8-m3-skill-mcp-runtime-integration-notes.md"
    ));
    assert!(operator.contains("## Inspect Runtime Readiness"));
    assert!(operator.contains("## List Managed Runtime Status"));
    assert!(operator.contains("## Configure Manual Runtime Path"));
    assert!(operator.contains("## Run Explicit Managed Runtime Bootstrap"));
    assert!(operator.contains("## Verify Managed Cache Hit"));
    assert!(operator.contains("## Inspect Skill Runtime Evidence"));
    assert!(operator.contains("## Inspect MCP Runtime Evidence"));
    assert!(operator.contains("## Interpret Runtime Reason Codes"));
    assert!(operator.contains("## Roll Back To System Or Manual Runtime"));
    assert!(operator.contains("## Confirm Thin Client Posture"));
    assert!(operator.contains("## Confirm Redaction Guarantees"));
    assert!(limitations.contains("no default runtime download"));
    assert!(limitations.contains("no package manager mutation"));
    assert!(limitations.contains("no cache prune"));
    assert!(limitations.contains("no plugin executable runtime integration"));
    assert!(limitations.contains("no runtime kinds beyond node/python"));
    assert!(limitations.contains("no Docker"));
    assert!(limitations.contains("no remote marketplace"));
    assert!(limitations.contains("no CLI/TUI local PATH scanning"));
    assert!(limitations.contains("no CLI/TUI local checksum truth"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("auto_download_fallback"));
    assert!(rollback.contains("runtime declarations"));
    assert!(rollback.contains("manual absolute path"));
    assert!(rollback.contains("command-only skill/MCP behavior"));
    assert!(rollback.contains("runtime cache manifests"));
    assert!(rollback.contains("bootstrap evidence"));
    assert!(rollback.contains("diagnostics"));
    assert!(rollback.contains("runtime events"));
    assert!(rollback.contains("tool outcomes"));
    assert!(rollback.contains("approvals"));
    assert!(rollback.contains("sandbox"));
    assert!(rollback.contains("budget"));
    assert!(rollback.contains("must not delete runtime cache"));
    assert!(rollback.contains("must not run bootstrap automatically"));
    assert!(validation.contains("M4 Release Validation"));
    assert!(validation.contains("Boundary Audit"));
    assert!(validation.contains("Workspace Regression"));
    assert!(milestones.contains(
        "2026-06-05-zen-agent-v0.7.8-m4-release-closure-operator-surfaces-implementation-plan.md"
    ));
    assert!(design.contains("Progressive Managed Runtime Bootstrap"));
    assert!(m1_notes.contains("side-effect-free"));
    assert!(m2_notes.contains("explicit managed runtime bootstrap"));
    assert!(m3_notes.contains("Skill/MCP Runtime Integration"));
}

#[test]
fn v0_7_9_release_closure_links_runtime_ecosystem_completion_limits_and_rollback() {
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.9/2026-06-06-zen-agent-v0.7.9-release-closure.md",
    );
    let guide =
        read_workspace_file("docs/operations/2026-06-06-zen-agent-v0.7.9-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-06-zen-agent-v0.7.9-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-06-zen-agent-v0.7.9-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-06-zen-agent-v0.7.9-m4-release-validation-notes.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");

    assert!(closure.contains("Runtime & Ecosystem Completion With Source Policy"));
    assert!(closure.contains("plugin executable runtime integration"));
    assert!(closure.contains("runtime source policy"));
    assert!(closure.contains("dependency preparation"));
    assert!(closure.contains("runtime cache lifecycle"));
    assert!(closure.contains("provider cost-to-budget policy remains default-disabled"));

    assert!(guide.contains("runtime cache cleanup"));
    assert!(guide.contains("dependency preparation proposal"));
    assert!(guide.contains("source policy"));
    assert!(guide.contains("CLI/TUI render service-owned snapshots"));

    assert!(limitations.contains("no package-manager auto-install"));
    assert!(limitations.contains("no provider cost-to-budget charging by default"));
    assert!(limitations.contains("no Docker/container sandbox productization"));
    assert!(limitations.contains("no MCP OAuth"));

    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("runtime cache manifests"));
    assert!(rollback.contains("source policy evidence"));
    assert!(rollback.contains("dependency preparation proposals"));
    assert!(rollback.contains("cleanup evidence"));
    assert!(rollback.contains("provider usage/cost evidence"));
    assert!(rollback.contains("must not delete runtime cache"));
    assert!(rollback.contains("must not run package managers"));

    assert!(validation.contains("Boundary Audit"));
    assert!(validation.contains("Workspace Regression"));
    assert!(matrix.contains("v0.7.9"));
}

#[test]
fn v0_8_0_release_closure_links_context_orchestration_limits_and_rollback() {
    let _design =
        read_workspace_file("docs/architecture/v0.8/v0.8.0/2026-06-07-zen-agent-v0.8.0-design.md");
    let _milestones = read_workspace_file(
        "docs/architecture/v0.8/v0.8.0/2026-06-07-zen-agent-v0.8.0-development-milestones.md",
    );
    let _contracts = read_workspace_file(
        "docs/architecture/v0.8/v0.8.0/2026-06-07-zen-agent-v0.8.0-context-contracts.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.8/v0.8.0/2026-06-07-zen-agent-v0.8.0-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-07-zen-agent-v0.8.0-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-07-zen-agent-v0.8.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-07-zen-agent-v0.8.0-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-07-zen-agent-v0.8.0-m4-release-validation-notes.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");

    for milestone in ["V0.8.0-M1", "V0.8.0-M2", "V0.8.0-M3", "V0.8.0-M4"] {
        assert!(closure.contains(milestone));
    }
    assert!(closure.contains("runtime events remain truth"));
    assert!(closure.contains("provider-grounded pre-call guard"));
    assert!(closure.contains("prompt section composition"));
    assert!(closure.contains("does not claim v0.8.2 candidate readiness"));

    assert!(operator.contains("context pressure"));
    assert!(operator.contains("projection / checkpoint / recovery"));
    assert!(operator.contains("service-owned"));

    assert!(limitations.contains("no selective recall"));
    assert!(limitations.contains("no complete memory write sanitization policy"));
    assert!(limitations.contains("no LLM compaction"));

    assert!(rollback.contains("v0.7.9 posture"));
    assert!(rollback.contains("preserve runtime events"));
    assert!(rollback.contains("must not promote projection to truth"));

    assert!(validation.contains("No-New-Leak Regression"));
    assert!(validation.contains("Boundary Audit"));
    assert!(validation.contains("Full Serialized Workspace Regression"));
    assert!(matrix.contains("v0.8.0-M1-context-service"));
    assert!(matrix.contains("v0.8.0-M2-provider-grounded-guard"));
    assert!(matrix.contains("v0.8.0-M3-prompt-section-composition"));
}

#[test]
fn v0_8_1_release_closure_links_memory_optimization_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.8/v0.8.1/2026-06-07-zen-agent-v0.8.1-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.8/v0.8.1/2026-06-07-zen-agent-v0.8.1-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.8/v0.8.1/2026-06-07-zen-agent-v0.8.1-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-07-zen-agent-v0.8.1-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-07-zen-agent-v0.8.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-07-zen-agent-v0.8.1-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-07-zen-agent-v0.8.1-m4-release-validation-notes.md",
    );
    let m1_notes = read_workspace_file(
        "docs/operations/2026-06-07-zen-agent-v0.8.1-m1-memory-recall-contract-notes.md",
    );
    let m2_notes = read_workspace_file(
        "docs/operations/2026-06-07-zen-agent-v0.8.1-m2-sqlite-recall-and-prompt-integration-notes.md",
    );
    let m3_notes = read_workspace_file(
        "docs/operations/2026-06-07-zen-agent-v0.8.1-m3-write-sanitization-and-retrieval-diagnostics-notes.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");

    for milestone in ["V0.8.1-M1", "V0.8.1-M2", "V0.8.1-M3", "V0.8.1-M4"] {
        assert!(closure.contains(milestone));
    }
    assert!(closure.contains("Memory Management Optimization"));
    assert!(closure.contains("MemoryRecallQuery"));
    assert!(closure.contains("recall_memories_for_context"));
    assert!(closure.contains("SQLite keyword recall"));
    assert!(closure.contains("write sanitization"));
    assert!(closure.contains("recall diagnostics"));
    assert!(closure.contains("does not claim v0.8.2 candidate readiness"));

    assert!(operator.contains("## Interpret Recall State"));
    assert!(operator.contains("## Interpret Recall Citations"));
    assert!(operator.contains("## Inspect Write Sanitization Evidence"));
    assert!(operator.contains("## Confirm Thin Client Posture"));
    assert!(operator.contains("## Confirm Redaction Guarantees"));

    assert!(limitations.contains("no embeddings"));
    assert!(limitations.contains("no vector retrieval"));
    assert!(limitations.contains("no memory tree"));
    assert!(limitations.contains("no LLM compaction"));
    assert!(limitations.contains("no archivist"));
    assert!(limitations.contains("no historical memory batch sanitization"));
    assert!(limitations.contains("score is adapter-local"));

    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("runtime events"));
    assert!(rollback.contains("memory records"));
    assert!(rollback.contains("memory evidence"));
    assert!(rollback.contains("profile facts"));
    assert!(rollback.contains("learning intents"));
    assert!(rollback.contains("diagnostics"));
    assert!(rollback.contains("must not delete historical memory"));
    assert!(rollback.contains("must not require vector or LLM infrastructure"));

    assert!(validation.contains("Boundary Audit"));
    assert!(validation.contains("No-New-Leak Evidence"));
    assert!(validation.contains("Full Serialized Workspace Regression"));
    assert!(matrix.contains("v0.8.1"));
    assert!(matrix.contains("v0.8.1-M4-release-closure"));
    assert!(matrix.contains("2026-06-07-zen-agent-v0.8.1-release-closure.md"));
    assert!(design.contains("Memory Management Optimization"));
    assert!(milestones.contains("M4"));
    assert!(milestones.contains("M4 Landing Status"));
    assert!(milestones.contains("Full Serialized Workspace Regression"));
    assert!(m1_notes.contains("MemoryRecallQuery"));
    assert!(m2_notes.contains("SQLite"));
    assert!(m3_notes.contains("write sanitization"));
}

#[test]
fn v0_8_2_release_closure_links_llm_compaction_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.8/v0.8.2/2026-06-07-zen-agent-v0.8.2-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.8/v0.8.2/2026-06-07-zen-agent-v0.8.2-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.8/v0.8.2/2026-06-07-zen-agent-v0.8.2-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-07-zen-agent-v0.8.2-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-07-zen-agent-v0.8.2-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-07-zen-agent-v0.8.2-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-07-zen-agent-v0.8.2-m4-release-validation-notes.md",
    );
    let m1_notes = read_workspace_file(
        "docs/operations/2026-06-07-zen-agent-v0.8.2-m1-llm-compaction-policy-and-summarizer-contract-notes.md",
    );
    let m2_notes = read_workspace_file(
        "docs/operations/2026-06-07-zen-agent-v0.8.2-m2-circuit-breaker-and-diagnostics-foundation-notes.md",
    );
    let m3_notes = read_workspace_file(
        "docs/operations/2026-06-07-zen-agent-v0.8.2-m3-prompt-integration-and-operator-surfaces-notes.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");

    for milestone in ["V0.8.2-M1", "V0.8.2-M2", "V0.8.2-M3", "V0.8.2-M4"] {
        assert!(closure.contains(milestone));
    }
    assert!(closure.contains("Optional LLM Compaction And Circuit Breaker"));
    assert!(closure.contains("default disabled"));
    assert!(closure.contains("deterministic fallback"));
    assert!(closure.contains("service-owned breaker"));
    assert!(closure.contains("append-only attempt evidence"));
    assert!(closure.contains("does not claim vector/archivist/backend readiness"));

    assert!(operator.contains("## Interpret LLM Compaction Policy"));
    assert!(operator.contains("## Interpret Breaker State"));
    assert!(operator.contains("## Interpret Fallback Reason"));
    assert!(operator.contains("## Confirm Deterministic Fallback"));
    assert!(operator.contains("## Confirm Thin Client Posture"));
    assert!(operator.contains("## Roll Back Safely"));

    assert!(limitations.contains("LLM compaction default disabled"));
    assert!(limitations.contains("summary is not truth"));
    assert!(limitations.contains("no embeddings"));
    assert!(limitations.contains("no vector retrieval"));
    assert!(limitations.contains("no memory tree"));
    assert!(limitations.contains("no archivist"));
    assert!(limitations.contains("no external memory backend"));
    assert!(limitations.contains("no raw provider response diagnostics"));

    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("runtime events"));
    assert!(rollback.contains("compaction checkpoints"));
    assert!(rollback.contains("llm_compaction_breakers"));
    assert!(rollback.contains("llm_compaction_attempts"));
    assert!(rollback.contains("disable LLM compaction"));
    assert!(rollback.contains("ignore additive diagnostics fields"));
    assert!(rollback.contains("must not require vector or LLM infrastructure"));

    assert!(validation.contains("Boundary Audit"));
    assert!(validation.contains("No-New-Leak Evidence"));
    assert!(validation.contains("Full Serialized Workspace Regression"));
    assert!(matrix.contains("v0.8.2-M4-release-closure"));
    assert!(design.contains("Optional LLM Compaction And Circuit Breaker"));
    assert!(milestones.contains("M4"));
    assert!(milestones.contains("M4 Landing Status"));
    assert!(m1_notes.contains("LlmCompactionPolicy"));
    assert!(m2_notes.contains("LlmCompactionBreakerState"));
    assert!(m3_notes.contains("Prompt checkpoint context"));
}

#[test]
fn v0_8_3_release_closure_links_memory_deposition_recall_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.8/v0.8.3/2026-06-21-zen-agent-v0.8.3-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.8/v0.8.3/2026-06-21-zen-agent-v0.8.3-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.8/v0.8.3/2026-06-21-zen-agent-v0.8.3-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-21-zen-agent-v0.8.3-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-21-zen-agent-v0.8.3-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-21-zen-agent-v0.8.3-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-21-zen-agent-v0.8.3-m4-release-validation-notes.md",
    );
    let m1_notes = read_workspace_file(
        "docs/operations/2026-06-21-zen-agent-v0.8.3-m1-memory-deposition-contract-notes.md",
    );
    let m2_notes = read_workspace_file(
        "docs/operations/2026-06-21-zen-agent-v0.8.3-m2-archivist-pilot-workflow-notes.md",
    );
    let m3_notes = read_workspace_file(
        "docs/operations/2026-06-21-zen-agent-v0.8.3-m3-operatorized-recall-and-deposition-surfaces-notes.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");

    for milestone in ["V0.8.3-M1", "V0.8.3-M2", "V0.8.3-M3", "V0.8.3-M4"] {
        assert!(closure.contains(milestone));
    }
    assert!(closure.contains("memory.recall_on_demand"));
    assert!(closure.contains("default disabled"));
    assert!(closure.contains("non-hot-path"));
    assert!(closure.contains("write sanitization"));
    assert!(closure.contains("does not claim vector/tree/backend readiness"));

    assert!(operator.contains("## Inspect Deposition Policy And Archivist Runs"));
    assert!(operator.contains("## Interpret Candidate State And Sanitization"));
    assert!(operator.contains("## Run Bounded Recall"));
    assert!(operator.contains("## Interpret Recall Outcome And Confidence"));
    assert!(operator.contains("## Confirm Thin Client Posture"));
    assert!(operator.contains("## Roll Back Safely"));
    assert!(operator.contains("confidence label is not recall score"));
    assert!(operator.contains("memory.recall_on_demand"));
    assert!(operator.contains("accepted_write_sanitization_posture"));

    assert!(limitations.contains("MemoryDepositionPolicy defaults disabled"));
    assert!(limitations.contains("deterministic"));
    assert!(limitations.contains("ExplicitOnly"));
    assert!(limitations.contains("no vector"));
    assert!(limitations.contains("no memory tree"));
    assert!(limitations.contains("no external memory backend"));
    assert!(limitations.contains("no LLM-assisted archivist"));
    assert!(limitations.contains("candidate/run evidence is not committed memory truth"));

    assert!(rollback.contains("memory_deposition_candidates"));
    assert!(rollback.contains("memory_deposition_runs"));
    assert!(rollback.contains("Disable MemoryDepositionPolicy"));
    assert!(rollback.contains("ignore additive"));
    assert!(rollback.contains("must not delete"));
    assert!(rollback.contains("must not require vector or LLM infrastructure"));

    assert!(validation.contains("Boundary Audit"));
    assert!(validation.contains("No-New-Leak Evidence"));
    assert!(validation.contains("Full Serialized Workspace Regression"));
    assert!(matrix.contains("v0.8.3-M4-release-closure"));
    assert!(design.contains("Memory Deposition And Operatorized Recall"));
    assert!(milestones.contains("M4"));
    assert!(milestones.contains("M4 Landing Status"));
    assert!(m1_notes.contains("MemoryDepositionPolicy"));
    assert!(m2_notes.contains("hot path"));
    assert!(m3_notes.contains("memory.recall_on_demand"));
}

#[test]
fn v0_8_4_release_closure_links_fts_recall_observability_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.8/v0.8.4/2026-06-22-zen-agent-v0.8.4-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.8/v0.8.4/2026-06-22-zen-agent-v0.8.4-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.8/v0.8.4/2026-06-22-zen-agent-v0.8.4-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-22-zen-agent-v0.8.4-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-22-zen-agent-v0.8.4-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-22-zen-agent-v0.8.4-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-22-zen-agent-v0.8.4-m4-release-validation-notes.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");

    for milestone in ["V0.8.4-M1", "V0.8.4-M2", "V0.8.4-M3", "V0.8.4-M4"] {
        assert!(closure.contains(milestone));
    }
    assert!(closure.contains("FTS5"));
    assert!(closure.contains("keyword fallback"));
    assert!(closure.contains("MemoryRecallScoreBreakdown"));
    assert!(closure.contains("scoring_version=1"));
    assert!(closure.contains("importance_boost"));
    assert!(closure.contains("ToolRule"));
    assert!(closure.contains("768"));
    assert!(closure.contains("does not claim vector/tree/backend readiness"));

    assert!(operator.contains("## Interpret Score Breakdown"));
    assert!(operator.contains("adapter-local"));
    assert!(operator.contains("non-semantic"));
    assert!(operator.contains("zen memory recall --verbose-breakdown"));
    assert!(operator.contains("ToolRule diagnostics"));
    assert!(operator.contains("thin client"));

    assert!(limitations.contains("unicode61"));
    assert!(limitations.contains("no vector"));
    assert!(limitations.contains("no memory tree"));
    assert!(limitations.contains("no external memory backend"));
    assert!(limitations.contains("no threshold trigger"));
    assert!(limitations.contains("no LLM-assisted archivist"));

    assert!(rollback.contains("memory_fts"));
    assert!(rollback.contains("memory_deposition_candidates"));
    assert!(rollback.contains("disable the FTS path"));
    assert!(rollback.contains("must not delete committed memory"));
    assert!(rollback.contains("must not require vector or LLM infrastructure"));

    assert!(validation.contains("Boundary Audit"));
    assert!(validation.contains("Full Serialized Workspace Regression"));
    assert!(matrix.contains("v0.8.4-M4-release-closure"));
    assert!(matrix.contains("2026-06-22-zen-agent-v0.8.4-release-closure.md"));
    assert!(design.contains("FTS Recall Quality And Retrieval Observability"));
    assert!(milestones.contains("M4"));
}

#[tokio::test]
async fn v0_8_4_release_validation_covers_recall_quality_and_bounded_linkage_surfaces() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;
    wait_for_serving(&endpoint).await?;

    let session_id = zen_agent_service::integration_test::seed_bounded_recall_session(
        &layout.database_url(),
        temp.path(),
    )
    .await?;

    let status =
        zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone()))
            .await?;
    assert!(status.contains("GetSessionDiagnostics"));

    let diagnostics =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id.clone(), 0, 64)
            .await?;
    assert!(diagnostics.contains("memory recall"));
    // This fixture does not build a vector index; the current execution is lexical.
    assert!(diagnostics.contains("path=fts"));
    assert!(!diagnostics.contains("path=hybrid_vector_fts"));
    assert!(diagnostics.contains(&format!(
        "memory recall breakdown: version={}",
        zen_agent_domain::RECALL_SCORING_REVISION_V1
    )));
    assert!(diagnostics.contains("breakdown"));
    assert!(diagnostics.contains("importance_boost=8"));
    assert!(diagnostics.contains("tool rule projection: state=ok"));
    assert!(!diagnostics.contains("tool-rule-grpc-secret"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

#[test]
fn v0_8_4_boundary_audit_does_not_claim_deferred_memory_backends() {
    let closure = read_workspace_file(
        "docs/architecture/v0.8/v0.8.4/2026-06-22-zen-agent-v0.8.4-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-06-22-zen-agent-v0.8.4-known-limitations.md");
    let operator =
        read_workspace_file("docs/operations/2026-06-22-zen-agent-v0.8.4-operator-guide.md");
    let source = format!(
        "{}\n{}\n{}",
        closure.to_ascii_lowercase(),
        limitations.to_ascii_lowercase(),
        operator.to_ascii_lowercase()
    );

    assert!(source.contains("no vector"));
    assert!(source.contains("no memory tree"));
    assert!(source.contains("no external memory backend"));
    assert!(source.contains("no threshold trigger"));
    assert!(source.contains("no llm-assisted archivist"));
    assert!(!source.contains("vector ready"));
    assert!(!source.contains("threshold trigger ready"));
    assert!(!source.contains("llm-assisted archivist ready"));
}

#[test]
fn v0_8_5_release_closure_links_memory_quality_loop_limits_and_rollback() {
    let design =
        read_workspace_file("docs/architecture/v0.8/v0.8.5/2026-06-23-zen-agent-v0.8.5-design.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.8/v0.8.5/2026-06-23-zen-agent-v0.8.5-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.8/v0.8.5/2026-06-23-zen-agent-v0.8.5-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-23-zen-agent-v0.8.5-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-23-zen-agent-v0.8.5-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-23-zen-agent-v0.8.5-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-23-zen-agent-v0.8.5-m4-release-validation-notes.md",
    );
    let m1_evidence = read_workspace_file(
        "docs/plans/v0.8.5/2026-06-23-zen-agent-v0.8.5-m1-implementation-evidence.md",
    );
    let m2_evidence = read_workspace_file(
        "docs/plans/v0.8.5/2026-06-23-zen-agent-v0.8.5-m2-implementation-evidence.md",
    );
    let m3_evidence = read_workspace_file(
        "docs/plans/v0.8.5/2026-06-23-zen-agent-v0.8.5-m3-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");

    for milestone in ["V0.8.5-M1", "V0.8.5-M2", "V0.8.5-M3", "V0.8.5-M4"] {
        assert!(closure.contains(milestone));
    }
    assert!(closure.contains("Memory Quality Loop"));
    assert!(closure.contains("MemoryImportanceTag"));
    assert!(closure.contains("vector_candidate_readiness"));
    assert!(closure.contains("MemoryArchivistPreset"));
    assert!(closure.contains("MemoryDepositionHygieneSnapshot"));

    assert!(operator.contains("## Interpret Importance Review"));
    assert!(operator.contains("## Interpret Recall Quality Analytics"));
    assert!(operator.contains("## Interpret Threshold Archivist And Deposition Hygiene"));
    assert!(operator.contains("## Apply Manual Operator Feedback"));
    assert!(operator.contains("## Confirm Thin Client Posture"));
    assert!(operator.contains("## Roll Back Safely"));

    assert!(limitations.contains("no vector"));
    assert!(limitations.contains("no embeddings"));
    assert!(limitations.contains("no memory tree"));
    assert!(limitations.contains("no external memory backend"));
    assert!(limitations.contains("no default-on"));
    assert!(limitations.contains("no automatic consolidation"));
    assert!(limitations.contains("no historical batch rewrite"));
    assert!(limitations.contains("no production LLM-assisted archivist"));
    assert!(limitations.contains("ToolRule"));

    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("committed memory"));
    assert!(rollback.contains("importance"));
    assert!(rollback.contains("deposition"));
    assert!(rollback.contains("runtime events"));
    assert!(rollback.contains("diagnostics"));
    assert!(rollback.contains("ExplicitOnly"));
    assert!(rollback.contains("Disabled"));
    assert!(rollback.contains("must not require vector or LLM infrastructure"));

    assert!(validation.contains("Boundary Audit"));
    assert!(validation.contains("Full Serialized Workspace Regression"));
    assert!(matrix.contains("v0.8.5-M4-release-closure"));
    assert!(matrix.contains("2026-06-23-zen-agent-v0.8.5-release-closure.md"));
    assert!(matrix.contains("2026-06-23-zen-agent-v0.8.5-operator-guide.md"));
    assert!(matrix.contains("2026-06-23-zen-agent-v0.8.5-known-limitations.md"));
    assert!(matrix.contains("2026-06-23-zen-agent-v0.8.5-rollback-boundary.md"));
    assert!(matrix.contains("2026-06-23-zen-agent-v0.8.5-m1-implementation-evidence.md"));
    assert!(matrix.contains("2026-06-23-zen-agent-v0.8.5-m2-implementation-evidence.md"));
    assert!(matrix.contains("2026-06-23-zen-agent-v0.8.5-m3-implementation-evidence.md"));
    assert!(matrix.contains("release_closure_smoke"));
    assert!(matrix.contains("cargo test -q -j 1"));
    assert!(design.contains("Memory Quality Loop"));
    assert!(milestones.contains("M4"));
    assert!(m1_evidence.contains("V0.8.5-M1"));
    assert!(m2_evidence.contains("V0.8.5-M2"));
    assert!(m3_evidence.contains("V0.8.5-M3"));
}

#[test]
fn v0_8_5_boundary_audit_keeps_memory_quality_loop_advisory_and_metadata_only() {
    let closure = read_workspace_file(
        "docs/architecture/v0.8/v0.8.5/2026-06-23-zen-agent-v0.8.5-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-06-23-zen-agent-v0.8.5-known-limitations.md");
    let operator =
        read_workspace_file("docs/operations/2026-06-23-zen-agent-v0.8.5-operator-guide.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-23-zen-agent-v0.8.5-rollback-boundary.md");
    let source = format!(
        "{}\n{}\n{}\n{}",
        closure.to_ascii_lowercase(),
        limitations.to_ascii_lowercase(),
        operator.to_ascii_lowercase(),
        rollback.to_ascii_lowercase()
    );

    assert!(source.contains("advisory"));
    assert!(source.contains("manual"));
    assert!(source.contains("background-only") || source.contains("background only"));
    assert!(
        source.contains("metadata-only")
            || source.contains("metadata only")
            || source.contains("never include raw memory")
            || source.contains("omit raw memory")
    );
    assert!(source.contains("no vector"));
    assert!(source.contains("no external memory backend"));
    assert!(source.contains("no production llm-assisted archivist"));
    assert!(!source.contains("vector ready"));
    assert!(!source.contains("vector retrieval ready"));
    assert!(!source.contains("external memory backend ready"));
    assert!(!source.contains("llm-assisted archivist ready"));
    assert!(!source.contains("production llm-assisted archivist ready"));
}

#[test]
fn v0_9_0_release_closure_links_mcp_runtime_limits_and_operator_docs() {
    let design = read_workspace_file(
        "docs/architecture/v0.9/v0.9.0/2026-06-22-zen-agent-v0.9.0-mcp-runtime-closure-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.9/v0.9.0/2026-06-22-zen-agent-v0.9.0-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.9/v0.9.0/2026-06-23-zen-agent-v0.9.0-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-23-zen-agent-v0.9.0-known-limitations.md");
    let m4_evidence = read_workspace_file(
        "docs/plans/v0.9.0/2026-06-23-zen-agent-v0.9.0-m4-implementation-evidence.md",
    );

    for milestone in ["V0.9.0-M1", "V0.9.0-M2", "V0.9.0-M3", "V0.9.0-M4"] {
        assert!(closure.contains(milestone));
    }
    assert!(closure.contains("mcp_catalog_snapshots"));
    assert!(closure.contains("allowed_tool_names"));
    assert!(closure.contains("readOnlyHint"));

    assert!(operator.contains("[[credentials]]"));
    assert!(operator.contains("[[header_bindings]]"));
    assert!(operator.contains("external-source-trust upsert"));
    assert!(operator.contains("allowed_tool_names"));
    assert!(operator.contains("tavily-search"));
    assert!(operator.contains("brave_web_search"));
    assert!(operator.contains("readOnlyHint"));
    assert!(operator.contains("ZEN_AGENT_LIVE_MCP"));
    assert!(operator.contains("mcp_catalog_snapshots"));

    assert!(limitations.contains("no OAuth"));
    assert!(limitations.contains("no write"));
    assert!(limitations.contains("no full SSE"));
    assert!(limitations.contains("no remote marketplace"));
    assert!(limitations.contains("allowed_tool_name_prefixes"));
    assert!(limitations.contains("readOnlyHint"));

    assert!(design.contains("allowed_tool_names"));
    assert!(milestones.contains("M4"));
    assert!(m4_evidence.contains("M4"));
}

#[test]
fn v0_9_0_boundary_audit_keeps_mcp_read_only_and_deferred_capabilities() {
    let closure = read_workspace_file(
        "docs/architecture/v0.9/v0.9.0/2026-06-23-zen-agent-v0.9.0-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-06-23-zen-agent-v0.9.0-known-limitations.md");
    let operator =
        read_workspace_file("docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md");
    let source = format!(
        "{}\n{}\n{}\n",
        closure.to_ascii_lowercase(),
        limitations.to_ascii_lowercase(),
        operator.to_ascii_lowercase()
    );

    assert!(source.contains("oauth") || source.contains("no oauth"));
    assert!(source.contains("write"));
    assert!(source.contains("sse"));
    assert!(source.contains("marketplace") || source.contains("auto-discovery"));
    assert!(source.contains("thin client") || source.contains("thin surfaces"));
    assert!(source.contains("readonlyhint") || source.contains("read only hint"));
    assert!(!source.contains("oauth ready"));
    assert!(!source.contains("marketplace ready"));
    assert!(!source.contains("write tool ready"));
}

#[test]
fn v0_9_1_release_closure_links_oauth_operator_limits_and_rollback() {
    let closure = read_workspace_file(
        "docs/architecture/v0.9/v0.9.1/2026-06-23-zen-agent-v0.9.1-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-23-zen-agent-v0.9.1-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-23-zen-agent-v0.9.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-23-zen-agent-v0.9.1-rollback-boundary.md");
    let source = format!("{closure}\n{operator}\n{limitations}\n{rollback}");

    for command in [
        "mcp authorize",
        "mcp authorization-status",
        "mcp revoke-authorization",
    ] {
        assert!(operator.contains(command));
    }
    for marker in [
        "REDACTED",
        "local-first",
        "additive SQLite",
        "protected-secret cleanup",
    ] {
        assert!(source.contains(marker));
    }
    for non_goal in [
        "PKCE",
        "callback listener",
        "browser launch",
        "SSE",
        "write tools",
        "background refresh",
        "live-provider",
    ] {
        assert!(source.contains(non_goal));
    }
}

#[test]
fn v0_9_2_release_closure_links_governed_expansion_operator_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.9/v0.9.2/2026-06-24-zen-agent-v0.9.2-governed-expansion-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.9/v0.9.2/2026-06-24-zen-agent-v0.9.2-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.9/v0.9.2/2026-06-24-zen-agent-v0.9.2-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-24-zen-agent-v0.9.2-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-24-zen-agent-v0.9.2-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-24-zen-agent-v0.9.2-rollback-boundary.md");
    let source =
        format!("{design}\n{milestones}\n{closure}\n{operator}\n{limitations}\n{rollback}");

    for milestone in ["V0.9.2-M1", "V0.9.2-M2", "V0.9.2-M3", "V0.9.2-M4"] {
        assert!(source.contains(milestone));
    }
    for command in [
        "mcp registry discover",
        "mcp registry inspect",
        "mcp registry approve",
        "mcp registry revoke-approval",
        "mcp registry apply",
        "mcp check",
        "respond-approval",
    ] {
        assert!(
            operator.contains(command),
            "missing operator command {command}"
        );
    }
    for contract in [
        "approved_not_applied",
        "applied_pending_check",
        "draft_digest",
        "expected_config_revision",
        "single-use approval",
        "mcp.tool.grant_missing",
        "mcp.tool.grant_expired",
        "REDACTED",
    ] {
        assert!(source.contains(contract), "missing contract {contract}");
    }
    assert!(closure.contains("2026-06-24-zen-agent-v0.9.2-m4-governed-expansion-e2e-release-closure-implementation-plan.md"));
    assert!(closure.contains("2026-06-24-zen-agent-v0.9.2-m4-implementation-evidence.md"));
}

#[test]
fn v0_9_2_boundary_audit_keeps_registry_and_mutation_governance_explicit_and_redacted() {
    let closure = read_workspace_file(
        "docs/architecture/v0.9/v0.9.2/2026-06-24-zen-agent-v0.9.2-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-06-24-zen-agent-v0.9.2-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-24-zen-agent-v0.9.2-rollback-boundary.md");
    let source = format!("{closure}\n{limitations}\n{rollback}");
    for non_goal in [
        "silent install",
        "latest",
        "semver range",
        "background registry refresh",
        "PKCE",
        "SSE",
        "HTTP/SSE mutation",
        "write_external",
        "full native git integration",
        "automatic rollback",
        "remembered approval",
        "batch approval",
    ] {
        assert!(source.contains(non_goal), "missing non-goal {non_goal}");
    }
    assert!(source.contains("retain redacted audit evidence"));
    assert!(!source.contains("registry auto-trust is supported"));
    assert!(!source.contains("remote writes are guaranteed safe"));
    assert!(!source.contains("mutation approvals are reusable"));
}

#[test]
fn v0_9_3_release_closure_links_sse_pkce_e2e_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.9/v0.9.3/2026-06-25-zen-agent-v0.9.3-transport-oauth-completion-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.9/v0.9.3/2026-06-25-zen-agent-v0.9.3-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.9/v0.9.3/2026-06-26-zen-agent-v0.9.3-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-26-zen-agent-v0.9.3-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-26-zen-agent-v0.9.3-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-26-zen-agent-v0.9.3-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-26-zen-agent-v0.9.3-m4-release-validation-notes.md",
    );
    let evidence = read_workspace_file(
        "docs/plans/v0.9.3/2026-06-26-zen-agent-v0.9.3-m4-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{operator}\n{limitations}\n{rollback}\n{validation}\n{evidence}\n{matrix}"
    );

    for milestone in ["V0.9.3-M1", "V0.9.3-M2", "V0.9.3-M3", "V0.9.3-M4"] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }
    for command in [
        "mcp authorize --pkce",
        "mcp authorization-status",
        "mcp check",
        "mcp revoke-authorization",
    ] {
        assert!(
            operator.contains(command),
            "missing operator command {command}"
        );
    }
    for contract in [
        "authorization_code_pkce",
        "loopback",
        "random port",
        "readOnlyHint=true",
        "allowed_tool_names",
        "mcp.authorization.revoked",
        "REDACTED",
        "binding digest",
        "Task 4 focused",
        "Task 5 focused",
    ] {
        assert!(source.contains(contract), "missing contract {contract}");
    }
    assert!(closure.contains(
        "2026-06-26-zen-agent-v0.9.3-m4-sse-pkce-e2e-release-closure-implementation-plan.md"
    ));
    assert!(closure.contains("2026-06-26-zen-agent-v0.9.3-m4-implementation-evidence.md"));
}

#[test]
fn v0_9_3_boundary_audit_keeps_sse_pkce_explicit_and_read_only() {
    let closure = read_workspace_file(
        "docs/architecture/v0.9/v0.9.3/2026-06-26-zen-agent-v0.9.3-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-06-26-zen-agent-v0.9.3-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-26-zen-agent-v0.9.3-rollback-boundary.md");
    let operator =
        read_workspace_file("docs/operations/2026-06-26-zen-agent-v0.9.3-operator-guide.md");
    let source = format!("{closure}\n{limitations}\n{rollback}\n{operator}");
    for non_goal in [
        "silent reconnect",
        "background refresh",
        "automatic browser launch",
        "remote callback relay",
        "wildcard callback bind",
        "cross-workspace token sharing",
        "resources/read operator surface",
        "HTTP/SSE mutation",
        "write_external",
        "automatic rollback",
        "remembered approval",
        "batch approval",
    ] {
        assert!(source.contains(non_goal), "missing non-goal {non_goal}");
    }
    for forbidden_class in [
        "raw authorization code",
        "PKCE verifier",
        "raw state",
        "raw nonce",
        "access token",
        "refresh token",
        "raw callback query",
        "raw OAuth response",
        "bearer token",
        "raw SSE event",
    ] {
        assert!(
            source.contains(forbidden_class),
            "missing redaction class {forbidden_class}"
        );
    }
    assert!(source.contains("Readiness/list/inspect remain side-effect free"));
    assert!(
        source.contains("Revoke invalidates subsequent SSE check and invoke before network send")
    );
    assert!(!source.contains("HTTP/SSE mutation is supported"));
    assert!(!source.contains("callback listener may bind 0.0.0.0"));
    assert!(!source.contains("remote callback relay is available"));
}

#[test]
fn v0_10_0_release_closure_links_context_memory_operator_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.10/v0.10.0/2026-06-27-zen-agent-v0.10.0-context-memory-optimization-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.10/v0.10.0/2026-06-27-zen-agent-v0.10.0-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.10/v0.10.0/2026-06-27-zen-agent-v0.10.0-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-27-zen-agent-v0.10.0-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-27-zen-agent-v0.10.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-27-zen-agent-v0.10.0-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-27-zen-agent-v0.10.0-release-validation-notes.md",
    );
    let evidence = read_workspace_file(
        "docs/plans/v0.10.0/2026-06-28-zen-agent-v0.10.0-m4-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{operator}\n{limitations}\n{rollback}\n{validation}\n{evidence}\n{matrix}"
    );

    for milestone in ["V0.10.0-M1", "V0.10.0-M2", "V0.10.0-M3", "V0.10.0-M4"] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }
    for contract in [
        "ContextBudgetPolicy",
        "ContextAssemblyPlan",
        "provider_usage_calibrated",
        "section trimming",
        "ContextPressureController",
        "hybrid recall candidate",
        "default-off vector",
        "optional LLM compaction",
        "deterministic fallback",
        "FTS/keyword fallback",
        "rollback boundary",
        "cargo test -q -j 1",
    ] {
        assert!(
            source.contains(contract),
            "missing v0.10.0 contract {contract}"
        );
    }
    assert!(
        closure.contains("2026-06-28-zen-agent-v0.10.0-m4-release-closure-implementation-plan.md")
    );
    assert!(closure.contains("2026-06-28-zen-agent-v0.10.0-m4-implementation-evidence.md"));
}

#[test]
fn v0_10_0_boundary_audit_keeps_default_off_vector_and_no_raw_diagnostics() {
    let closure = read_workspace_file(
        "docs/architecture/v0.10/v0.10.0/2026-06-27-zen-agent-v0.10.0-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-06-27-zen-agent-v0.10.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-27-zen-agent-v0.10.0-rollback-boundary.md");
    let operator =
        read_workspace_file("docs/operations/2026-06-27-zen-agent-v0.10.0-operator-guide.md");
    let source = format!("{closure}\n{limitations}\n{rollback}\n{operator}");
    let lower = source.to_ascii_lowercase();

    for non_goal in [
        "no default vector production",
        "no external vector database",
        "no external memory backend",
        "no memory tree",
        "no graph recall",
        "no default llm compaction",
        "no automatic memory rewrite",
        "no automatic policy tuning",
    ] {
        assert!(lower.contains(non_goal), "missing non-goal {non_goal}");
    }
    for redaction in [
        "raw prompt",
        "raw memory",
        "raw provider payload",
        "query vector",
        "embedding vector",
        "secret-like payload",
    ] {
        assert!(
            lower.contains(redaction),
            "missing redaction class {redaction}"
        );
    }
    assert!(!lower.contains("vector recall is enabled by default"));
    assert!(!lower.contains("external vector backend is production ready"));
    assert!(!lower.contains("memory tree is available"));
    assert!(!lower.contains("graph recall is available"));
    assert!(!lower.contains("llm compaction is enabled by default"));
    assert!(!lower.contains("automatic memory rewrite is supported"));
}

#[test]
fn v0_10_1_release_closure_links_reduction_orchestration_operator_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.10/v0.10.1/2026-06-28-zen-agent-v0.10.1-context-reduction-orchestration-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.10/v0.10.1/2026-06-28-zen-agent-v0.10.1-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.10/v0.10.1/2026-06-28-zen-agent-v0.10.1-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-28-zen-agent-v0.10.1-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-28-zen-agent-v0.10.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-28-zen-agent-v0.10.1-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-28-zen-agent-v0.10.1-release-validation-notes.md",
    );
    let evidence = read_workspace_file(
        "docs/plans/v0.10.1/2026-06-28-zen-agent-v0.10.1-m5-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{operator}\n{limitations}\n{rollback}\n{validation}\n{evidence}\n{matrix}"
    );

    for milestone in [
        "V0.10.1-M1",
        "V0.10.1-M2",
        "V0.10.1-M3",
        "V0.10.1-M4",
        "V0.10.1-M5",
    ] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }
    for contract in [
        "ContextReductionPolicy",
        "ContextReductionOrchestrator",
        "ReductionInvocation::ToolLoopRecheck",
        "deterministic tool result tiers",
        "ContextGuardState",
        "ContextExhausted",
        "optional LLM tool summarizer",
        "optional LLM transcript autocompact",
        "default-off",
        "deterministic fallback",
        "working.user.",
        "MemoryArchivistThresholds",
        "rollback boundary",
        "cargo test -q -j 1",
    ] {
        assert!(
            source.contains(contract),
            "missing v0.10.1 contract {contract}"
        );
    }
    assert!(
        closure.contains("2026-06-28-zen-agent-v0.10.1-m5-release-closure-implementation-plan.md")
    );
    assert!(closure.contains("2026-06-28-zen-agent-v0.10.1-m5-implementation-evidence.md"));
}

#[test]
fn v0_10_1_boundary_audit_keeps_reduction_guarded_default_off_and_no_raw_diagnostics() {
    let closure = read_workspace_file(
        "docs/architecture/v0.10/v0.10.1/2026-06-28-zen-agent-v0.10.1-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-06-28-zen-agent-v0.10.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-28-zen-agent-v0.10.1-rollback-boundary.md");
    let operator =
        read_workspace_file("docs/operations/2026-06-28-zen-agent-v0.10.1-operator-guide.md");
    let source = format!("{closure}\n{limitations}\n{rollback}\n{operator}");
    let lower = source.to_ascii_lowercase();

    for non_goal in [
        "no default llm reduction",
        "no default llm summarizer",
        "no default vector production",
        "no external vector database",
        "no external memory backend",
        "no memory tree",
        "no graph recall",
        "no automatic memory rewrite",
        "no automatic user memory commit",
        "no client-side reduction",
    ] {
        assert!(lower.contains(non_goal), "missing non-goal {non_goal}");
    }
    for redaction in [
        "raw prompt",
        "raw memory",
        "raw tool output",
        "raw summarizer prompt",
        "full summarizer output",
        "provider payload",
        "query vector",
        "embedding vector",
        "secret-like payload",
    ] {
        assert!(
            lower.contains(redaction),
            "missing redaction class {redaction}"
        );
    }
    assert!(!lower.contains("llm reduction is enabled by default"));
    assert!(!lower.contains("llm summarizer is enabled by default"));
    assert!(!lower.contains("vector recall is enabled by default"));
    assert!(!lower.contains("external vector backend is production ready"));
    assert!(!lower.contains("memory tree is available"));
    assert!(!lower.contains("graph recall is available"));
    assert!(!lower.contains("automatic memory rewrite is supported"));
    assert!(!lower.contains("clients recompute reduction"));
}

#[test]
fn v0_10_2_release_closure_links_production_orchestrator_operator_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.10/v0.10.2/2026-06-28-zen-agent-v0.10.2-production-reduction-orchestrator-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.10/v0.10.2/2026-06-28-zen-agent-v0.10.2-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.10/v0.10.2/2026-06-29-zen-agent-v0.10.2-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-29-zen-agent-v0.10.2-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-29-zen-agent-v0.10.2-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-29-zen-agent-v0.10.2-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-29-zen-agent-v0.10.2-release-validation-notes.md",
    );
    let evidence = read_workspace_file(
        "docs/plans/v0.10.2/2026-06-29-zen-agent-v0.10.2-m5-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{operator}\n{limitations}\n{rollback}\n{validation}\n{evidence}\n{matrix}"
    );

    for milestone in [
        "V0.10.2-M1",
        "V0.10.2-M2",
        "V0.10.2-M3",
        "V0.10.2-M4",
        "V0.10.2-M5",
    ] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }
    for contract in [
        "ProductionContextReductionOrchestrator",
        "ContextReductionPolicy",
        "LegacyDeterministicPreserved",
        "ReductionInvocation::ToolLoopRecheck",
        "guard-linked pipeline",
        "replay_baseline_prevents_double_microcompact",
        "ContextStatsSnapshot",
        "new_reduction_stages_enabled",
        "explicit opt-in",
        "default-off",
        "rollback boundary",
        "cargo test -q -j 1",
    ] {
        assert!(
            source.contains(contract),
            "missing v0.10.2 contract {contract}"
        );
    }
    assert!(
        closure.contains("2026-06-29-zen-agent-v0.10.2-m5-release-closure-implementation-plan.md")
    );
    assert!(closure.contains("2026-06-29-zen-agent-v0.10.2-m5-implementation-evidence.md"));
}

#[test]
fn v0_10_2_boundary_audit_keeps_production_reduction_explicit_opt_in_and_redacted() {
    let closure = read_workspace_file(
        "docs/architecture/v0.10/v0.10.2/2026-06-29-zen-agent-v0.10.2-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-06-29-zen-agent-v0.10.2-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-29-zen-agent-v0.10.2-rollback-boundary.md");
    let operator =
        read_workspace_file("docs/operations/2026-06-29-zen-agent-v0.10.2-operator-guide.md");
    let replay_contract = read_workspace_file(
        "docs/operations/2026-06-29-zen-agent-v0.10.2-replay-call-time-contract.md",
    );
    let source = format!("{closure}\n{limitations}\n{rollback}\n{operator}\n{replay_contract}");
    let lower = source.to_ascii_lowercase();

    for non_goal in [
        "no default production reduction stages",
        "no default llm reduction",
        "no default llm summarizer",
        "no default vector production",
        "no external vector database",
        "no external memory backend",
        "no memory tree",
        "no graph recall",
        "no automatic memory rewrite",
        "no automatic user memory commit",
        "no client-side reduction",
    ] {
        assert!(lower.contains(non_goal), "missing non-goal {non_goal}");
    }
    for redaction in [
        "raw prompt",
        "raw memory",
        "raw tool payload",
        "raw tool output",
        "raw summarizer prompt",
        "full summarizer output",
        "provider payload",
        "query vector",
        "embedding vector",
        "secret-like payload",
    ] {
        assert!(
            lower.contains(redaction),
            "missing redaction class {redaction}"
        );
    }
    assert!(!lower.contains("new reduction stages are enabled by default"));
    assert!(!lower.contains("llm reduction is enabled by default"));
    assert!(!lower.contains("llm summarizer is enabled by default"));
    assert!(!lower.contains("vector recall is enabled by default"));
    assert!(!lower.contains("external vector backend is production ready"));
    assert!(!lower.contains("memory tree is available"));
    assert!(!lower.contains("graph recall is available"));
    assert!(!lower.contains("automatic memory rewrite is supported"));
    assert!(!lower.contains("clients recompute reduction"));
}

#[test]
fn v0_10_3_release_closure_links_call_time_reduction_operator_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.10/v0.10.3/2026-06-29-zen-agent-v0.10.3-call-time-reduction-closure-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.10/v0.10.3/2026-06-29-zen-agent-v0.10.3-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.10/v0.10.3/2026-06-30-zen-agent-v0.10.3-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-30-zen-agent-v0.10.3-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-30-zen-agent-v0.10.3-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-30-zen-agent-v0.10.3-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-30-zen-agent-v0.10.3-release-validation-notes.md",
    );
    let evidence = read_workspace_file(
        "docs/plans/v0.10.3/2026-06-30-zen-agent-v0.10.3-m5-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{operator}\n{limitations}\n{rollback}\n{validation}\n{evidence}\n{matrix}"
    );

    for milestone in [
        "V0.10.3-M1",
        "V0.10.3-M2",
        "V0.10.3-M3",
        "V0.10.3-M4",
        "V0.10.3-M5",
    ] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }
    for contract in [
        "Call-Time Reduction Closure",
        "ReductionApplyMetadata",
        "ReductionApplyMode",
        "final pressure recheck",
        "ReductionInvocation::ToolLoopRecheck",
        "effective_units_before",
        "effective_units_after",
        "context_effective_units",
        "Canary SLO",
        "explicit opt-in",
        "default-off",
        "rollback boundary",
        "cargo test -q -j 1",
    ] {
        assert!(
            source.contains(contract),
            "missing v0.10.3 contract {contract}"
        );
    }
    assert!(
        closure.contains("2026-06-30-zen-agent-v0.10.3-m5-release-closure-implementation-plan.md")
    );
    assert!(closure.contains("2026-06-30-zen-agent-v0.10.3-m5-implementation-evidence.md"));
}

#[test]
fn v0_10_3_boundary_audit_keeps_call_time_reduction_explicit_opt_in_and_redacted() {
    let closure = read_workspace_file(
        "docs/architecture/v0.10/v0.10.3/2026-06-30-zen-agent-v0.10.3-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-06-30-zen-agent-v0.10.3-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-30-zen-agent-v0.10.3-rollback-boundary.md");
    let operator =
        read_workspace_file("docs/operations/2026-06-30-zen-agent-v0.10.3-operator-guide.md");
    let canary =
        read_workspace_file("docs/operations/2026-06-30-zen-agent-v0.10.3-canary-slo-contract.md");
    let source = format!("{closure}\n{limitations}\n{rollback}\n{operator}\n{canary}");
    let lower = source.to_ascii_lowercase();

    for non_goal in [
        "no default production reduction stages",
        "no default llm reduction",
        "no default llm summarizer",
        "no default vector production",
        "no external vector database",
        "no external memory backend",
        "no memory tree",
        "no graph recall",
        "no automatic memory rewrite",
        "no automatic user memory commit",
        "no client-side reduction apply",
    ] {
        assert!(lower.contains(non_goal), "missing non-goal {non_goal}");
    }
    for redaction in [
        "raw prompt",
        "raw memory",
        "raw tool payload",
        "raw tool output",
        "raw summarizer prompt",
        "full summarizer output",
        "provider payload",
        "query vector",
        "embedding vector",
        "secret",
        "credential",
    ] {
        assert!(
            lower.contains(redaction),
            "missing redaction class {redaction}"
        );
    }
    assert!(!lower.contains("new reduction stages are enabled by default"));
    assert!(!lower.contains("llm reduction is enabled by default"));
    assert!(!lower.contains("llm summarizer is enabled by default"));
    assert!(!lower.contains("vector recall is enabled by default"));
    assert!(!lower.contains("external vector backend is production ready"));
    assert!(!lower.contains("memory tree is available"));
    assert!(!lower.contains("graph recall is available"));
    assert!(!lower.contains("automatic memory rewrite is supported"));
    assert!(!lower.contains("clients recompute reduction"));
}

#[test]
fn v0_10_4_release_closure_links_canary_production_hardening_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.10/v0.10.4/2026-06-30-zen-agent-v0.10.4-canary-production-hardening-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.10/v0.10.4/2026-06-30-zen-agent-v0.10.4-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.10/v0.10.4/2026-07-01-zen-agent-v0.10.4-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-01-zen-agent-v0.10.4-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-01-zen-agent-v0.10.4-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-07-01-zen-agent-v0.10.4-release-validation-notes.md",
    );
    let promotion_workflow = read_workspace_file(
        "docs/operations/2026-07-01-zen-agent-v0.10.4-canary-promotion-workflow.md",
    );
    let m5_evidence = read_workspace_file(
        "docs/plans/v0.10.4/2026-07-01-zen-agent-v0.10.4-m5-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{limitations}\n{rollback}\n{validation}\n{promotion_workflow}\n{m5_evidence}\n{matrix}"
    );

    for milestone in [
        "V0.10.4-M1",
        "V0.10.4-M2",
        "V0.10.4-M3",
        "V0.10.4-M4",
        "V0.10.4-M5",
    ] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }
    for contract in [
        "Context Reduction Canary & Production Hardening",
        "limited canary-ready",
        "replay regression corpus",
        "workspace-scoped reduction policy",
        "workspace override",
        "aggregated reduction metrics",
        "ReductionMetricsRollup",
        "CanaryPromotionRecord",
        "diagnostics canary-promotion record",
        "promotion evidence",
        "rollback owner",
        "clear workspace override",
        "v0.10.3 rollback flags",
        "cargo test -q -j 1",
    ] {
        assert!(
            source.contains(contract),
            "missing v0.10.4 contract {contract}"
        );
    }
    assert!(
        closure.contains("2026-07-01-zen-agent-v0.10.4-m5-release-closure-implementation-plan.md")
    );
    assert!(closure.contains("2026-07-01-zen-agent-v0.10.4-m5-implementation-evidence.md"));
}

#[test]
fn v0_10_4_boundary_audit_keeps_canary_limited_and_redacted() {
    let closure = read_workspace_file(
        "docs/architecture/v0.10/v0.10.4/2026-07-01-zen-agent-v0.10.4-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-01-zen-agent-v0.10.4-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-01-zen-agent-v0.10.4-rollback-boundary.md");
    let promotion = read_workspace_file(
        "docs/operations/2026-07-01-zen-agent-v0.10.4-canary-promotion-workflow.md",
    );
    let source = format!("{closure}\n{limitations}\n{rollback}\n{promotion}");
    let lower = source.to_ascii_lowercase();

    for required in [
        "limited canary-ready",
        "no default-on",
        "no default production reduction",
        "no auto-promote",
        "no automatic promotion",
        "no silent rollout widening",
        "no optional llm",
        "no vector production",
        "no session-level reduction override",
        "no client-side slo recomputation",
        "no client-side reduction recomputation",
    ] {
        assert!(lower.contains(required), "missing boundary {required}");
    }
    for redaction in [
        "raw prompt",
        "raw tool payload",
        "raw tool output",
        "message content",
        "summarizer",
        "provider payload",
        "query vector",
        "embedding vector",
        "secret",
        "credential",
    ] {
        assert!(
            lower.contains(redaction),
            "missing redaction class {redaction}"
        );
    }
    assert!(!lower.contains("default-on production reduction"));
    assert!(!lower.contains("pass automatically widens rollout"));
    assert!(!lower.contains("pass applies promotion"));
    assert!(!lower.contains("auto-promote on pass"));
    assert!(!lower.contains("optional llm production"));
    assert!(!lower.contains("vector production ready"));
    assert!(!lower.contains("memory tree is available"));
    assert!(!lower.contains("graph recall is available"));
    assert!(!lower.contains("clients recompute promotion"));
}

#[test]
fn v0_11_0_release_closure_links_feishu_closed_loop_operator_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.11/v0.11.0/2026-07-06-zen-agent-v0.11.0-feishu-closed-loop-workflow-extraction-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.11/v0.11.0/2026-07-06-zen-agent-v0.11.0-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.11/v0.11.0/2026-07-06-zen-agent-v0.11.0-release-closure.md",
    );
    let notes = read_workspace_file(
        "docs/operations/2026-07-06-zen-agent-v0.11.0-feishu-closed-loop-notes.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-06-zen-agent-v0.11.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-06-zen-agent-v0.11.0-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-07-06-zen-agent-v0.11.0-release-validation-notes.md",
    );
    let evidence = read_workspace_file(
        "docs/plans/v0.11.0/2026-07-06-zen-agent-v0.11.0-m5-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{notes}\n{limitations}\n{rollback}\n{validation}\n{evidence}\n{matrix}"
    );

    for milestone in [
        "V0.11.0-M1",
        "V0.11.0-M2",
        "V0.11.0-M3",
        "V0.11.0-M4",
        "V0.11.0-M5",
    ] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }
    for contract in [
        "Feishu Closed Loop And Workflow Extraction",
        "callback remains ingress-only",
        "task completion delivery hook",
        "thread_binding_id",
        "task_completion_reply",
        "channel_delivery_ticker_enabled=false",
        "single ticker writer",
        "workflow/{ingress,binding,delivery}",
        "Scripted Feishu HTTP client is test-only",
        "rollback boundary",
        "cargo test -q -j 1",
    ] {
        assert!(
            source.contains(contract),
            "missing v0.11.0 contract {contract}"
        );
    }
    assert!(
        closure.contains("2026-07-06-zen-agent-v0.11.0-m5-release-closure-implementation-plan.md")
    );
    assert!(closure.contains("2026-07-06-zen-agent-v0.11.0-m5-implementation-evidence.md"));
}

#[test]
fn v0_11_0_boundary_audit_keeps_feishu_closed_loop_limited_and_redacted() {
    let closure = read_workspace_file(
        "docs/architecture/v0.11/v0.11.0/2026-07-06-zen-agent-v0.11.0-release-closure.md",
    );
    let notes = read_workspace_file(
        "docs/operations/2026-07-06-zen-agent-v0.11.0-feishu-closed-loop-notes.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-06-zen-agent-v0.11.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-06-zen-agent-v0.11.0-rollback-boundary.md");
    let source = format!("{closure}\n{notes}\n{limitations}\n{rollback}");
    let lower = source.to_ascii_lowercase();

    for required in [
        "no zen-agent-channeld",
        "no streaming egress",
        "no pairing ux",
        "no submitingress facade",
        "no rich media",
        "no multi-instance ticker lease",
        "no default-on ticker",
        "no callback direct send",
        "single ticker writer",
        "explicit opt-in",
    ] {
        assert!(lower.contains(required), "missing boundary {required}");
    }
    for redaction in [
        "raw prompt",
        "raw provider payload",
        "raw feishu payload",
        "raw response",
        "tenant access token",
        "app secret",
        "verification token",
        "encrypt key",
        "bearer token",
        "secret",
        "credential",
    ] {
        assert!(
            lower.contains(redaction),
            "missing redaction class {redaction}"
        );
    }
    for forbidden_claim in [
        "ticker is enabled by default",
        "multi-instance ticker is safe",
        "zen-agent-channeld is available",
        "streaming egress is available",
        "submitingress is available",
        "callback sends replies directly",
    ] {
        assert!(
            !lower.contains(forbidden_claim),
            "forbidden claim {forbidden_claim}"
        );
    }
}

#[test]
fn v0_11_1_release_closure_links_channeld_operator_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-channel-daemon-transport-registry-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md",
    );
    let operator = read_workspace_file(
        "docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md",
    );
    let evidence = read_workspace_file(
        "docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{operator}\n{limitations}\n{rollback}\n{validation}\n{evidence}\n{matrix}"
    );

    for milestone in [
        "V0.11.1-M1",
        "V0.11.1-M2",
        "V0.11.1-M3",
        "V0.11.1-M4",
        "V0.11.1-M5",
    ] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }
    for contract in [
        "Channel Daemon And Transport Registry",
        "zen-agent-channeld",
        "ForwardFeishuCallback",
        "fixture Email poll",
        "ChannelTransportRegistry",
        "service-owned delivery ticker",
        "single public callback URL",
        "DUAL_INGRESS_WARNING",
        "channeld closed-loop E2E",
        "legacy service HTTP",
        "rollback boundary",
        "cargo test -q -j 1",
    ] {
        assert!(
            source.contains(contract),
            "missing v0.11.1 contract {contract}"
        );
    }
    assert!(
        closure.contains("2026-07-07-zen-agent-v0.11.1-m5-release-closure-implementation-plan.md")
    );
    assert!(closure.contains("2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md"));
}

#[test]
fn v0_11_1_boundary_audit_keeps_channeld_thin_and_redacted() {
    let closure = read_workspace_file(
        "docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md",
    );
    let operator = read_workspace_file(
        "docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md");
    let source = format!("{closure}\n{operator}\n{limitations}\n{rollback}");
    let lower = source.to_ascii_lowercase();

    for required in [
        "no channeld runtime truth",
        "no channeld sqlite",
        "no channeld llm",
        "no channeld delivery ticker",
        "no production email",
        "no production imap",
        "no production smtp",
        "no streaming egress",
        "no worker lease",
        "no pairing ux",
        "no submitingress facade",
        "no new channel family production-ready",
        "no cross-host tls productization",
        "single public callback url",
        "explicit shared-config validation",
        "no automatic live peer discovery",
    ] {
        assert!(lower.contains(required), "missing boundary {required}");
    }
    for redaction in [
        "raw callback payload",
        "raw email body",
        "raw response",
        "tenant access token",
        "app secret",
        "verification token",
        "encrypt key",
        "bearer token",
        "secret",
        "credential",
    ] {
        assert!(
            lower.contains(redaction),
            "missing redaction class {redaction}"
        );
    }
    for forbidden_claim in [
        "channeld owns runtime truth",
        "channeld writes sqlite",
        "channeld calls llm",
        "channeld ticks delivery",
        "production imap is available",
        "production smtp is available",
        "streaming egress is available",
        "worker lease is available",
        "pairing ux is available",
        "submitingress is available",
        "new channel family is production-ready",
        "cross-host tls is production-ready",
        "automatic live peer discovery is available",
    ] {
        assert!(
            !lower.contains(forbidden_claim),
            "forbidden claim {forbidden_claim}"
        );
    }
}

#[tokio::test]
async fn v0_8_5_release_validation_covers_memory_quality_loop_operator_surfaces() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;
    wait_for_serving(&endpoint).await?;

    let (session_id, workspace_id) =
        zen_agent_service::integration_test::seed_bounded_memory_quality_loop_session(
            &layout.database_url(),
            temp.path(),
        )
        .await?;

    let diagnostics =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id.clone(), 0, 64)
            .await?;
    assert!(diagnostics.contains("memory recall"));
    assert!(diagnostics.contains("importance_boost=8"));
    assert!(diagnostics.contains("memory deposition preset:"));
    assert!(diagnostics.contains("preset=explicit_only"));
    assert!(diagnostics.contains("deposition hygiene:"));
    assert!(!diagnostics.contains("mql-secret-sentinel"));

    let quality =
        zen_agent_cli::run_memory_quality_command(endpoint.clone(), workspace_id.clone()).await?;
    assert!(quality.contains("memory quality:"));
    assert!(quality.contains("vector_candidate_readiness="));
    assert!(quality.contains("committed_importance="));
    assert!(!quality.contains("mql-secret-sentinel"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}

async fn start_session(endpoint: String) -> Result<String> {
    let mut client = SessionControlClient::connect(endpoint).await?;
    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    Ok(started.session_id)
}

async fn submit_prompt(endpoint: String, session_id: String, prompt_text: &str) -> Result<()> {
    let mut client = SessionControlClient::connect(endpoint).await?;
    client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id,
            prompt_text: prompt_text.to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;
    Ok(())
}

async fn spawn_profile_service(
    profile_dir: &Path,
) -> Result<(oneshot::Sender<()>, tokio::task::JoinHandle<Result<()>>)> {
    let config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(profile_dir.to_path_buf()),
    )?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        let listener = TcpListener::bind(config.bind_address).await?;
        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });
    Ok((shutdown_tx, server))
}

async fn wait_for_serving(endpoint: &str) -> Result<()> {
    use zen_agent_proto::control::{
        health_control_client::HealthControlClient, HealthCheckRequest,
    };

    for _ in 0..40 {
        if let Ok(mut client) = HealthControlClient::connect(endpoint.to_owned()).await {
            if let Ok(reply) = client.check(HealthCheckRequest {}).await {
                if reply.into_inner().status == "SERVING" {
                    return Ok(());
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    anyhow::bail!("service never reached SERVING")
}

async fn reserve_local_addr() -> Result<SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    Ok(listener.local_addr()?)
}

async fn force_recurring_trigger_due(db_url: &str, trigger_id: &str) -> Result<OffsetDateTime> {
    let store = SqliteRuntimeStateStore::connect(db_url).await?;
    let mut trigger = store
        .get_watch_trigger(&zen_agent_domain::WatchTriggerId(uuid::Uuid::parse_str(
            trigger_id,
        )?))
        .await?
        .expect("trigger");
    let due = OffsetDateTime::now_utc() - Duration::minutes(5);
    trigger.due_at = Some(due);
    trigger.next_due_at = Some(due);
    store.upsert_watch_trigger(trigger).await?;
    Ok(due)
}

fn write_profile_endpoints(
    layout: &zen_agent_core::LocalProfileLayout,
    addr: SocketAddr,
) -> Result<()> {
    std::fs::write(
        &layout.service_config_path,
        format!(
            r#"{{
  "bind_address":"{addr}",
  "database_url":"{}",
  "chat_model": {{
    "provider":"stub",
    "base_url":null,
    "model":null,
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30
  }}
}}"#,
            layout.database_url()
        ),
    )?;
    std::fs::write(
        &layout.client_config_path,
        format!(r#"{{"service_endpoint":"http://{addr}"}}"#),
    )?;
    Ok(())
}

fn write_v0_3_profile(layout: &zen_agent_core::LocalProfileLayout, addr: SocketAddr) -> Result<()> {
    std::fs::write(
        &layout.service_config_path,
        format!(
            r#"{{
  "bind_address":"{addr}",
  "database_url":"{}",
  "chat_model": {{
    "provider":"stub",
    "base_url":null,
    "model":"stub",
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30,
    "capabilities": {{
      "streaming":true,
      "tool_calls":true,
      "max_context_units":8000,
      "unsupported_feature_reason":null
    }},
    "models":[
      {{
        "model":"stub",
        "display_name":"Stub",
        "max_context_units":8000,
        "supports_tools":true,
        "supports_streaming":true,
        "tool_calls_unsupported_reason":null,
        "streaming_unsupported_reason":null
      }},
      {{
        "model":"stub-alt",
        "display_name":"Stub Alt",
        "max_context_units":4000,
        "supports_tools":false,
        "supports_streaming":true,
        "tool_calls_unsupported_reason":"model_unsupported",
        "streaming_unsupported_reason":null
      }}
    ]
  }}
}}"#,
            layout.database_url()
        ),
    )?;
    std::fs::write(
        &layout.client_config_path,
        format!(r#"{{"service_endpoint":"http://{addr}"}}"#),
    )?;
    Ok(())
}

fn write_v0_3_2_provider_profile(
    layout: &zen_agent_core::LocalProfileLayout,
    addr: SocketAddr,
) -> Result<()> {
    std::fs::write(
        &layout.service_config_path,
        format!(
            r#"{{
  "bind_address":"{addr}",
  "database_url":"{}",
  "chat_model": {{
    "provider":"stub",
    "base_url":null,
    "model":"stub",
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30,
    "capabilities": {{
      "streaming":true,
      "tool_calls":true,
      "max_context_units":8000,
      "unsupported_feature_reason":null
    }},
    "models":[
      {{
        "model":"stub",
        "display_name":"Stub",
        "max_context_units":8000,
        "supports_tools":true,
        "supports_streaming":true,
        "tool_calls_unsupported_reason":null,
        "streaming_unsupported_reason":null
      }},
      {{
        "model":"stub-alt",
        "display_name":"Stub Alt",
        "max_context_units":4000,
        "supports_tools":false,
        "supports_streaming":true,
        "tool_calls_unsupported_reason":"model_unsupported",
        "streaming_unsupported_reason":null
      }}
    ]
  }}
}}"#,
            layout.database_url()
        ),
    )?;
    std::fs::write(
        &layout.client_config_path,
        format!(r#"{{"service_endpoint":"http://{addr}"}}"#),
    )?;
    Ok(())
}

fn seed_default_skill_descriptors(layout: &zen_agent_core::LocalProfileLayout) -> Result<()> {
    std::fs::write(
        layout
            .profile_dir
            .join("skills")
            .join("safe-execution.json"),
        r#"{
  "name":"skill.safe-execution",
  "description":"Keep work aligned with policy, approval, and sandbox boundaries.",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"skill.safe-execution","content":"Prefer approved, budget-safe actions and surface blockers explicitly."}],
  "may_be_runtime_owner":false
}"#,
    )?;
    Ok(())
}

fn extract_field(output: &str, field: &str) -> String {
    output
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{field}: ")))
        .expect(field)
        .trim()
        .to_owned()
}

#[test]
fn v0_11_2_release_closure_links_stream_operator_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.11/v0.11.2/2026-07-07-zen-agent-v0.11.2-streaming-egress-channel-context-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.11/v0.11.2/2026-07-07-zen-agent-v0.11.2-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.11/v0.11.2/2026-07-07-zen-agent-v0.11.2-release-closure.md",
    );
    let operator = read_workspace_file(
        "docs/operations/2026-07-07-zen-agent-v0.11.2-streaming-egress-operator-guide.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.11.2-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.11.2-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-07-07-zen-agent-v0.11.2-release-validation-notes.md",
    );
    let evidence = read_workspace_file(
        "docs/plans/v0.11.2/2026-07-07-zen-agent-v0.11.2-m5-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{operator}\n{limitations}\n{rollback}\n{validation}\n{evidence}\n{matrix}"
    );

    for milestone in [
        "V0.11.2-M1",
        "V0.11.2-M2",
        "V0.11.2-M3",
        "V0.11.2-M4",
        "V0.11.2-M5",
    ] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }
    for contract in [
        "Streaming Egress And Channel Context",
        "ChannelStreamDeliveryPort",
        "delivery_target",
        "CHANNEL SOURCE EVIDENCE",
        "delivery worker lease",
        "task-scoped stream supervisor",
        "stream finalize success records service-owned outbox audit",
        "atomic fallback",
        "stream E2E",
        "worker lease evidence",
        "v0.11.0 carry-forward",
        "v0.11.1 carry-forward",
        "rollback boundary",
        "cargo test -q -j 1",
    ] {
        assert!(
            source.contains(contract),
            "missing v0.11.2 contract {contract}"
        );
    }
    assert!(
        closure.contains("2026-07-07-zen-agent-v0.11.2-m5-release-closure-implementation-plan.md")
    );
    assert!(closure.contains("2026-07-07-zen-agent-v0.11.2-m5-implementation-evidence.md"));
}

#[test]
fn v0_11_2_boundary_audit_keeps_streaming_optional_and_redacted() {
    let closure = read_workspace_file(
        "docs/architecture/v0.11/v0.11.2/2026-07-07-zen-agent-v0.11.2-release-closure.md",
    );
    let operator = read_workspace_file(
        "docs/operations/2026-07-07-zen-agent-v0.11.2-streaming-egress-operator-guide.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.11.2-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.11.2-rollback-boundary.md");
    let source = format!("{closure}\n{operator}\n{limitations}\n{rollback}");
    let lower = source.to_ascii_lowercase();

    for required in [
        "streaming default-off",
        "explicit stream configuration",
        "adapter capability required",
        "atomic fallback",
        "service-owned outbox audit",
        "delivery worker lease",
        "service-owned ticker",
        "no channeld delivery",
        "no channeld delivery ticker",
        "no channeld worker lease",
        "no pairing ux",
        "no im commands",
        "no channel trace inspect",
        "no submitingress facade",
        "no production email",
        "no production imap",
        "no production smtp",
        "no rich media production-ready",
        "no new channel family production-ready",
    ] {
        assert!(lower.contains(required), "missing boundary {required}");
    }
    for redaction in [
        "raw callback payload",
        "raw email body",
        "raw feishu payload",
        "raw provider payload",
        "raw response",
        "tenant access token",
        "app secret",
        "verification token",
        "encrypt key",
        "bearer token",
        "secret",
        "credential",
    ] {
        assert!(
            lower.contains(redaction),
            "missing redaction class {redaction}"
        );
    }
    for forbidden_claim in [
        "streaming is enabled by default",
        "streaming replaces outbox",
        "channeld owns delivery",
        "channeld ticks delivery",
        "pairing ux is available",
        "im commands are available",
        "channel trace inspect is available",
        "submitingress is available",
        "production imap is available",
        "production smtp is available",
        "rich media is production-ready",
        "new channel family is production-ready",
    ] {
        assert!(
            !lower.contains(forbidden_claim),
            "forbidden claim {forbidden_claim}"
        );
    }
}

#[test]
fn v0_11_4_release_closure_links_unified_ingress_operator_limits_and_rollback() {
    let paths = [
        "docs/architecture/v0.11/v0.11.4/2026-07-14-zen-agent-v0.11.4-unified-ingress-expansion-template-design.md",
        "docs/architecture/v0.11/v0.11.4/2026-07-14-zen-agent-v0.11.4-development-milestones.md",
        "docs/superpowers/specs/2026-07-15-v0.11.4-m5-release-closure-design.md",
        "docs/plans/v0.11.4/2026-07-14-zen-agent-v0.11.4-m1-unified-ingress-contract-foundation-implementation-plan.md",
        "docs/plans/v0.11.4/2026-07-14-zen-agent-v0.11.4-m2-application-facade-delegation-implementation-plan.md",
        "docs/plans/v0.11.4/2026-07-14-zen-agent-v0.11.4-m3-typed-transport-surface-implementation-plan.md",
        "docs/plans/v0.11.4/2026-07-15-v0.11.4-m4-implementation-plan.md",
        "docs/operations/2026-07-15-zen-agent-v0.11.4-connector-authoring-guide.md",
        "docs/operations/2026-07-15-zen-agent-v0.11.4-operator-guide.md",
        "docs/operations/2026-07-15-zen-agent-v0.11.4-known-limitations.md",
        "docs/operations/2026-07-15-zen-agent-v0.11.4-rollback-boundary.md",
        "docs/architecture/v0.11/v0.11.4/2026-07-15-zen-agent-v0.11.4-release-closure.md",
    ];
    let source = paths
        .iter()
        .map(|path| read_workspace_file(path))
        .collect::<Vec<_>>()
        .join("\n");

    for marker in [
        "V0.11.4-M1",
        "V0.11.4-M2",
        "V0.11.4-M3",
        "V0.11.4-M4",
        "V0.11.4-M5",
        "SubmitIngress",
        "SubmitGatewayPrompt",
        "SubmitChannelIngress",
        "ForwardFeishuCallback",
        "gateway route-specific result",
        "channel route-specific result",
        "service-owned binding/task/trace/outbox/governance truth",
        "Gate 1: Capability And Configuration",
        "Gate 7: Release Evidence",
        "historical planning-gap closure",
        "not release-ready",
        "Rollback",
    ] {
        assert!(source.contains(marker), "missing v0.11.4 marker: {marker}");
    }
}

#[test]
fn v0_11_4_boundary_audit_keeps_historical_closure_bounded() {
    let operator =
        read_workspace_file("docs/operations/2026-07-15-zen-agent-v0.11.4-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-07-15-zen-agent-v0.11.4-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-15-zen-agent-v0.11.4-rollback-boundary.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.11/v0.11.4/2026-07-15-zen-agent-v0.11.4-release-closure.md",
    );
    let source = format!("{operator}\n{limitations}\n{rollback}\n{closure}");
    let lower = source.to_ascii_lowercase();

    for required in [
        "thin channeld",
        "service-owned truth",
        "legacy rollback surface",
        "no binding-model merge",
        "no new channel family",
        "no rich media",
        "no oauth marketplace",
        "no data deletion",
        "raw provider payload",
        "raw email body",
        "tenant access token",
        "app secret",
        "verification token",
        "encrypt key",
        "bearer token",
        "credential",
    ] {
        assert!(
            lower.contains(required),
            "missing v0.11.4 boundary: {required}"
        );
    }

    for forbidden in [
        "submitgatewayprompt is deprecated and replaced by submittingress",
        "submitchannelingress is deprecated and replaced by submittingress",
        "gateway and channel binding models are unified",
        "telegram is production-ready",
        "dingtalk is production-ready",
        "wecom is production-ready",
        "slack is production-ready",
        "current release: v0.11.4",
    ] {
        assert!(
            !lower.contains(forbidden),
            "forbidden v0.11.4 claim: {forbidden}"
        );
    }
}
#[test]
fn v0_11_4_evidence_ledger_is_traceable_and_serialized_gate_is_deferred() {
    let validation = read_workspace_file(
        "docs/operations/2026-07-15-zen-agent-v0.11.4-release-validation-notes.md",
    );
    let evidence = read_workspace_file(
        "docs/plans/v0.11.4/2026-07-15-zen-agent-v0.11.4-m5-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let matrix_row = matrix
        .lines()
        .find(|line| line.contains("`v0.11.4-M5-release-closure`"))
        .expect("v0.11.4 M5 coverage row");
    let source = format!("{validation}\n{evidence}\n{matrix_row}");

    for marker in [
        "v0.11.4-M5-release-closure",
        "V0.11.4-M5",
        "6f4b4b9d",
        "604a7069",
        "v0.11.0 carry-forward",
        "v0.11.1 carry-forward",
        "v0.11.2 carry-forward",
        "v0.11.3 carry-forward",
        "v0.11.4 focused",
        "cargo fmt --all -- --check",
        "cargo test -q -j 1",
        "DEFERRED by explicit operator decision on 2026-07-15",
        "command not run",
        "no PASS claim",
        "residual whole-workspace regression risk remains",
        "not release-ready",
    ] {
        assert!(
            source.contains(marker),
            "missing v0.11.4 evidence marker: {marker}"
        );
    }

    let lower = source.to_ascii_lowercase();
    for forbidden in [
        "cargo test -q -j 1 | pass",
        "cargo test -q -j 1`: pass",
        "serialized workspace regression passed",
        "release-ready: yes",
    ] {
        assert!(
            !lower.contains(forbidden),
            "false M5 evidence claim: {forbidden}"
        );
    }
}
#[test]
fn v0_12_0_m4_docs_freeze_json_output_and_zen_call_contract() {
    let design = read_workspace_file(
        "docs/architecture/v0.12/v0.12.0/2026-07-07-zen-agent-v0.12.0-shared-client-foundation-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.12/v0.12.0/2026-07-07-zen-agent-v0.12.0-development-milestones.md",
    );
    let notes = read_workspace_file(
        "docs/operations/2026-07-07-zen-agent-v0.12.0-client-foundation-notes.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!("{design}\n{milestones}\n{notes}\n{matrix}");

    for required in [
        "V0.12.0-M4",
        "JSON Output And Zen Call",
        "status --json",
        "tasks --json",
        "transcript --json",
        "inspect-session --json",
        "inspect-task --json",
        "\"ok\"",
        "\"data\"",
        "\"error\"",
        "\"code\"",
        "\"message\"",
        "stdout",
        "stderr",
        "HealthControl.Check",
        "RuntimeControl.GetVersion",
        "SessionControl.GetSessionShell",
        "SessionControl.GetSession",
        "--params",
        "per-method",
        "pbjson",
        "prost-serde",
        "bins/zen-agent-cli/tests/cli_json_smoke.rs",
        "bins/zen-agent-cli/tests/cli_call_smoke.rs",
        "crates/zen-agent-client/tests/client_call_smoke.rs",
    ] {
        assert!(
            source.contains(required),
            "missing M4 docs contract {required}"
        );
    }

    for boundary in [
        "no arbitrary rpc reflection",
        "no write rpc",
        "no raw provider payload",
        "no raw mcp credential",
        "no secret",
    ] {
        assert!(
            notes.to_ascii_lowercase().contains(boundary),
            "missing M4 boundary {boundary}"
        );
    }
}

#[test]
fn v0_12_0_release_closure_links_client_foundation_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.12/v0.12.0/2026-07-07-zen-agent-v0.12.0-shared-client-foundation-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.12/v0.12.0/2026-07-07-zen-agent-v0.12.0-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.12/v0.12.0/2026-07-09-zen-agent-v0.12.0-release-closure.md",
    );
    let notes = read_workspace_file(
        "docs/operations/2026-07-07-zen-agent-v0.12.0-client-foundation-notes.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-09-zen-agent-v0.12.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-09-zen-agent-v0.12.0-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-07-09-zen-agent-v0.12.0-release-validation-notes.md",
    );
    let evidence = read_workspace_file(
        "docs/plans/v0.12.0/2026-07-09-zen-agent-v0.12.0-m5-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{notes}\n{limitations}\n{rollback}\n{validation}\n{evidence}\n{matrix}"
    );

    for milestone in [
        "V0.12.0-M1",
        "V0.12.0-M2",
        "V0.12.0-M3",
        "V0.12.0-M4",
        "V0.12.0-M5",
    ] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }

    for contract in [
        "Shared Client Foundation And Operator Output Contract",
        "zen-agent-client",
        "endpoint resolution",
        "probe",
        "ClientError",
        "CLI Client Migration",
        "TUI Client Migration And Dedup",
        "JSON Output And Zen Call",
        "status --json",
        "tasks --json",
        "transcript --json",
        "inspect-session --json",
        "inspect-task --json",
        "readonly `zen call`",
        "HealthControl.Check",
        "RuntimeControl.GetVersion",
        "SessionControl.GetSessionShell",
        "SessionControl.GetSession",
        "release smoke",
        "focused carry-forward gates",
        "boundary scans",
        "rollback boundary",
        "cargo test -q -j 1",
    ] {
        assert!(
            source.contains(contract),
            "missing v0.12.0 contract {contract}"
        );
    }

    assert!(
        closure.contains("2026-07-09-zen-agent-v0.12.0-m5-release-closure-implementation-plan.md")
    );
    assert!(closure.contains("2026-07-09-zen-agent-v0.12.0-m5-implementation-evidence.md"));
}

#[test]
fn v0_12_0_boundary_audit_keeps_clients_thin_and_json_redacted() {
    let closure = read_workspace_file(
        "docs/architecture/v0.12/v0.12.0/2026-07-09-zen-agent-v0.12.0-release-closure.md",
    );
    let notes = read_workspace_file(
        "docs/operations/2026-07-07-zen-agent-v0.12.0-client-foundation-notes.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-09-zen-agent-v0.12.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-09-zen-agent-v0.12.0-rollback-boundary.md");
    let source = format!("{closure}\n{notes}\n{limitations}\n{rollback}");
    let lower = source.to_ascii_lowercase();

    for required in [
        "cli/tui thin clients",
        "shared grpc mapping",
        "json output is explicit",
        "text output remains default",
        "readonly zen call",
        "whitelist-only",
        "per-method handwritten mapping",
        "no arbitrary rpc reflection",
        "no write rpc",
        "no tui dashboard",
        "no zen doctor",
        "no shell completion",
        "no permission e2e",
        "no zen chat repl",
        "no streaming push default",
        "no web ui",
        "no direct local feishu",
        "no direct local mcp",
        "no direct local provider api",
    ] {
        assert!(lower.contains(required), "missing boundary {required}");
    }

    for redaction in [
        "raw provider payload",
        "raw mcp credential",
        "raw response",
        "tenant access token",
        "app secret",
        "verification token",
        "encrypt key",
        "bearer token",
        "secret",
        "credential",
    ] {
        assert!(
            lower.contains(redaction),
            "missing redaction class {redaction}"
        );
    }

    for forbidden_claim in [
        "tui dashboard is available",
        "zen doctor is available",
        "shell completion is available",
        "permission e2e is complete",
        "zen chat repl is available",
        "streaming push is default",
        "web ui is available",
        "zen call accepts arbitrary methods",
        "zen call supports write rpc",
        "cli calls feishu directly",
        "tui calls feishu directly",
        "cli calls providers directly",
        "tui calls providers directly",
    ] {
        assert!(
            !lower.contains(forbidden_claim),
            "forbidden claim {forbidden_claim}"
        );
    }
}

#[test]
fn v0_12_1_release_closure_links_dashboard_operator_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.12/v0.12.1/2026-07-07-zen-agent-v0.12.1-tui-operator-dashboard-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.12/v0.12.1/2026-07-07-zen-agent-v0.12.1-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.12/v0.12.1/2026-07-09-zen-agent-v0.12.1-release-closure.md",
    );
    let operator = read_workspace_file(
        "docs/operations/2026-07-09-zen-agent-v0.12.1-tui-dashboard-operator-guide.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-09-zen-agent-v0.12.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-09-zen-agent-v0.12.1-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-07-09-zen-agent-v0.12.1-release-validation-notes.md",
    );
    let evidence = read_workspace_file(
        "docs/plans/v0.12.1/2026-07-09-zen-agent-v0.12.1-m5-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{operator}\n{limitations}\n{rollback}\n{validation}\n{evidence}\n{matrix}"
    );

    for milestone in [
        "V0.12.1-M1",
        "V0.12.1-M2",
        "V0.12.1-M3",
        "V0.12.1-M4",
        "V0.12.1-M5",
    ] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }

    for contract in [
        "TUI Operator Dashboard And Interactive Panels",
        "default Tab=Status",
        "F1-F6",
        "F6 Diagnostics",
        "single Dashboard event loop",
        "Dashboard Chat tab",
        "Channels approve/reject/reset",
        "MCP enable/disable",
        "fetch_aggregated_diagnostics",
        "legacy --view compatibility",
        "Memory Evidence remains --view memory-evidence --once",
        "operator guide",
        "known limitations",
        "rollback boundary",
        "cargo test -q -j 1",
    ] {
        assert!(
            source.contains(contract),
            "missing v0.12.1 release contract {contract}"
        );
    }

    assert!(
        closure.contains("2026-07-09-zen-agent-v0.12.1-m5-release-closure-implementation-plan.md")
    );
    assert!(closure.contains("2026-07-09-zen-agent-v0.12.1-m5-implementation-evidence.md"));
}

#[test]
fn v0_12_1_boundary_audit_keeps_dashboard_thin_compatible_and_redacted() {
    let closure = read_workspace_file(
        "docs/architecture/v0.12/v0.12.1/2026-07-09-zen-agent-v0.12.1-release-closure.md",
    );
    let operator = read_workspace_file(
        "docs/operations/2026-07-09-zen-agent-v0.12.1-tui-dashboard-operator-guide.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-09-zen-agent-v0.12.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-09-zen-agent-v0.12.1-rollback-boundary.md");
    let source = format!("{closure}\n{operator}\n{limitations}\n{rollback}");
    let lower = source.to_ascii_lowercase();

    for required in [
        "thin client",
        "zen-agent-client",
        "no local feishu api",
        "no local mcp api",
        "legacy --view remains supported",
        "memory evidence is not a dashboard tab",
        "no multiline composer",
        "no session sidebar",
        "no streaming push default",
        "no zen chat repl",
        "tenant access token",
        "app secret",
        "verification token",
        "encrypt key",
        "bearer token",
        "secret",
        "credential",
    ] {
        assert!(lower.contains(required), "missing boundary {required}");
    }

    for forbidden_claim in [
        "memory evidence dashboard tab is available",
        "multiline composer is available",
        "session sidebar is available",
        "streaming push is default",
        "zen chat repl is available",
        "tui calls feishu directly",
        "tui calls mcp directly",
        "dashboard stores binding truth",
    ] {
        assert!(
            !lower.contains(forbidden_claim),
            "forbidden claim {forbidden_claim}"
        );
    }
}

#[test]
fn v0_12_2_release_closure_links_zen_chat_operator_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.12/v0.12.2/2026-07-07-zen-agent-v0.12.2-tui-chat-experience-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.12/v0.12.2/2026-07-07-zen-agent-v0.12.2-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.12/v0.12.2/2026-07-10-zen-agent-v0.12.2-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-07-10-zen-agent-v0.12.2-chat-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-07-10-zen-agent-v0.12.2-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-10-zen-agent-v0.12.2-rollback-boundary.md");
    let plan = read_workspace_file(
        "docs/plans/v0.12.2/2026-07-10-zen-agent-v0.12.2-m5-zen-chat-repl-fallback-release-closure-implementation-plan.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{operator}\n{limitations}\n{rollback}\n{plan}\n{matrix}"
    );

    for milestone in [
        "V0.12.2-M1",
        "V0.12.2-M2",
        "V0.12.2-M3",
        "V0.12.2-M4",
        "V0.12.2-M5",
    ] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }

    for contract in [
        "zen chat",
        "zen-tui",
        "zen prompt",
        "non-TTY",
        "v0.12.2-M5-zen-chat-repl-non-tty-release-closure",
        "No Hermes full slash command registry",
        "Rollback",
        "stdout",
        "stderr",
        "/quit",
        "/approve [note]",
        "cargo test -p zen-agent-service --test release_closure_smoke v0_12_2 -q",
    ] {
        assert!(
            source.contains(contract),
            "missing v0.12.2 release contract {contract}"
        );
    }

    assert!(
        closure.contains("2026-07-10-zen-agent-v0.12.2-m5-zen-chat-repl-fallback-release-closure-implementation-plan.md")
    );
}

#[test]
fn v0_12_3_release_closure_links_quality_gates_limits_and_rollback() {
    let paths = ["docs/architecture/v0.12/v0.12.3/2026-07-07-zen-agent-v0.12.3-quality-doctor-completion-design.md", "docs/architecture/v0.12/v0.12.3/2026-07-07-zen-agent-v0.12.3-development-milestones.md", "docs/plans/v0.12.3/2026-07-07-zen-agent-v0.12.3-m1-implementation-evidence.md", "docs/plans/v0.12.3/2026-07-07-zen-agent-v0.12.3-m2-implementation-evidence.md", "docs/plans/v0.12.3/2026-07-07-zen-agent-v0.12.3-m3-implementation-evidence.md", "docs/plans/v0.12.3/2026-07-07-zen-agent-v0.12.3-m4-docs-consolidation-implementation-plan.md", "docs/plans/v0.12.3/2026-07-07-zen-agent-v0.12.3-m5-implementation-evidence.md", "docs/architecture/v0.12/2026-07-07-zen-agent-v0.12-mainline-release-closure.md", "docs/operations/2026-07-07-zen-agent-v0.12-operator-guide.md", "docs/operations/2026-07-07-zen-agent-v0.12-known-limitations.md", "docs/operations/2026-07-07-zen-agent-v0.12-rollback-boundary.md", "docs/operations/2026-07-07-zen-agent-v0.12-release-validation-notes.md", "docs/quality/test-coverage-matrix.md"];
    let source = paths
        .iter()
        .map(|path| read_workspace_file(path))
        .collect::<Vec<_>>()
        .join("\n");
    for marker in [
        "V0.12.3-M1",
        "V0.12.3-M2",
        "V0.12.3-M3",
        "V0.12.3-M4",
        "V0.12.3-M5",
        "zen doctor",
        "permission_e2e_smoke",
        "cli_completions_smoke",
        "operator-deferred",
        "not release-ready",
        "No Web UI",
        "Node/Ink TUI",
        "No Hermes full slash",
        "Rollback",
        "cargo test -p zen-agent-service --test release_closure_smoke v0_12_3 -q",
    ] {
        assert!(source.contains(marker), "missing v0.12.3 marker: {marker}");
    }
}
#[test]
fn v0_12_3_boundary_audit_keeps_operator_surface_bounded() {
    let closure = read_workspace_file(
        "docs/architecture/v0.12/2026-07-07-zen-agent-v0.12-mainline-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.12-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.12-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-07-07-zen-agent-v0.12-release-validation-notes.md",
    );
    let lower = format!("{closure}\n{limitations}\n{rollback}\n{validation}").to_ascii_lowercase();
    for required in [
        "thin client",
        "service-owned",
        "read-only",
        "operator-deferred",
        "not release-ready",
        "tenant access token",
        "app secret",
        "verification token",
        "encrypt key",
        "bearer token",
        "credential",
    ] {
        assert!(
            lower.contains(required),
            "missing v0.12.3 boundary {required}"
        );
    }
    for forbidden in [
        "web ui dashboard is available",
        "node tui is available",
        "ink tui is available",
        "hermes full slash command registry is available",
        "doctor automatically repairs",
        "dynamic session-id completion is available",
        "cargo test -q -j 1.*pass",
    ] {
        assert!(
            !lower.contains(forbidden),
            "forbidden v0.12.3 claim {forbidden}"
        );
    }
}
#[test]
fn v0_13_0_release_closure_links_skill_catalog_tui_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.13/v0.13.0/2026-07-10-zen-agent-v0.13.0-skills-current-state-projection-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.13/v0.13.0/2026-07-10-zen-agent-v0.13.0-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.13/v0.13.0/2026-07-11-zen-agent-v0.13.0-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-11-zen-agent-v0.13.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-11-zen-agent-v0.13.0-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-07-11-zen-agent-v0.13.0-release-validation-notes.md",
    );
    let evidence = read_workspace_file(
        "docs/plans/v0.13.0/2026-07-11-zen-agent-v0.13.0-m4-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{limitations}\n{rollback}\n{validation}\n{evidence}\n{matrix}"
    );

    for milestone in ["V0.13.0-M1", "V0.13.0-M2", "V0.13.0-M3", "V0.13.0-M4"] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }
    for contract in [
        "Skills Current-State Projection And Unified Catalog",
        "SkillCatalogProjection",
        "service-owned unified skill catalog projection",
        "typed reason/action reason contract",
        "projection cache",
        "ListSkillCatalog",
        "ExplainSkillCatalog",
        "zen skills list",
        "zen skills explain",
        "TUI minimal read-only summary",
        "CLI/TUI same service-owned catalog",
        "known limitations",
        "rollback boundary",
        "cargo test -p zen-agent-tui --test tui_smoke",
    ] {
        assert!(
            source.contains(contract),
            "missing v0.13.0 contract {contract}"
        );
    }
}

#[test]
fn v0_13_0_boundary_audit_keeps_skill_catalog_read_only() {
    let closure = read_workspace_file(
        "docs/architecture/v0.13/v0.13.0/2026-07-11-zen-agent-v0.13.0-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-11-zen-agent-v0.13.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-11-zen-agent-v0.13.0-rollback-boundary.md");
    let source = format!("{closure}\n{limitations}\n{rollback}");
    let lower = source.to_ascii_lowercase();

    for required in [
        "read-only",
        "service-owned truth",
        "thin client",
        "no recommendation",
        "no authoring workflow",
        "no service action planner",
        "no automatic mutation",
        "no marketplace",
        "no install",
        "no sync",
        "no local filesystem scan",
        "no sqlite read from tui",
        "tenant access token",
        "bearer token",
        "secret",
        "credential",
    ] {
        assert!(lower.contains(required), "missing boundary {required}");
    }

    for forbidden_claim in [
        "recommendations are available",
        "skills create is available",
        "daily action planner is available",
        "automatic enable is available",
        "automatic import is available",
        "automatic activate is available",
        "marketplace install is available",
        "tui owns skill catalog truth",
        "cli scans skill directories",
        "tui scans skill directories",
    ] {
        assert!(
            !lower.contains(forbidden_claim),
            "forbidden claim {forbidden_claim}"
        );
    }
}

#[test]
fn v0_13_1_release_closure_freezes_recommendation_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.13/v0.13.1/2026-07-11-zen-agent-v0.13.1-skill-recommendation-explainability-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.13/v0.13.1/2026-07-11-zen-agent-v0.13.1-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.13/v0.13.1/2026-07-11-zen-agent-v0.13.1-release-closure.md",
    );
    let validation = read_workspace_file(
        "docs/operations/2026-07-11-zen-agent-v0.13.1-release-validation-notes.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-11-zen-agent-v0.13.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-11-zen-agent-v0.13.1-rollback-boundary.md");
    let evidence = read_workspace_file(
        "docs/plans/v0.13.1/2026-07-11-zen-agent-v0.13.1-m4-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{validation}\n{limitations}\n{rollback}\n{evidence}\n{matrix}"
    );

    for marker in [
        "V0.13.1-M1",
        "V0.13.1-M2",
        "V0.13.1-M3",
        "V0.13.1-M4",
        "RecommendSkills",
        "service-owned",
        "deterministic",
        "read-only",
        "typed client",
        "known limitations",
        "rollback boundary",
        "No CLI recommendation",
        "No TUI recommendation",
        "No Chat recommendation",
        "No automatic mutation",
        "No LLM or embedding recommender",
        "No recommendation feedback writes",
        "preserve v0.13.0 catalog truth",
    ] {
        assert!(source.contains(marker), "missing v0.13.1 marker {marker}");
    }
}

#[tokio::test]
async fn v0_13_2_release_closure_freezes_authoring_limits_and_rollback() {
    let files = [
        "docs/architecture/v0.13/v0.13.2/2026-07-11-zen-agent-v0.13.2-skill-authoring-workflow-design.md",
        "docs/architecture/v0.13/v0.13.2/2026-07-11-zen-agent-v0.13.2-development-milestones.md",
        "docs/plans/v0.13.2/2026-07-12-zen-agent-v0.13.2-m4-cli-regression-release-closure-implementation-plan.md",
        "docs/architecture/v0.13/v0.13.2/2026-07-12-zen-agent-v0.13.2-release-closure.md",
        "docs/operations/2026-07-12-zen-agent-v0.13.2-release-validation-notes.md",
        "docs/operations/2026-07-12-zen-agent-v0.13.2-known-limitations.md",
        "docs/operations/2026-07-12-zen-agent-v0.13.2-rollback-boundary.md",
        "docs/plans/v0.13.2/2026-07-11-zen-agent-v0.13.2-m1-implementation-evidence.md",
        "docs/plans/v0.13.2/2026-07-11-zen-agent-v0.13.2-m2-implementation-evidence.md",
        "docs/plans/v0.13.2/2026-07-11-zen-agent-v0.13.2-m3-implementation-evidence.md",
        "docs/plans/v0.13.2/2026-07-12-zen-agent-v0.13.2-m4-implementation-evidence.md",
        "docs/quality/test-coverage-matrix.md",
    ];

    let mut content = String::new();
    for file in files {
        content.push_str(&read_workspace_file(file));
        content.push('\n');
    }

    let markers = [
        "V0.13.2-M1",
        "V0.13.2-M2",
        "V0.13.2-M3",
        "V0.13.2-M4",
        "CreateSkillPackage",
        "CheckSkillPackage",
        "DryRunSkillPackage",
        "service-owned",
        "side-effect-free",
        "typed client",
        "thin CLI",
        "No TUI authoring",
        "No Chat authoring",
        "No automatic mutation",
        "No overwrite or update",
        "No remote templates",
        "No real dry-run execution",
        "preserve operator-created packages",
        "preserve v0.13.0 catalog truth",
        "preserve v0.13.1 recommendation",
    ];

    for marker in markers {
        assert!(
            content.contains(marker),
            "Missing marker in v0.13.2 closure documents: {}",
            marker
        );
    }
}

#[test]
fn v0_13_3_release_closure_links_daily_usage_evidence_limits_and_rollback() {
    let files = [
        "docs/architecture/v0.13/v0.13.3/2026-07-12-zen-agent-v0.13.3-daily-usage-ux-design.md",
        "docs/architecture/v0.13/v0.13.3/2026-07-12-zen-agent-v0.13.3-development-milestones.md",
        "docs/architecture/v0.13/v0.13.3/2026-07-12-zen-agent-v0.13.3-release-closure.md",
        "docs/operations/2026-07-12-zen-agent-v0.13.3-release-validation-notes.md",
        "docs/operations/2026-07-12-zen-agent-v0.13.3-known-limitations.md",
        "docs/operations/2026-07-12-zen-agent-v0.13.3-rollback-boundary.md",
        "docs/operations/2026-07-12-zen-agent-v0.13.3-daily-skills-operator-guide.md",
        "docs/plans/v0.13.3/2026-07-12-zen-agent-v0.13.3-m1-implementation-evidence.md",
        "docs/plans/v0.13.3/2026-07-12-zen-agent-v0.13.3-m2-implementation-evidence.md",
        "docs/plans/v0.13.3/2026-07-12-zen-agent-v0.13.3-m3-implementation-evidence.md",
        "docs/plans/v0.13.3/2026-07-12-zen-agent-v0.13.3-m4-implementation-evidence.md",
        "docs/plans/v0.13.3/2026-07-12-zen-agent-v0.13.3-m5-implementation-evidence.md",
        "docs/quality/test-coverage-matrix.md",
    ];
    let mut content = String::new();
    for file in files {
        content.push_str(&read_workspace_file(file));
        content.push('\n');
    }

    for marker in [
        "V0.13.3-M1",
        "V0.13.3-M2",
        "V0.13.3-M3",
        "V0.13.3-M4",
        "V0.13.3-M5",
        "PreviewSkillDailyPlan",
        "service-owned",
        "read-only",
        "explicit confirmation",
        "display-only",
        "known limitations",
        "rollback boundary",
        "serialized gate deferred",
        "preserve operator-created packages",
        "preserve governance state",
    ] {
        assert!(content.contains(marker), "missing v0.13.3 marker {marker}");
    }
}

#[test]
fn v0_13_3_boundary_audit_keeps_daily_plans_read_only() {
    // extensions.rs owns the planner orchestration and delegates to recommend_skills
    let planner = read_workspace_file("crates/zen-agent-app/src/app/services/extensions.rs");
    let projection =
        read_workspace_file("crates/zen-agent-app/src/extensions/skill_daily_plan_projection.rs");
    let client = read_workspace_file("crates/zen-agent-client/src/skill.rs");
    let cli = read_workspace_file("bins/zen-agent-cli/src/commands/mod.rs");
    let chat = read_workspace_file("bins/zen-agent-cli/src/chat_repl.rs");
    let preview = read_workspace_file("crates/zen-agent-tui-app/src/preview.rs");
    let reducer = read_workspace_file("crates/zen-agent-tui-app/src/app/reducer.rs");
    let effects = read_workspace_file("crates/zen-agent-tui-app/src/effect/executor.rs");

    // Planner delegates once to recommendation; client/UI uses typed daily plan RPC
    assert!(planner.contains("recommend_skills"));
    assert!(client.contains("preview_skill_daily_plan"));
    assert!(cli.contains("preview_skill_daily_plan"));
    assert!(preview.contains("ComposerAction::ConfigureSkills"));
    assert!(reducer.contains("EffectKind::FetchSkills"));
    assert!(effects.contains("preview_skill_daily_plan"));

    for (name, source) in [
        ("projection", projection.as_str()),
        ("client", client.as_str()),
        ("cli", cli.as_str()),
        ("preview", preview.as_str()),
        ("reducer", reducer.as_str()),
        ("effects", effects.as_str()),
    ] {
        for forbidden in [
            "std::fs",
            "tokio::fs",
            "rusqlite",
            "sqlx::",
            "std::process::Command",
        ] {
            assert!(
                !source.contains(forbidden),
                "{name} gained forbidden fallback: {forbidden}"
            );
        }
    }

    for source in [&cli, &chat, &preview, &reducer, &effects] {
        for forbidden in [
            "ensure_active",
            "execute_daily_plan",
            "execute_command_hint",
        ] {
            assert!(
                !source.contains(forbidden),
                "client gained plan execution: {forbidden}"
            );
        }
    }
}

#[test]
fn v0_13_4_boundary_audit_freezes_privacy_attribution_and_advisory_governance() {
    let proto = read_workspace_file("crates/zen-agent-proto/proto/zen_agent/control_plane.proto");
    let schema = read_workspace_file("crates/zen-agent-adapters/src/sqlite/schema.rs");
    let store = read_workspace_file(
        "crates/zen-agent-adapters/src/sqlite/skill_effectiveness_feedback_store.rs",
    );
    let application =
        read_workspace_file("crates/zen-agent-app/src/learning/skill_effectiveness.rs");
    let recommendation =
        read_workspace_file("crates/zen-agent-app/src/extensions/skill_recommendation.rs");
    let grpc = read_grpc_module_sources(&workspace_root().join("bins/zen-agent-service/src/grpc.rs"));
    let client = read_workspace_file("crates/zen-agent-client/src/skill_effectiveness.rs");
    let cli = read_workspace_file("bins/zen-agent-cli/src/skill_feedback.rs");
    let chat = read_workspace_file("bins/zen-agent-cli/src/chat_repl.rs");
    let preview = read_workspace_file("crates/zen-agent-tui-app/src/preview.rs");
    let reducer = read_workspace_file("crates/zen-agent-tui-app/src/app/reducer.rs");
    let effects = read_workspace_file("crates/zen-agent-tui-app/src/effect/executor.rs");
    let schema_feedback = schema
        .split("CREATE TABLE IF NOT EXISTS skill_effectiveness_aggregates")
        .nth(1)
        .and_then(|tail| tail.split("CREATE TABLE IF NOT EXISTS tool_calls").next())
        .unwrap_or_default();
    let persisted_contract = format!("{schema_feedback}\n{store}");
    let proto_feedback_contract = proto
        .split("message RecordExplicitSkillFeedbackRequest")
        .nth(1)
        .and_then(|tail| {
            tail.split("message GetSkillEffectivenessFeedbackRequest")
                .next()
        })
        .unwrap_or_default();
    for forbidden in [
        "raw_prompt",
        "prompt_preview",
        "transcript",
        "assistant_response",
        "model_response",
        "tool_input",
        "tool_output",
        "feedback_note",
        "free_text",
        "metadata_json",
    ] {
        assert!(
            !persisted_contract.contains(forbidden),
            "forbidden persisted field: {forbidden}"
        );
        assert!(
            !proto_feedback_contract.contains(forbidden),
            "forbidden feedback transport field: {forbidden}"
        );
    }
    for marker in [
        "skill_effectiveness_aggregates",
        "skill_effectiveness_evidence",
        "skill_effectiveness_idempotency_keys",
        "checked_add",
    ] {
        assert!(
            persisted_contract.contains(marker),
            "missing bounded storage marker: {marker}"
        );
    }
    assert!(application.contains("attribute_skill_terminal_outcome"));
    for adjustment in [
        "InsufficientData => 0",
        "Healthy => 5",
        "NeedsReview => -5",
        "ConsiderDisable => -10",
    ] {
        assert!(
            recommendation.contains(adjustment),
            "missing adjustment rule: {adjustment}"
        );
    }
    for thin_client in [&grpc, &client, &cli, &chat, &preview, &reducer, &effects] {
        for forbidden in ["negative_ratio", "0.30", "0.60"] {
            assert!(
                !thin_client.contains(forbidden),
                "client-owned evaluation: {forbidden}"
            );
        }
    }
    assert!(grpc.contains("record_explicit_skill_feedback"));
    assert!(grpc.contains("get_skill_effectiveness_feedback"));
    assert!(reducer.contains("EffectKind::ExecuteOperatorMutation"));
    assert!(effects.contains("record_explicit_skill_feedback"));
    let feedback_surfaces = format!("{cli}\n{preview}\n{reducer}\n{effects}");
    for forbidden in [
        "set_skill_package_state(",
        "activate_skill_version(",
        "rollback_skill_version(",
        "command_hint.parse",
        "std::process::Command",
    ] {
        assert!(
            !feedback_surfaces.contains(forbidden),
            "feedback authority leak: {forbidden}"
        );
    }
}

#[test]
fn v0_13_4_release_closure_links_effectiveness_evidence_limits_and_rollback() {
    let paths = [
        "docs/architecture/v0.13/v0.13.4/2026-07-12-zen-agent-v0.13.4-effectiveness-release-closure-design.md",
        "docs/architecture/v0.13/v0.13.4/2026-07-12-zen-agent-v0.13.4-development-milestones.md",
        "docs/plans/v0.13.4/2026-07-13-zen-agent-v0.13.4-m5-implementation-evidence.md",
        "docs/plans/v0.13.4/2026-07-13-zen-agent-v0.13.4-m6-implementation-evidence.md",
        "docs/architecture/v0.13/v0.13.4/2026-07-13-zen-agent-v0.13.4-release-closure.md",
        "docs/operations/2026-07-13-zen-agent-v0.13.4-effectiveness-operator-guide.md",
        "docs/operations/2026-07-13-zen-agent-v0.13.4-release-validation-notes.md",
        "docs/operations/2026-07-13-zen-agent-v0.13.4-known-limitations.md",
        "docs/operations/2026-07-13-zen-agent-v0.13.4-rollback-boundary.md",
        "docs/quality/test-coverage-matrix.md",
    ];
    let content = paths
        .iter()
        .map(|path| read_workspace_file(path))
        .collect::<Vec<_>>()
        .join("\n");
    for marker in [
        "V0.13.4-M1",
        "V0.13.4-M2",
        "V0.13.4-M3",
        "V0.13.4-M4",
        "V0.13.4-M5",
        "V0.13.4-M6",
        "helpful",
        "unhelpful",
        "needs-review",
        "service-owned",
        "bounded evidence",
        "ambiguous multi-skill",
        "display-only",
        "No automatic governance",
        "No free-text feedback",
        "No guaranteed improvement",
        "No perfect attribution",
        "preserve operator-created packages",
        "preserve governance state",
        "preserve historical lifecycle effectiveness",
        "preserve v0.13.0-v0.13.3 contracts",
    ] {
        assert!(content.contains(marker), "missing v0.13.4 marker: {marker}");
    }
}

#[test]
fn v0_13_line_release_closure_preserves_all_local_skill_contracts() {
    let paths = [
        "docs/architecture/v0.13/2026-07-10-zen-agent-v0.13-local-skills-daily-platform-design.md",
        "docs/architecture/v0.13/v0.13.0/2026-07-11-zen-agent-v0.13.0-release-closure.md",
        "docs/architecture/v0.13/v0.13.1/2026-07-11-zen-agent-v0.13.1-release-closure.md",
        "docs/architecture/v0.13/v0.13.2/2026-07-12-zen-agent-v0.13.2-release-closure.md",
        "docs/architecture/v0.13/v0.13.3/2026-07-12-zen-agent-v0.13.3-release-closure.md",
        "docs/architecture/v0.13/v0.13.4/2026-07-13-zen-agent-v0.13.4-release-closure.md",
        "docs/architecture/v0.13/2026-07-13-zen-agent-v0.13-release-closure.md",
        "docs/quality/test-coverage-matrix.md",
    ];
    let content = paths
        .iter()
        .map(|path| read_workspace_file(path))
        .collect::<Vec<_>>()
        .join("\n");
    for marker in [
        "v0.13.0 unified catalog",
        "v0.13.1 deterministic recommendation",
        "v0.13.2 authoring workflow",
        "v0.13.3 daily usage UX",
        "v0.13.4 effectiveness feedback",
        "local-only",
        "No remote marketplace",
        "No arbitrary script execution",
    ] {
        assert!(content.contains(marker), "missing v0.13 marker: {marker}");
    }
}

#[test]
fn v0_14_0_release_closure_links_scheduler_evidence_limits_and_rollback() {
    let paths = [
        "docs/architecture/v0.14/v0.14.0/2026-07-15-zen-agent-v0.14.0-unattended-scheduler-runtime-design.md",
        "docs/architecture/v0.14/v0.14.0/2026-07-15-zen-agent-v0.14.0-development-milestones.md",
        "docs/architecture/v0.14/v0.14.0/2026-07-15-zen-agent-v0.14.0-release-closure.md",
        "docs/operations/2026-07-15-zen-agent-v0.14.0-scheduler-operator-guide.md",
        "docs/operations/2026-07-15-zen-agent-v0.14.0-known-limitations.md",
        "docs/operations/2026-07-15-zen-agent-v0.14.0-rollback-boundary.md",
        "docs/operations/2026-07-15-zen-agent-v0.14.0-release-validation-notes.md",
        "docs/plans/v0.14.0/2026-07-15-zen-agent-v0.14.0-m1-implementation-evidence.md",
        "docs/plans/v0.14.0/2026-07-15-zen-agent-v0.14.0-m2-implementation-evidence.md",
        "docs/plans/v0.14.0/2026-07-15-zen-agent-v0.14.0-m3-implementation-evidence.md",
        "docs/plans/v0.14.0/2026-07-15-zen-agent-v0.14.0-m4-implementation-evidence.md",
        "docs/plans/v0.14.0/2026-07-16-zen-agent-v0.14.0-m5-implementation-evidence.md",
        "docs/plans/v0.14.0/2026-07-16-zen-agent-v0.14.0-m6-implementation-evidence.md",
        "docs/quality/test-coverage-matrix.md",
    ];
    let content = paths
        .iter()
        .map(|path| read_workspace_file(path))
        .collect::<Vec<_>>()
        .join("\n");
    for marker in [
        "V0.14.0-M1",
        "V0.14.0-M2",
        "V0.14.0-M3",
        "V0.14.0-M4",
        "V0.14.0-M5",
        "V0.14.0-M6",
        "service-owned unified scheduler supervisor",
        "atomic claim",
        "lease",
        "fencing",
        "durable reservation",
        "idempotent action",
        "retry/dead-letter",
        "recover-stale preview/apply",
        "SchedulerControl",
        "zen scheduler status",
        "zen scheduler queue",
        "zen scheduler inspect",
        "zen scheduler retry",
        "zen scheduler cancel",
        "zen scheduler recover-stale preview",
        "zen scheduler recover-stale apply",
        "scheduler_runtime_smoke",
        "release_closure_smoke",
        "known limitations",
        "rollback boundary",
        "preserve scheduler evidence",
    ] {
        assert!(
            content.contains(marker),
            "missing v0.14.0 release marker: {marker}"
        );
    }
}

#[test]
fn v0_14_0_boundary_audit_freezes_scheduler_authority_privacy_and_false_claims() {
    let proto = read_workspace_file("crates/zen-agent-proto/proto/zen_agent/control_plane.proto");
    let client = read_workspace_file("crates/zen-agent-client/src/scheduler.rs");
    let cli_args = read_workspace_file("bins/zen-agent-cli/src/args/mod.rs");
    let cli_lib = read_workspace_file("bins/zen-agent-cli/src/lib.rs");
    let app_service = read_workspace_file("crates/zen-agent-scheduler/src/service.rs");
    let app_snapshot = read_workspace_file("crates/zen-agent-scheduler/src/snapshot.rs");
    let closure = read_workspace_file(
        "docs/architecture/v0.14/v0.14.0/2026-07-15-zen-agent-v0.14.0-release-closure.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-15-zen-agent-v0.14.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-15-zen-agent-v0.14.0-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-07-15-zen-agent-v0.14.0-release-validation-notes.md",
    );

    let cli_scheduler = cli_args
        .split("pub(crate) enum SchedulerCommand")
        .nth(1)
        .and_then(|tail| tail.split("pub(crate) enum ChannelResetCommand").next())
        .unwrap_or_default();
    let cli_rendering = cli_lib
        .split("pub fn format_scheduler_health_label")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn run_status_command").next())
        .unwrap_or_default();
    let client_surface = format!("{client}\n{cli_scheduler}\n{cli_rendering}");
    for forbidden in [
        "sqlx::",
        "Sqlite",
        "fencing_token",
        "claimed_by",
        "holder_id",
        "claim_due",
        "recover_expired",
        "--force",
        "assume-succeeded",
        "replay-anyway",
    ] {
        assert!(
            !client_surface.contains(forbidden),
            "scheduler client/CLI owns forbidden authority: {forbidden}"
        );
    }

    let scheduler_proto = proto
        .split("enum SchedulerHealthState")
        .nth(1)
        .and_then(|tail| tail.split("service HealthControl").next())
        .unwrap_or_default();
    let exposed_scheduler_surface =
        format!("{scheduler_proto}\n{client}\n{cli_rendering}\n{app_service}\n{app_snapshot}");
    for forbidden in [
        "payload_json",
        "output_json",
        "prompt_text",
        "tool_args",
        "tool_result",
        "provider_response",
        "credential",
        "raw_error",
        "fencing_token",
        "holder_id",
    ] {
        assert!(
            !exposed_scheduler_surface.contains(forbidden),
            "scheduler release surface exposes protected data: {forbidden}"
        );
    }

    let docs = format!("{closure}\n{limitations}\n{rollback}\n{validation}");
    for required in [
        "No provider global exactly-once",
        "No arbitrary cron shell",
        "No scheduled subagent executor",
        "No external scheduler",
        "No HA database",
        "No cross-region coordination",
        "No default-on scheduled side effects",
        "Stewardship unattended worker remains opt-in/default-off",
        "No approval bypass",
        "No prompt guard bypass",
        "No autonomy bypass",
        "No budget bypass",
        "No sandbox bypass",
        "No channel/tool scope bypass",
        "preserve Background Job rows",
        "preserve Scheduled Automation rows",
        "preserve leases",
        "preserve fencing evidence",
        "preserve dead-letter evidence",
        "preserve scheduler operator audit events",
        "preserve recovery preview/audit evidence",
    ] {
        assert!(
            docs.contains(required),
            "missing v0.14.0 boundary text: {required}"
        );
    }
    for forbidden_claim in [
        "provider global exactly-once is available",
        "arbitrary cron shell is available",
        "scheduled subagent executor is available",
        "external scheduler is required",
        "HA database is implemented",
        "scheduled side effects are default-on",
        "approval bypass is supported",
        "rollback deletes scheduler evidence",
    ] {
        assert!(
            !docs.contains(forbidden_claim),
            "forbidden v0.14.0 release claim: {forbidden_claim}"
        );
    }
}

#[test]
fn v0_15_6_model_reliability_api_is_additive_typed_and_secret_free() {
    let proto = read_workspace_file("crates/zen-agent-proto/proto/zen_agent/control_plane.proto");
    let grpc = read_grpc_module_sources(&workspace_root().join("bins/zen-agent-service/src/grpc.rs"));
    let client = read_workspace_file("crates/zen-agent-client/src/mapping.rs");

    let reliability_proto = proto
        .split_once("message ModelReliabilitySnapshot {")
        .and_then(|(_, tail)| tail.split_once("\n}"))
        .map(|(block, _)| block)
        .expect("ModelReliabilitySnapshot block");
    let terminal_proto = proto
        .split_once("message AssistantTerminalSnapshot {")
        .and_then(|(_, tail)| tail.split_once("\n}"))
        .map(|(block, _)| block)
        .expect("AssistantTerminalSnapshot block");

    for required in [
        "optional ModelReliabilitySnapshot model_reliability = 138;",
        "optional AssistantTerminalSnapshot assistant_terminal = 139;",
        "ModelCallStartedPayload",
        "ModelRetryScheduledPayload",
        "ProviderClientRebuiltPayload",
        "AssistantTurnFailedPayload",
        "map_model_reliability_snapshot",
        "non_empty(snapshot.active_attempt_id)",
        "non_empty(snapshot.recovery_path)",
    ] {
        assert!(
            proto.contains(required) || grpc.contains(required) || client.contains(required),
            "missing v0.15.6 reliability API evidence: {required}"
        );
    }

    let public_snapshots = format!("{reliability_proto}\n{terminal_proto}");
    for forbidden in [
        "api_key",
        "credential",
        "provider_response",
        "request_body",
        "response_body",
        "payload_json",
    ] {
        assert!(
            !public_snapshots.contains(forbidden),
            "model reliability snapshot exposes protected provider data: {forbidden}"
        );
    }
}

#[test]
fn v0_18_4_release_closure_links_mainline_limits_and_rollback() {
    const PATHS: [&str; 5] = [
        "docs/architecture/v0.18/v0.18.4/2026-08-12-zen-agent-v0.18.4-release-closure.md",
        "docs/architecture/v0.18/2026-08-12-zen-agent-v0.18-mainline-status.md",
        "docs/operations/2026-08-12-zen-agent-v0.18.4-operator-guide.md",
        "docs/operations/2026-08-12-zen-agent-v0.18.4-rollback-boundary.md",
        "docs/plans/v0.18.4/2026-08-12-zen-agent-v0.18.4-m4-implementation-evidence.md",
    ];

    for path in PATHS {
        let full = workspace_root().join(path);
        assert!(full.is_file(), "missing required M4 closure path: {path}");
        let text = read_workspace_file(path);
        assert!(
            !text.contains("release_ready: true"),
            "{path} must not claim release_ready: true"
        );
        assert!(
            !text.contains("Implemented / Release-ready"),
            "{path} must not claim Implemented / Release-ready"
        );
        assert!(
            !text.contains("v0.18 Terminal Experience: COMPLETE"),
            "{path} must not claim Terminal Experience COMPLETE"
        );

        if text.contains("status: DRAFT") {
            continue;
        }

        match path {
            "docs/architecture/v0.18/v0.18.4/2026-08-12-zen-agent-v0.18.4-release-closure.md"
            | "docs/plans/v0.18.4/2026-08-12-zen-agent-v0.18.4-m4-implementation-evidence.md" => {
                assert!(
                    text.contains("Implemented / Qualification-closed")
                        || text.contains("classification: Implemented / Qualification-closed"),
                    "{path} must record Qualification-closed"
                );
                assert!(
                    text.contains("serialized_workspace_regression: NOT RUN")
                        || text.contains("serialized workspace regression: NOT RUN")
                        || text.contains("serialized_workspace_final_gate: NOT RUN"),
                    "{path} must record serialized NOT RUN"
                );
                assert!(
                    text.contains("release_ready: false"),
                    "{path} must keep release_ready: false"
                );
            }
            "docs/architecture/v0.18/2026-08-12-zen-agent-v0.18-mainline-status.md" => {
                assert!(
                    text.contains("v0.18 Terminal Experience: INCOMPLETE"),
                    "{path} must keep Terminal Experience INCOMPLETE"
                );
                assert!(
                    text.contains("terminal mainline release-ready: false")
                        || text.contains("release_ready: false"),
                    "{path} must keep mainline release-ready false"
                );
            }
            "docs/operations/2026-08-12-zen-agent-v0.18.4-operator-guide.md" => {
                assert!(
                    !text.contains("--ui legacy"),
                    "{path} must not advertise --ui legacy"
                );
            }
            "docs/operations/2026-08-12-zen-agent-v0.18.4-rollback-boundary.md" => {
                assert!(
                    text.contains("matching-set") || text.contains("matching set"),
                    "{path} must describe matching-set rollback"
                );
            }
            _ => {}
        }
    }
}

#[test]
fn v0_19_0_context_planning_development_closure_is_complete_and_honest() {
    const PATHS: [&str; 10] = [
        "docs/operations/2026-08-25-zen-agent-v0.19.0-context-planning-operator-guide.md",
        "docs/operations/2026-08-25-zen-agent-v0.19.0-known-limitations.md",
        "docs/operations/2026-08-25-zen-agent-v0.19.0-rollback-boundary.md",
        "docs/operations/2026-08-25-zen-agent-v0.19.0-release-validation-notes.md",
        "docs/operations/README.md",
        "docs/quality/test-coverage-matrix.md",
        "docs/plans/v0.19.0/2026-08-25-zen-agent-v0.19.0-m4-qualification-evidence.md",
        "docs/plans/v0.19.0/2026-08-25-zen-agent-v0.19.0-m4-implementation-evidence.md",
        "docs/architecture/v0.19/v0.19.0/2026-08-25-zen-agent-v0.19.0-development-closure.md",
        "docs/plans/v0.19.1/2026-08-26-zen-agent-v0.19.1-entry-handoff.md",
    ];

    let corpus = PATHS
        .iter()
        .map(|path| {
            assert!(
                workspace_root().join(path).is_file(),
                "missing v0.19.0 development-closure path: {path}"
            );
            read_workspace_file(path)
        })
        .collect::<Vec<_>>()
        .join("\n");

    for required in [
        "M0 characterization: NOT AVAILABLE",
        "shadow/canary/default/rollback control matrix",
        "real_provider_canary: PASS",
        "qualification_basis: OWNER_EXCEPTION",
        "technical_integrated_qualification: BLOCKED",
        "serialized_workspace_regression: NOT_RECERTIFIED",
        "formal_release: false",
        "release_ready: false",
        "v0.19.1_entry: ALLOWED",
        "formal_release_target: v0.19.2",
        "final_guard_disable_control: absent",
        "estimator_relative_safety: true",
        "actual_token_safety_claim: false",
        "frontier: NOT IMPLEMENTED",
        "ReplayFrame: NOT IMPLEMENTED",
        "LLM fold promotion: NOT IMPLEMENTED",
    ] {
        assert!(
            corpus.contains(required),
            "missing v0.19.0 statement: {required}"
        );
    }

    let closure_relative =
        "docs/architecture/v0.19/v0.19.0/2026-08-25-zen-agent-v0.19.0-development-closure.md";
    let closure = read_workspace_file(closure_relative);
    assert!(closure.contains("Status: Implemented / Development-closed"));
    assert!(!closure.contains("formal_release: true"));
    assert!(!closure.contains("release_ready: true"));
    assert!(!closure.contains("serialized_workspace_regression: PASS"));

    for target in [
        "../../../operations/2026-08-25-zen-agent-v0.19.0-context-planning-operator-guide.md",
        "../../../operations/2026-08-25-zen-agent-v0.19.0-known-limitations.md",
        "../../../operations/2026-08-25-zen-agent-v0.19.0-rollback-boundary.md",
        "../../../operations/2026-08-25-zen-agent-v0.19.0-release-validation-notes.md",
        "../../../plans/v0.19.0/2026-08-25-zen-agent-v0.19.0-m4-qualification-evidence.md",
        "../../../plans/v0.19.0/2026-08-25-zen-agent-v0.19.0-m4-implementation-evidence.md",
        "../../../plans/v0.19.1/2026-08-26-zen-agent-v0.19.1-entry-handoff.md",
    ] {
        assert!(
            closure.contains(target),
            "missing v0.19.0 closure link: {target}"
        );
        assert!(
            workspace_root()
                .join(closure_relative)
                .parent()
                .expect("closure parent")
                .join(target)
                .is_file(),
            "v0.19.0 closure link target does not exist: {target}"
        );
    }
}
