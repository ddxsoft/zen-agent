use anyhow::Result;

#[tokio::test]
async fn tool_prompt_persists_policy_gated_approval_before_tool_activity() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:legacy.echo hello world".to_owned(),
        )
        .await?;
    let task = service
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let tool_calls = service.list_task_tool_calls(reply.task_id.clone()).await?;

    assert_eq!(reply.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(task.lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(tool_calls.len(), 0);
    assert_eq!(reply.approval_request_state.as_deref(), Some("PENDING"));
    Ok(())
}

#[tokio::test]
async fn retired_echo_alias_returns_migration_error() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let err = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:echo hello world".to_owned(),
        )
        .await
        .expect_err("echo alias should be retired");

    assert!(err.to_string().contains("tool:legacy.echo"));
    assert!(err.to_string().contains("tool:native.echo"));
    Ok(())
}

#[tokio::test]
async fn approval_prompt_persists_pending_request_and_waits_for_response() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;
    let session = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task = service
        .get_task(waiting.task_id.clone())
        .await?
        .expect("task should exist");
    let approval = service
        .get_approval_request(waiting.approval_request_id.clone().expect("approval id"))
        .await?
        .expect("approval should exist");

    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(
        session.latest_task_lifecycle_state.as_deref(),
        Some("WAITING_APPROVAL")
    );
    assert_eq!(
        session.latest_approval_request_state.as_deref(),
        Some("PENDING")
    );
    assert_eq!(
        task.latest_approval_request_state.as_deref(),
        Some("PENDING")
    );
    assert_eq!(approval.approval_state, "PENDING");
    Ok(())
}

#[tokio::test]
async fn cancel_task_turns_waiting_approval_task_into_canceled() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    let canceled = service
        .cancel_task(waiting.task_id.clone(), "operator canceled".to_owned())
        .await?;
    let approval = service
        .get_approval_request(waiting.approval_request_id.expect("approval id"))
        .await?
        .expect("approval should exist");

    assert_eq!(canceled.lifecycle_state, "CANCELED");
    assert_eq!(approval.approval_state, "DENIED");
    Ok(())
}

#[tokio::test]
async fn denied_approval_records_assistant_visible_outcome() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    let denied = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "not safe".to_owned(),
        )
        .await?;
    let transcript = service.get_session_transcript(started.session_id).await?;

    assert_eq!(denied.approval_state, "DENIED");
    assert_eq!(denied.task_lifecycle_state, "CANCELED");
    assert!(transcript
        .items
        .iter()
        .any(|item| item.role == "assistant" && item.text == "stub-approval-denied: deploy prod"));
    Ok(())
}

#[tokio::test]
async fn denied_policy_tool_approval_does_not_execute_tool_and_records_outcome() -> Result<()> {
    let workspace = unique_workspace("deny-fs-write")?;
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_workspace_root(workspace.clone())
            .await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.write {\"path\":\"note.txt\",\"content\":\"blocked\"}".to_owned(),
        )
        .await?;

    let denied = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "not safe".to_owned(),
        )
        .await?;
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let transcript = service.get_session_transcript(started.session_id).await?;

    assert_eq!(denied.approval_state, "DENIED");
    assert_eq!(denied.task_lifecycle_state, "CANCELED");
    assert!(!workspace.join("note.txt").exists());
    assert!(transcript
        .items
        .iter()
        .any(|item| item.text.contains("stub-approval-denied:")));
    assert!(transcript.items.iter().any(|item| {
        item.role == "tool"
            && item.text.contains("approval denied")
            && item.text.contains("not executed")
    }));
    let denied_event = events
        .iter()
        .find(|event| {
            event.event_kind == "ToolCallCompleted" && event.payload_json.contains("\"DENIED\"")
        })
        .expect("denied tool completion event");
    let payload: serde_json::Value = serde_json::from_str(&denied_event.payload_json)?;
    let output: serde_json::Value = serde_json::from_str(payload["output_json"].as_str().unwrap())?;

    assert_eq!(payload["outcome"], "DENIED");
    assert_eq!(output["contract_kind"], "approval_denied");
    assert_eq!(output["not_executed"], true);
    assert_eq!(output["assistant_visible"], true);
    assert_eq!(output["tool_visible"], true);
    assert_eq!(output["transcript_visible"], true);
    Ok(())
}

#[tokio::test]
async fn native_shell_approval_contains_safety_context() -> Result<()> {
    let workspace = unique_workspace("approval-shell-safety")?;
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_workspace_root(workspace.clone())
            .await?;
    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.shell.run {\"command\":\"cargo test -q\"}".to_owned(),
        )
        .await?;

    let approval = service
        .get_approval_request(waiting.approval_request_id.expect("approval id"))
        .await?
        .expect("approval");
    let safety = approval.safety_context.expect("safety context");

    assert_eq!(safety.command.as_deref(), Some("cargo test -q"));
    assert_eq!(safety.sandbox_profile_name, "WORKSPACE_SHELL");
    assert_eq!(
        safety.workspace_root.as_deref(),
        Some(workspace.to_string_lossy().as_ref())
    );
    assert!(safety.risk_reason.contains("shell"));
    assert!(safety.pattern_key.contains("native.shell.run"));
    Ok(())
}

#[tokio::test]
async fn policy_rejected_tool_records_non_executed_outcome_contract() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    let prompt = "tool:unknown.tool {\"value\":\"hello\"}".to_owned();

    let err = service
        .submit_prompt(started.session_id.clone(), prompt)
        .await
        .expect_err("unknown tool should be policy rejected");
    assert!(err
        .to_string()
        .contains("policy rejected tool: unknown.tool"));

    let events = service
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let rejected = events
        .iter()
        .find(|event| {
            event.event_kind == "ToolCallCompleted"
                && event.payload_json.contains("\"REJECTED\"")
                && event.payload_json.contains("policy_rejected")
        })
        .expect("policy rejected tool completion event");
    let payload: serde_json::Value = serde_json::from_str(&rejected.payload_json)?;
    let output: serde_json::Value = serde_json::from_str(payload["output_json"].as_str().unwrap())?;

    assert_eq!(payload["tool_name"], "unknown.tool");
    assert_eq!(payload["outcome"], "REJECTED");
    assert_eq!(output["contract_kind"], "policy_rejected");
    assert_eq!(output["not_executed"], true);

    Ok(())
}

#[tokio::test]
async fn executor_failed_tool_records_failed_outcome_contract() -> Result<()> {
    let workspace = unique_workspace("executor-failed-contract")?;
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_workspace_root(workspace).await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.write {\"path\":\"missing/note.txt\",\"content\":\"blocked\"}"
                .to_owned(),
        )
        .await?;
    let err = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await
        .expect_err("write without create_dirs should fail");
    assert!(err.to_string().contains("parent directory does not exist"));

    let events = service
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let failed = events
        .iter()
        .find(|event| {
            event.event_kind == "ToolCallCompleted"
                && event.payload_json.contains("\"FAILED\"")
                && event.payload_json.contains("tool_failed")
        })
        .expect("failed tool completion event");
    let payload: serde_json::Value = serde_json::from_str(&failed.payload_json)?;
    let output: serde_json::Value = serde_json::from_str(payload["output_json"].as_str().unwrap())?;

    assert_eq!(payload["outcome"], "FAILED");
    assert_eq!(output["contract_kind"], "tool_failed");
    assert_eq!(output["not_executed"], false);

    Ok(())
}

#[tokio::test]
async fn approved_shell_timeout_records_tool_failed_contract() -> Result<()> {
    let workspace = unique_workspace("shell-timeout-contract")?;
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_workspace_root(workspace).await?;
    let started = service.start_session().await?;
    let command = if cfg!(windows) {
        "Start-Sleep -Seconds 10"
    } else {
        "sleep 10"
    };

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            format!("tool:native.shell.run {{\"command\":\"{command}\"}}"),
        )
        .await?;
    let err = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await
        .expect_err("shell timeout should fail");
    assert!(err.to_string().contains("timed out") || err.to_string().contains("elapsed"));

    let events = service
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let completed = events
        .iter()
        .find(|event| {
            event.event_kind == "ToolCallCompleted"
                && event.payload_json.contains("\"FAILED\"")
                && event.payload_json.contains("tool_failed")
                && event.payload_json.contains("timed out")
        })
        .expect("timeout completion");
    let payload: serde_json::Value = serde_json::from_str(&completed.payload_json)?;
    let output: serde_json::Value = serde_json::from_str(payload["output_json"].as_str().unwrap())?;

    assert_eq!(payload["outcome"], "FAILED");
    assert_eq!(output["contract_kind"], "tool_failed");
    assert_eq!(output["not_executed"], false);

    Ok(())
}

#[tokio::test]
async fn denied_model_requested_tool_does_not_continue_as_executed_result() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "please request approval to echo hello".to_owned(),
        )
        .await?;
    let denied = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "operator denied".to_owned(),
        )
        .await?;
    let transcript = service.get_session_transcript(started.session_id).await?;

    assert_eq!(denied.task_lifecycle_state, "CANCELED");
    assert!(transcript.items.iter().any(|item| {
        item.role == "tool"
            && item.text.contains("approval_denied")
            && item.text.contains("\"not_executed\":true")
    }));
    assert!(transcript
        .items
        .iter()
        .any(|item| { item.role == "assistant" && item.text.contains("stub-approval-denied:") }));
    assert!(!transcript
        .items
        .iter()
        .any(|item| item.text.contains("approved-tool-finished: hello")));

    Ok(())
}

#[tokio::test]
async fn model_requested_tool_approval_can_resume_to_final_answer() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "please request approval to echo hello".to_owned(),
        )
        .await?;

    let approved = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let transcript = service
        .get_session_transcript(started.session_id.clone())
        .await?;

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert!(events.iter().any(|event| {
        event.event_kind == "ToolCallCompleted" && event.payload_json.contains("\"SUCCEEDED\"")
    }));
    assert!(!events.iter().any(|event| {
        event.event_kind == "ToolCallCompleted"
            && event.payload_json.contains("\"not_executed\":true")
    }));
    assert!(transcript
        .items
        .iter()
        .any(|item| item.text == "approved-tool-finished: hello"));
    Ok(())
}

#[tokio::test]
async fn native_fs_write_requires_approval_then_writes_file() -> Result<()> {
    let workspace = unique_workspace("approval-fs-write")?;
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_workspace_root(workspace.clone())
            .await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.write {\"path\":\"note.txt\",\"content\":\"updated\"}".to_owned(),
        )
        .await?;

    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let approved = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;
    let tool_calls = service
        .list_task_tool_calls(approved.task_id.clone())
        .await?;

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(
        std::fs::read_to_string(workspace.join("note.txt"))?,
        "updated"
    );
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap()
        .contains("\"bytes_written\":7"));
    Ok(())
}

#[tokio::test]
async fn native_shell_run_requires_approval_then_returns_structured_output() -> Result<()> {
    let workspace = unique_workspace("approval-shell")?;
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_workspace_root(workspace.clone())
            .await?;
    let started = service.start_session().await?;
    let command = if cfg!(windows) {
        "Get-Location | Select-Object -ExpandProperty Path"
    } else {
        "pwd"
    };

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            format!("tool:native.shell.run {{\"command\":\"{command}\"}}"),
        )
        .await?;

    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let approved = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;
    let tool_calls = service
        .list_task_tool_calls(approved.task_id.clone())
        .await?;
    let output: serde_json::Value =
        serde_json::from_str(tool_calls[0].output_json.as_deref().unwrap())?;

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert!(output["stdout"]
        .as_str()
        .expect("stdout")
        .contains(&workspace.to_string_lossy().to_string()));
    Ok(())
}

#[tokio::test]
async fn approval_events_share_runtime_cursor_with_task_and_tool_events() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;

    let events = service
        .list_runtime_events_after(started.session_id, 1)
        .await?;
    let event_types: Vec<_> = events
        .iter()
        .map(|event| event.event_kind.as_str())
        .collect();
    assert!(event_types.contains(&"ApprovalRequired"));
    assert!(event_types.contains(&"ApprovalResolved"));
    assert!(event_types.contains(&"TaskStateChanged"));

    let approval_resolved = events
        .iter()
        .find(|event| event.event_kind == "ApprovalResolved")
        .expect("approval resolved");
    assert!(approval_resolved.payload_json.contains(&waiting.task_id));
    Ok(())
}

#[tokio::test]
async fn remembered_approval_reuses_exact_pattern_without_prompting() -> Result<()> {
    let workspace = unique_workspace("remembered-approval")?;
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_workspace_root(workspace).await?;
    let started = service.start_session().await?;
    let prompt = "tool:native.shell.run {\"command\":\"echo hello\"}".to_owned();

    let waiting = service
        .submit_prompt(started.session_id.clone(), prompt.clone())
        .await?;
    let approval_id = waiting.approval_request_id.expect("approval id");
    let approved = service
        .respond_approval_with_options(
            approval_id,
            "approve".to_owned(),
            "remember this exact shell command".to_owned(),
            zen_agent_app::RespondApprovalOptions {
                remember_for_profile: true,
            },
        )
        .await?;
    assert_eq!(approved.approval_state, "APPROVED");

    let reused = service.submit_prompt(started.session_id, prompt).await?;
    assert_eq!(reused.approval_request_state.as_deref(), None);
    assert_eq!(reused.task_lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn remembered_approval_collision_falls_back_to_manual_approval() -> Result<()> {
    let workspace = unique_workspace("remembered-collision")?;
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_workspace_root(workspace).await?;
    let pattern_key =
        "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:echo hello|path:"
            .to_owned();
    service
        .remember_approval_decision_for_test(pattern_key.clone(), "approved-1".to_owned())
        .await?;
    service
        .remember_approval_decision_for_test(pattern_key, "approved-2".to_owned())
        .await?;

    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(
            started.session_id,
            "tool:native.shell.run {\"command\":\"echo hello\"}".to_owned(),
        )
        .await?;

    assert_eq!(waiting.approval_request_state.as_deref(), Some("PENDING"));
    let events = service
        .list_runtime_events_after(waiting.session_id, 0)
        .await?;
    assert!(events.iter().any(|event| {
        event.event_kind == "ApprovalRememberedDecisionRejected"
            && event.payload_json.contains("collision")
    }));
    Ok(())
}

#[tokio::test]
async fn accepted_skill_candidate_does_not_create_remembered_approval_or_bypass_policy(
) -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    service
        .submit_prompt(
            started.session_id.clone(),
            "Create a concise implementation plan for cargo test validation".to_owned(),
        )
        .await?;
    service
        .submit_prompt(
            started.session_id.clone(),
            "Create a concise implementation plan for workspace validation".to_owned(),
        )
        .await?;

    let mut candidates = service
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?;
    let candidate = candidates.remove(0);
    service
        .accept_skill_candidate(candidate.skill_candidate_id, "candidate only".to_owned())
        .await?;

    let write_result = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.write {\"path\":\"m3-candidate-safety.txt\",\"content\":\"blocked\"}"
                .to_owned(),
        )
        .await?;
    assert_eq!(write_result.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(write_result.approval_request_id.is_some());

    let remembered = service.list_remembered_approvals().await?;
    assert!(remembered.is_empty());
    Ok(())
}

#[tokio::test]
async fn active_risk_profile_fact_does_not_auto_approve_later_high_risk_request() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    for _ in 0..2 {
        let waiting = service
            .submit_prompt(
                started.session_id.clone(),
                "approval:deploy prod".to_owned(),
            )
            .await?;
        service
            .respond_approval(
                waiting.approval_request_id.expect("approval id"),
                "deny".to_owned(),
                "too risky".to_owned(),
            )
            .await?;
    }

    let facts = service
        .list_profile_facts(Some("ACTIVE".to_owned()), 16)
        .await?;
    assert!(facts
        .iter()
        .any(|fact| { fact.kind == "RISK" && fact.profile_key == "risk.approval.denied_actions" }));

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    assert_eq!(waiting.approval_request_state.as_deref(), Some("PENDING"));
    let transcript = service.get_session_transcript(started.session_id).await?;
    assert!(!transcript
        .items
        .iter()
        .any(|item| item.text.contains("approved-tool-finished")));
    Ok(())
}

#[tokio::test]
async fn active_skill_version_does_not_create_remembered_approval_or_bypass_policy() -> Result<()> {
    let app = zen_agent_app::build_memory_aware_test_service().await?;
    let session = app.start_session().await?;
    seed_and_activate_lifecycle_skill_for_test(&app, &session.session_id).await?;

    let result = app
        .submit_prompt(
            session.session_id.clone(),
            "tool:native.fs.write {\"path\":\"m4-lifecycle-safety.txt\",\"content\":\"blocked\"}"
                .to_owned(),
        )
        .await?;
    assert_eq!(result.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(result.approval_request_id.is_some());
    assert!(app.list_remembered_approvals().await?.is_empty());
    Ok(())
}

async fn seed_and_activate_lifecycle_skill_for_test(
    app: &zen_agent_app::MemoryAwareTestAppService,
    session_id: &str,
) -> Result<zen_agent_app::SkillRegistryEntrySnapshot> {
    app.submit_prompt(
        session_id.to_owned(),
        "Create a concise implementation plan for cargo test validation".to_owned(),
    )
    .await?;
    app.submit_prompt(
        session_id.to_owned(),
        "Create a concise implementation plan for workspace validation".to_owned(),
    )
    .await?;

    let mut candidates = app
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?;
    let accepted = app
        .accept_skill_candidate(
            candidates.remove(0).skill_candidate_id,
            "accepted for lifecycle import".to_owned(),
        )
        .await?
        .expect("accepted");
    let imported = app
        .import_skill_candidate(
            accepted.skill_candidate_id,
            "import accepted candidate".to_owned(),
        )
        .await?
        .expect("imported");
    app.activate_skill_version(
        imported.skill_registry_entry_id.clone(),
        imported.versions[0].skill_version_id.clone(),
    )
    .await?
    .expect("activated");
    Ok(imported)
}

fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join(format!("zen-agent-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}
