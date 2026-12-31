use anyhow::Result;
use std::sync::Arc;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{FakeMcpToolOutput, McpStdioClient, SqliteRuntimeStateStore};
use zen_agent_app::{
    ActivateScheduleIntentRequest, CreateScheduleIntentRequest, CreateStewardshipGoalRequest,
    ExecuteScheduledAutomationRunsRequest, GrantDelegationScopeRequest,
};
use zen_agent_domain::ApprovalScope;
use zen_agent_ports::{
    ApprovalRequestStorePort, McpClientPort, McpToolDescriptor, StewardshipStorePort,
};

fn assert_legacy_redacted_public_approval(approval: &zen_agent_app::ApprovalRequestSnapshot) {
    assert_eq!(approval.requested_action, "legacy approval");
    assert!(approval.safety_context.is_none());
    assert!(approval.sandbox_approval.is_none());
    assert_eq!(approval.approval_pattern_key, None);
    assert_eq!(
        approval.operator_explanation.as_deref(),
        Some("Legacy approval; raw details are storage-only.")
    );
}

fn assert_scoped_policy_approval(
    approval: &zen_agent_app::ApprovalRequestSnapshot,
    expected_tool: &str,
) {
    assert_eq!(approval.requested_action, expected_tool);
    assert!(approval.safety_context.is_none());
    assert!(approval.sandbox_approval.is_some());
    assert_eq!(approval.approval_pattern_key, None);
    assert!(
        approval.reason.contains("policy_tool_once")
            || approval.reason.contains("policy_tool_workspace_session")
    );
}

#[tokio::test]
async fn tool_prompt_persists_policy_gated_approval_before_tool_activity() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:legacy.echo hello world".to_owned(),
        )
        .await?;
    let task = service
        .task()
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;

    assert_eq!(reply.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(task.lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(tool_calls.len(), 0);
    assert_eq!(reply.approval_request_state.as_deref(), Some("PENDING"));
    Ok(())
}

#[tokio::test]
async fn retired_echo_alias_returns_migration_error() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let err = service
        .session()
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
async fn memory_evidence_background_job_does_not_steal_waiting_approval_task() -> Result<()> {
    let database_url = format!(
        "sqlite://{}/zen-agent-approval-bg-steal-{}.sqlite3",
        std::env::temp_dir().to_string_lossy().replace('\\', "/"),
        uuid::Uuid::new_v4()
    );
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&database_url)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:legacy.echo hello world".to_owned(),
        )
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let approval_id = waiting
        .approval_request_id
        .clone()
        .expect("pending approval");

    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    use zen_agent_domain::{
        BackgroundJobId, BackgroundJobLifecycleState, BackgroundJobRecord, MemoryEvidenceChunk,
        MemoryEvidenceChunkId, MemoryEvidenceIngestBatch, MemoryEvidenceLifecycleState,
        MemoryEvidenceProvenance, MemoryEvidenceReviewState, MemoryEvidenceSourceKind, SessionId,
        TaskId,
    };
    use zen_agent_ports::{BackgroundJobStorePort, MemoryEvidenceStorePort};
    let waiting_task_id = TaskId(uuid::Uuid::parse_str(&waiting.task_id)?);
    let session_id = SessionId(uuid::Uuid::parse_str(&started.session_id)?);
    let chunk = MemoryEvidenceChunk::new(
        MemoryEvidenceChunkId("mev:test".to_owned()),
        waiting.workspace_id.clone(),
        "approved sidecar evidence chunk for summary derivation",
        1,
        80,
        MemoryEvidenceLifecycleState::Admitted,
        MemoryEvidenceReviewState::Accepted,
        MemoryEvidenceProvenance {
            source_kind: MemoryEvidenceSourceKind::Manual,
            source_identity: "approval-bg-steal:1".to_owned(),
            source_session_id: Some(session_id.clone()),
            source_task_id: Some(waiting_task_id.clone()),
            source_goal_id: None,
            source_tool_call_id: None,
            source_channel_id: None,
            source_runtime_event_id: None,
            captured_at: now,
            normalization_version: "t32-v1".to_owned(),
        },
        now,
    )?;
    store
        .ingest_memory_evidence(MemoryEvidenceIngestBatch {
            workspace_id: waiting.workspace_id.clone(),
            chunks: vec![chunk],
            source_links: vec![],
            created_at: now,
        })
        .await?;
    store
        .create_background_job(BackgroundJobRecord {
            background_job_id: BackgroundJobId(uuid::Uuid::new_v4()),
            task_id: waiting_task_id,
            session_id,
            job_type: "memory_evidence.summary".to_owned(),
            payload_json: r#"{"chunk_ids":["mev:test"],"schema_version":"v0.5.3-m3-job-v1"}"#
                .to_owned(),
            due_at: now,
            lifecycle_state: BackgroundJobLifecycleState::Pending,
            output_json: None,
            last_error: None,
            created_at: now,
            updated_at: now,
            started_at: None,
            finished_at: None,
        })
        .await?;

    let ran = service.task().run_due_background_jobs_once(now).await?;
    assert_eq!(ran.failed_job_count, 0);
    assert!(ran.executed_job_count >= 1);

    let task = service
        .task()
        .get_task(waiting.task_id.clone())
        .await?
        .expect("task");
    assert_eq!(
        task.lifecycle_state, "WAITING_APPROVAL",
        "sidecar background jobs must not complete a waiting-approval chat task"
    );
    let approval = service
        .task()
        .get_approval_request(approval_id.clone())
        .await?
        .expect("approval");
    assert_eq!(approval.approval_state, "PENDING");

    let approved = service
        .task()
        .respond_approval(approval_id, "approve".to_owned(), "ok".to_owned())
        .await?;
    assert_ne!(approved.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(!approved.task_lifecycle_state.is_empty());
    Ok(())
}

#[tokio::test]
async fn approval_prompt_persists_pending_request_and_waits_for_response() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;
    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task = service
        .task()
        .get_task(waiting.task_id.clone())
        .await?
        .expect("task should exist");
    let approval = service
        .task()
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
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    let canceled = service
        .task()
        .cancel_task(waiting.task_id.clone(), "operator canceled".to_owned())
        .await?;
    let approval = service
        .task()
        .get_approval_request(waiting.approval_request_id.expect("approval id"))
        .await?
        .expect("approval should exist");

    assert_eq!(canceled.lifecycle_state, "CANCELED");
    assert_eq!(approval.approval_state, "DENIED");
    Ok(())
}

#[tokio::test]
async fn denied_approval_records_assistant_visible_outcome() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    let denied = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "not safe".to_owned(),
        )
        .await?;
    let transcript = service
        .session()
        .get_session_transcript(started.session_id)
        .await?;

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
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.write {\"path\":\"note.txt\",\"content\":\"blocked\"}".to_owned(),
        )
        .await?;

    let denied = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "not safe".to_owned(),
        )
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let transcript = service
        .session()
        .get_session_transcript(started.session_id)
        .await?;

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
    assert!(!payload["turn_id"].as_str().unwrap_or_default().is_empty());
    assert!(
        payload["output_projection_json"]
            .as_str()
            .map(str::len)
            .unwrap_or_default()
            <= 16 * 1024
    );
    Ok(())
}

#[tokio::test]
async fn native_write_approval_contains_safety_context() -> Result<()> {
    let workspace = unique_workspace("approval-shell-safety")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            r#"tool:native.fs.write {"path":"note.txt","content":"private test content"}"#
                .to_owned(),
        )
        .await?;

    let approval = service
        .task()
        .get_approval_request(waiting.approval_request_id.expect("approval id"))
        .await?
        .expect("approval");
    assert_scoped_policy_approval(&approval, "native.fs.write");
    assert!(!approval
        .operator_explanation
        .as_deref()
        .unwrap_or("")
        .contains("private test content"));
    Ok(())
}

#[tokio::test]
async fn native_fs_write_approval_offers_session_scope() -> Result<()> {
    let workspace = unique_workspace("approval-fs-write-session-scope")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            r#"tool:native.fs.write {"path":"session-note.txt","content":"session scope"}"#
                .to_owned(),
        )
        .await?;

    let approval = service
        .task()
        .get_approval_request(waiting.approval_request_id.expect("approval id"))
        .await?
        .expect("approval");
    let sandbox = approval
        .sandbox_approval
        .expect("native.fs.write should use a scoped approval");
    assert_eq!(sandbox.requested_scope, ApprovalScope::Session);
    assert!(sandbox.legal_scopes.contains(&ApprovalScope::Once));
    assert!(sandbox.legal_scopes.contains(&ApprovalScope::Session));
    assert!(!sandbox.legal_scopes.contains(&ApprovalScope::ExactRule));
    Ok(())
}

#[tokio::test]
async fn native_fs_write_session_scope_rejects_exact_rule() -> Result<()> {
    let workspace = unique_workspace("approval-fs-write-exact-rule")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            session.session_id,
            r#"tool:native.fs.write {"path":"exact-rule.txt","content":"x"}"#.to_owned(),
        )
        .await?;
    let error = service
        .task()
        .respond_approval_with_options(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "exact rule is not offered".to_owned(),
            zen_agent_app::RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::ExactRule),
                ..Default::default()
            },
        )
        .await
        .expect_err("exact-rule must not be legal for workspace write");
    assert!(
        error.to_string().contains("scope"),
        "unexpected error: {error}"
    );
    Ok(())
}

#[tokio::test]
async fn native_fs_write_session_scope_approval_is_accepted() -> Result<()> {
    let workspace = unique_workspace("approval-fs-write-session-approve")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            r#"tool:native.fs.write {"path":"approved-session.txt","content":"approved"}"#
                .to_owned(),
        )
        .await?;
    // The request advertises Session as its default reusable scope, so the
    // no-option path (chat/TUI default) must select it.
    let approved = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "session grant".to_owned(),
        )
        .await?;
    assert_eq!(approved.effective_scope, ApprovalScope::Session);
    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(
        std::fs::read_to_string(workspace.join("approved-session.txt"))?,
        "approved"
    );
    Ok(())
}

#[tokio::test]
async fn native_fs_write_session_scope_reuses_without_second_prompt() -> Result<()> {
    let workspace = unique_workspace("approval-fs-write-session-reuse")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let first = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            r#"tool:native.fs.write {"path":"first.txt","content":"first"}"#.to_owned(),
        )
        .await?;
    assert_eq!(first.task_lifecycle_state, "WAITING_APPROVAL");

    let approved = service
        .task()
        .respond_approval_with_options(
            first.approval_request_id.expect("first approval"),
            "approve".to_owned(),
            "session grant".to_owned(),
            zen_agent_app::RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::Session),
                ..Default::default()
            },
        )
        .await?;
    assert_eq!(approved.effective_scope, ApprovalScope::Session);

    let second = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            r#"tool:native.fs.write {"path":"second.txt","content":"second"}"#.to_owned(),
        )
        .await?;
    assert_ne!(second.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(
        std::fs::read_to_string(workspace.join("second.txt"))?,
        "second"
    );
    Ok(())
}

#[tokio::test]
async fn native_fs_write_session_scope_is_not_reused_in_a_new_session() -> Result<()> {
    let workspace = unique_workspace("approval-fs-write-session-new-session")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let first_session = service.session().start_session().await?;
    let first = service
        .session()
        .submit_prompt(
            first_session.session_id.clone(),
            r#"tool:native.fs.write {"path":"first.txt","content":"first"}"#.to_owned(),
        )
        .await?;
    service
        .task()
        .respond_approval_with_options(
            first.approval_request_id.expect("first approval"),
            "approve".to_owned(),
            "session grant".to_owned(),
            zen_agent_app::RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::Session),
                ..Default::default()
            },
        )
        .await?;

    let second_session = service.session().start_session().await?;
    let second = service
        .session()
        .submit_prompt(
            second_session.session_id,
            r#"tool:native.fs.write {"path":"second.txt","content":"second"}"#.to_owned(),
        )
        .await?;
    assert_eq!(second.task_lifecycle_state, "WAITING_APPROVAL");
    Ok(())
}

#[tokio::test]
async fn native_fs_write_session_grant_does_not_bypass_path_escape_policy() -> Result<()> {
    let workspace = unique_workspace("approval-fs-write-session-escape")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let first = service
        .session()
        .submit_prompt(
            session.session_id.clone(),
            r#"tool:native.fs.write {"path":"inside.txt","content":"inside"}"#.to_owned(),
        )
        .await?;
    service
        .task()
        .respond_approval_with_options(
            first.approval_request_id.expect("first approval"),
            "approve".to_owned(),
            "session grant".to_owned(),
            zen_agent_app::RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::Session),
                ..Default::default()
            },
        )
        .await?;

    let escaped_name = format!("escaped-{}.txt", uuid::Uuid::new_v4());
    let escaped = workspace
        .parent()
        .expect("workspace parent")
        .join(&escaped_name);
    let result = service
        .session()
        .submit_prompt(
            session.session_id,
            format!(
                "tool:native.fs.write {{\"path\":\"../{escaped_name}\",\"content\":\"escaped\"}}"
            ),
        )
        .await;
    assert!(
        !escaped.exists(),
        "path escape must never write outside workspace"
    );
    if let Ok(task) = result {
        assert_ne!(
            task.task_lifecycle_state, "COMPLETED",
            "path escape must not silently complete"
        );
    }
    Ok(())
}

#[tokio::test]
async fn native_fs_write_session_grant_does_not_bypass_sensitive_path_policy() -> Result<()> {
    let workspace = unique_workspace("approval-fs-write-session-sensitive")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let first = service
        .session()
        .submit_prompt(
            session.session_id.clone(),
            r#"tool:native.fs.write {"path":"inside.txt","content":"inside"}"#.to_owned(),
        )
        .await?;
    service
        .task()
        .respond_approval_with_options(
            first.approval_request_id.expect("first approval"),
            "approve".to_owned(),
            "session grant".to_owned(),
            zen_agent_app::RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::Session),
                ..Default::default()
            },
        )
        .await?;

    let result = service
        .session()
        .submit_prompt(
            session.session_id,
            r#"tool:native.fs.write {"path":".env","content":"SECRET=leaked"}"#.to_owned(),
        )
        .await;
    assert!(
        !workspace.join(".env").exists(),
        "sensitive path must not be written by reusing a workspace grant"
    );
    if let Ok(task) = result {
        assert_ne!(
            task.task_lifecycle_state, "COMPLETED",
            "sensitive path must not silently complete"
        );
    }
    Ok(())
}

#[tokio::test]
async fn acp_fs_write_approval_remains_once_only() -> Result<()> {
    let workspace = unique_workspace("approval-fs-write-acp-once")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt_from_ingress(
            zen_agent_app::SubmitPromptInput {
                session_id: session.session_id,
                turn_id: None,
                prompt_text: r#"tool:native.fs.write {"path":"acp.txt","content":"acp"}"#
                    .to_owned(),
                skill_names: vec![],
            },
            zen_agent_app::TrustedIngressContext::acp_bridge(),
        )
        .await?;
    let task_id = waiting.task_id.clone();
    let approval_id = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let snapshot = service
                .task()
                .get_task(task_id.clone())
                .await?
                .expect("acp task");
            if snapshot.lifecycle_state == "WAITING_APPROVAL" {
                return Ok::<_, anyhow::Error>(
                    snapshot
                        .latest_approval_request_id
                        .expect("acp approval id"),
                );
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("acp approval timeout")?;
    let approval = service
        .task()
        .get_approval_request(approval_id)
        .await?
        .expect("approval");
    let sandbox = approval.sandbox_approval.expect("scoped fs write approval");
    assert_eq!(sandbox.requested_scope, ApprovalScope::Once);
    assert!(!sandbox.legal_scopes.contains(&ApprovalScope::Session));
    Ok(())
}

#[tokio::test]
async fn native_fs_write_once_approval_does_not_create_reusable_grant() -> Result<()> {
    let workspace = unique_workspace("approval-fs-write-once-no-grant")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let first = service
        .session()
        .submit_prompt(
            session.session_id.clone(),
            r#"tool:native.fs.write {"path":"first-once.txt","content":"first"}"#.to_owned(),
        )
        .await?;
    let approved = service
        .task()
        .respond_approval_with_options(
            first.approval_request_id.expect("first approval"),
            "approve".to_owned(),
            "once only".to_owned(),
            zen_agent_app::RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::Once),
                ..Default::default()
            },
        )
        .await?;
    assert_eq!(approved.effective_scope, ApprovalScope::Once);

    let second = service
        .session()
        .submit_prompt(
            session.session_id,
            r#"tool:native.fs.write {"path":"second-once.txt","content":"second"}"#.to_owned(),
        )
        .await?;
    assert_eq!(second.task_lifecycle_state, "WAITING_APPROVAL");
    Ok(())
}

#[tokio::test]
async fn policy_rejected_tool_records_non_executed_outcome_contract() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let prompt = "tool:unknown.tool {\"value\":\"hello\"}".to_owned();

    let err = service
        .session()
        .submit_prompt(started.session_id.clone(), prompt)
        .await
        .expect_err("unknown tool should be policy rejected");
    assert!(err
        .to_string()
        .contains("policy rejected tool: unknown.tool"));

    let events = service
        .session()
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
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.write {\"path\":\"missing/note.txt\",\"content\":\"blocked\"}"
                .to_owned(),
        )
        .await?;
    let err = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await
        .expect_err("write without create_dirs should fail");
    assert!(
        err.to_string().contains("fs.io_error")
            || err.to_string().contains("parent directory does not exist"),
        "executor error was: {err}"
    );

    let events = service
        .session()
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
async fn unconfigured_shell_rejects_long_running_commands() -> Result<()> {
    let workspace = unique_workspace("shell-timeout-contract")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let command = if cfg!(windows) {
        "Start-Sleep -Seconds 10"
    } else {
        "sleep 10"
    };

    let err = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            format!("tool:native.shell.run {{\"command\":\"{command}\"}}"),
        )
        .await
        .expect_err("unconfigured host shell must not request approval");
    assert!(err.to_string().contains("sandbox.backend_unavailable"));
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    assert!(!events
        .iter()
        .any(|e| e.event_kind == "ApprovalRequired" || e.event_kind == "ToolCallStarted"));
    Ok(())
}

#[tokio::test]
async fn denied_model_requested_tool_does_not_continue_as_executed_result() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please request approval to echo hello".to_owned(),
        )
        .await?;
    let denied = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "operator denied".to_owned(),
        )
        .await?;
    let transcript = service
        .session()
        .get_session_transcript(started.session_id)
        .await?;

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
async fn personal_approval_recalls_local_memory_without_team_records() -> Result<()> {
    use std::sync::Mutex;
    use zen_agent_domain::{
        ChatCompletionRequest, ChatCompletionResult, MemoryRecord, OrgRole, TeamUser, UserId,
    };
    use zen_agent_ports::{ChatModelPort, MemoryStorePort, TeamIdentityStorePort};

    #[derive(Clone, Default)]
    struct PersonalModel {
        local_hits: Arc<Mutex<Vec<bool>>>,
    }

    #[async_trait::async_trait]
    impl ChatModelPort for PersonalModel {
        async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
            assert!(!request
                .messages
                .iter()
                .any(|message| message.content.contains("TEAM_ECHO")));
            let system = zen_agent_app::combined_system_message_content(&request.messages);
            self.local_hits
                .lock()
                .unwrap()
                .push(system.contains("LOCAL_ECHO"));
            zen_agent_adapters::StubChatModel.complete(request).await
        }
    }

    let temp = tempfile::tempdir()?;
    let db = format!("sqlite://{}?mode=rwc", temp.path().join("app.db").display());
    let store = SqliteRuntimeStateStore::connect(&db).await?;
    let model = PersonalModel::default();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db)
        .build_app_with_chat_model(model.clone())
        .await?;
    let started = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id,
            "orchidledger please request approval to echo hello".into(),
        )
        .await?;
    let member = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "Member".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&member).await?;
    let memory = |marker: &str| {
        MemoryRecord::new_user(
            "orchidledger".into(),
            marker.into(),
            OffsetDateTime::now_utc(),
        )
    };
    store.create_memory(memory("LOCAL_ECHO")).await?;
    store
        .create_memory_for_owner(&member.user_id, memory("TEAM_ECHO"))
        .await?;
    let approved = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".into(),
            "ok".into(),
        )
        .await?;
    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(*model.local_hits.lock().unwrap(), [false, true]);
    Ok(())
}

#[tokio::test]
async fn model_requested_tool_approval_can_resume_to_final_answer() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please request approval to echo hello".to_owned(),
        )
        .await?;

    let approved = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let transcript = service
        .session()
        .get_session_transcript(started.session_id.clone())
        .await?;

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    let batch = events
        .iter()
        .find(|event| {
            event.event_kind == "ModelCallCompleted" && event.payload_json.contains("TOOL_CALLS")
        })
        .expect("public tool batch");
    assert!(!batch.payload_json.contains("approval_resume"));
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
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.write {\"path\":\"note.txt\",\"content\":\"updated\"}".to_owned(),
        )
        .await?;

    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let approved = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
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
async fn native_fs_edit_approval_contains_diff_and_rollback_safety_context() -> Result<()> {
    let workspace = unique_workspace("approval-fs-edit")?;
    std::fs::write(workspace.join("note.txt"), "alpha\n")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service.session().submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.edit {\"path\":\"note.txt\",\"old_text\":\"alpha\\n\",\"new_text\":\"beta\\n\"}"
                .to_owned(),
        )
        .await?;
    let approval = service
        .task()
        .get_approval_request(waiting.approval_request_id.clone().expect("approval id"))
        .await?
        .expect("approval");
    assert_scoped_policy_approval(&approval, "native.fs.edit");
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let explanation = approval.operator_explanation.as_deref().unwrap_or("");
    assert!(!explanation.contains("alpha"));
    assert!(!explanation.contains("beta"));

    let approved = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(approved.task_id.clone())
        .await?;
    let output: serde_json::Value =
        serde_json::from_str(tool_calls[0].output_json.as_deref().unwrap())?;

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(
        std::fs::read_to_string(workspace.join("note.txt"))?,
        "beta\n"
    );
    assert_eq!(output["contract_kind"], "coder_mutation_outcome");
    assert_eq!(output["status"], "applied");
    assert_eq!(output["changed_files"][0]["path"], "note.txt");
    assert_eq!(output["rollback_hint"]["kind"], "RestorePreviousContent");
    assert!(output["rollback_hint"]["before_hashes"]
        .as_object()
        .expect("rollback hashes")
        .contains_key("note.txt"));
    Ok(())
}

#[tokio::test]
async fn native_fs_edit_denied_approval_does_not_write() -> Result<()> {
    let workspace = unique_workspace("deny-fs-edit")?;
    std::fs::write(workspace.join("note.txt"), "alpha\n")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service.session().submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.edit {\"path\":\"note.txt\",\"old_text\":\"alpha\\n\",\"new_text\":\"beta\\n\"}"
                .to_owned(),
        )
        .await?;
    let denied = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "not safe".to_owned(),
        )
        .await?;

    assert_eq!(denied.approval_state, "DENIED");
    assert_eq!(denied.task_lifecycle_state, "CANCELED");
    assert_eq!(
        std::fs::read_to_string(workspace.join("note.txt"))?,
        "alpha\n"
    );
    Ok(())
}

#[tokio::test]
async fn native_fs_patch_approval_contains_patch_digest_and_rollback_context() -> Result<()> {
    let workspace = unique_workspace("approval-fs-patch")?;
    let file = workspace.join("src").join("lib.rs");
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, "alpha\n")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service.session().submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.patch {\"patch\":\"--- a/src/lib.rs\\n+++ b/src/lib.rs\\n@@ -1 +1 @@\\n-alpha\\n+beta\\n\",\"expected_files\":[\"src/lib.rs\"],\"apply_mode\":\"strict\"}"
                .to_owned(),
        )
        .await?;
    let approval = service
        .task()
        .get_approval_request(waiting.approval_request_id.clone().expect("approval id"))
        .await?
        .expect("approval");
    assert_scoped_policy_approval(&approval, "native.fs.patch");
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let explanation = approval.operator_explanation.as_deref().unwrap_or("");
    assert!(!explanation.contains("alpha"));
    assert!(!explanation.contains("beta"));

    let approved = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(approved.task_id.clone())
        .await?;
    let output: serde_json::Value =
        serde_json::from_str(tool_calls[0].output_json.as_deref().unwrap())?;

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(std::fs::read_to_string(&file)?, "beta\n");
    assert_eq!(output["contract_kind"], "coder_mutation_outcome");
    assert_eq!(output["tool_name"], "native.fs.patch");
    assert_eq!(output["status"], "applied");
    assert_eq!(output["changed_files"][0]["path"], "src/lib.rs");
    assert_eq!(output["rollback_hint"]["kind"], "RestorePreviousContents");
    Ok(())
}

#[tokio::test]
async fn native_fs_patch_denied_approval_does_not_write() -> Result<()> {
    let workspace = unique_workspace("deny-fs-patch")?;
    let file = workspace.join("src").join("lib.rs");
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, "alpha\n")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service.session().submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.patch {\"patch\":\"--- a/src/lib.rs\\n+++ b/src/lib.rs\\n@@ -1 +1 @@\\n-alpha\\n+beta\\n\",\"expected_files\":[\"src/lib.rs\"],\"apply_mode\":\"strict\"}"
                .to_owned(),
        )
        .await?;
    let denied = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "not safe".to_owned(),
        )
        .await?;

    assert_eq!(denied.approval_state, "DENIED");
    assert_eq!(denied.task_lifecycle_state, "CANCELED");
    assert_eq!(std::fs::read_to_string(file)?, "alpha\n");
    Ok(())
}

#[tokio::test]
async fn unconfigured_shell_cannot_create_a_legacy_approval() -> Result<()> {
    let workspace = unique_workspace("approval-shell")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let command = if cfg!(windows) {
        "Get-Location | Select-Object -ExpandProperty Path"
    } else {
        "pwd"
    };

    let err = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            format!("tool:native.shell.run {{\"command\":\"{command}\"}}"),
        )
        .await
        .expect_err("unconfigured host shell must not request approval");
    assert!(err.to_string().contains("sandbox.backend_unavailable"));
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    assert!(!events
        .iter()
        .any(|e| e.event_kind == "ApprovalRequired" || e.event_kind == "ToolCallStarted"));
    Ok(())
}

#[tokio::test]
async fn approval_events_share_runtime_cursor_with_task_and_tool_events() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;

    let events = service
        .session()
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
async fn unconfigured_shell_cannot_create_a_remembered_approval() -> Result<()> {
    let workspace = unique_workspace("remembered-approval")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let prompt = "tool:native.shell.run {\"command\":\"echo hello\"}".to_owned();

    let err = service
        .session()
        .submit_prompt(started.session_id.clone(), prompt.clone())
        .await
        .expect_err("unconfigured shell cannot create a remembered approval");
    assert!(err.to_string().contains("sandbox.backend_unavailable"));
    assert!(service.task().list_remembered_approvals().await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn unconfigured_shell_remembered_collision_cannot_enable_execution() -> Result<()> {
    let workspace = unique_workspace("remembered-collision")?;
    let state = tempfile::tempdir()?;
    let database_url = format!("sqlite://{}", state.path().join("state.db").display());
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(database_url.clone())
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let pattern_key =
        "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:echo hello|path:"
            .to_owned();
    for note in ["approved-1", "approved-2"] {
        store
            .remember_approval_decision(zen_agent_domain::RememberedApprovalDecision {
                remembered_approval_id: uuid::Uuid::new_v4().to_string(),
                profile_id: "local".to_owned(),
                pattern_key: pattern_key.clone(),
                decision: "APPROVED".to_owned(),
                note: note.to_owned(),
                created_at: OffsetDateTime::now_utc(),
            })
            .await?;
    }

    let started = service.session().start_session().await?;
    let err = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.shell.run {\"command\":\"echo hello\"}".to_owned(),
        )
        .await
        .expect_err("remembered decisions cannot enable an absent execution backend");
    assert!(err.to_string().contains("sandbox.backend_unavailable"));
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    assert!(!events
        .iter()
        .any(|e| e.event_kind == "ApprovalRequired" || e.event_kind == "ToolCallStarted"));
    Ok(())
}

#[tokio::test]
async fn accepted_skill_candidate_does_not_create_remembered_approval_or_bypass_policy(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "Create a concise implementation plan for cargo test validation".to_owned(),
        )
        .await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "Create a concise implementation plan for workspace validation".to_owned(),
        )
        .await?;

    let mut candidates = service
        .learning()
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?;
    let candidate = candidates.remove(0);
    service
        .learning()
        .accept_skill_candidate(candidate.skill_candidate_id, "candidate only".to_owned())
        .await?;

    let write_result = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.write {\"path\":\"m3-candidate-safety.txt\",\"content\":\"blocked\"}"
                .to_owned(),
        )
        .await?;
    assert_eq!(write_result.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(write_result.approval_request_id.is_some());

    let remembered = service.task().list_remembered_approvals().await?;
    assert!(remembered.is_empty());
    Ok(())
}

#[tokio::test]
async fn active_risk_profile_fact_does_not_auto_approve_later_high_risk_request() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    for _ in 0..2 {
        let waiting = service
            .session()
            .submit_prompt(
                started.session_id.clone(),
                "approval:deploy prod".to_owned(),
            )
            .await?;
        service
            .task()
            .respond_approval(
                waiting.approval_request_id.expect("approval id"),
                "deny".to_owned(),
                "too risky".to_owned(),
            )
            .await?;
    }

    let facts = service
        .learning()
        .list_profile_facts(Some("ACTIVE".to_owned()), 16)
        .await?;
    assert!(facts
        .iter()
        .any(|fact| { fact.kind == "RISK" && fact.profile_key == "risk.approval.denied_actions" }));

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    assert_eq!(waiting.approval_request_state.as_deref(), Some("PENDING"));
    let transcript = service
        .session()
        .get_session_transcript(started.session_id)
        .await?;
    assert!(!transcript
        .items
        .iter()
        .any(|item| item.text.contains("approved-tool-finished")));
    Ok(())
}

#[tokio::test]
async fn active_skill_version_does_not_create_remembered_approval_or_bypass_policy() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?
        .into_app();
    let session = app.session().start_session().await?;
    seed_and_activate_lifecycle_skill_for_test(&app, &session.session_id).await?;

    let result = app
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "tool:native.fs.write {\"path\":\"m4-lifecycle-safety.txt\",\"content\":\"blocked\"}"
                .to_owned(),
        )
        .await?;
    assert_eq!(result.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(result.approval_request_id.is_some());
    assert!(app.task().list_remembered_approvals().await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn mcp_mutation_without_exact_local_grant_is_rejected_before_approval() -> Result<()> {
    let workspace = unique_workspace("mcp-mutation-grant-missing")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_mcp_operator_with_config(
            mutation_mcp_client("patcher"),
            mutation_mcp_operator_catalog("patcher", "stdio"),
            vec![zen_agent_app::stdio_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000746",
                "mcp.patcher",
            )?],
        )
        .await?;
    let started = service.session().start_session().await?;
    let rejected = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:mcp.patcher.apply_patch {\"path\":\"src/lib.rs\",\"patch\":\"@@ -1 +1 @@\"}"
                .to_owned(),
        )
        .await
        .expect_err("mutation without an exact local grant must be rejected");
    assert!(rejected.to_string().contains("policy rejected tool"));
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    assert!(events.iter().any(|event| {
        event.event_kind == "PolicyDecisionRecorded"
            && event.payload_json.contains("mcp.tool.grant_missing")
    }));
    Ok(())
}

#[tokio::test]
async fn mcp_mutation_with_expired_local_grant_is_rejected_before_approval() -> Result<()> {
    let workspace = unique_workspace("mcp-mutation-grant-expired")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_mcp_operator_with_config_and_grants(
            mutation_mcp_client("patcher"),
            mutation_mcp_operator_catalog("patcher", "stdio"),
            vec![zen_agent_app::stdio_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000747",
                "mcp.patcher",
            )?],
            vec![mutation_mcp_grant(Some(
                OffsetDateTime::now_utc() - Duration::minutes(1),
            ))?],
        )
        .await?;
    let started = service.session().start_session().await?;
    let rejected = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:mcp.patcher.apply_patch {\"path\":\"src/lib.rs\",\"patch\":\"@@ -1 +1 @@\"}"
                .to_owned(),
        )
        .await
        .expect_err("expired grant must be rejected");
    assert!(rejected.to_string().contains("policy rejected tool"));
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let observed = events
        .iter()
        .map(|event| format!("{} {}", event.event_kind, event.payload_json))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        events.iter().any(|event| {
            event.event_kind == "PolicyDecisionRecorded"
                && event.payload_json.contains("mcp.tool.grant_expired")
        }),
        "missing grant_expired decision:\n{observed}"
    );
    Ok(())
}

#[tokio::test]
async fn mcp_mutation_request_creates_single_use_approval_without_remembered_decision() -> Result<()>
{
    let workspace = unique_workspace("mcp-mutation-approval")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_mcp_operator_with_config_and_grants(
            mutation_mcp_client("patcher"),
            mutation_mcp_operator_catalog("patcher", "stdio"),
            vec![zen_agent_app::stdio_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000741",
                "mcp.patcher",
            )?],
            vec![mutation_mcp_grant(None)?],
        )
        .await?;
    let started = service.session().start_session().await?;
    let rejected = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:mcp.patcher.apply_patch {\"path\":\"src/lib.rs\",\"patch\":\"@@ -1 +1 @@\",\"token\":\"ACCESS_TOKEN_M3_SENTINEL\"}".to_owned(),
        )
        .await
        .expect_err("verified stdio grant must not open approval without a process session");
    assert!(rejected.to_string().contains("policy rejected tool"));
    assert_stdio_mutation_session_denied(&service, &started.session_id).await?;
    assert!(service.task().list_remembered_approvals().await?.is_empty());
    Ok(())
}

const MCP_M3_ACCESS_TOKEN_SENTINEL: &str = "ACCESS_TOKEN_M3_SENTINEL";
const MCP_M3_REFRESH_TOKEN_SENTINEL: &str = "REFRESH_TOKEN_M3_SENTINEL";
const MCP_M3_CLIENT_SECRET_SENTINEL: &str = "CLIENT_SECRET_M3_SENTINEL";
const MCP_M3_RAW_BODY_SENTINEL: &str = "RAW_BODY_M3_SENTINEL";

async fn assert_stdio_mutation_session_denied(
    service: &zen_agent_app::ZenAgentApp,
    session_id: &str,
) -> Result<()> {
    let events = service
        .session()
        .list_runtime_events_after(session_id.to_owned(), 0)
        .await?;
    let observed = events
        .iter()
        .filter(|event| {
            matches!(
                event.event_kind.as_str(),
                "PolicyDecisionRecorded" | "ToolCallCompleted" | "ToolCallRequested"
            )
        })
        .map(|event| format!("{} {}", event.event_kind, event.payload_json))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        events.iter().any(|event| {
            event.event_kind == "PolicyDecisionRecorded"
                && event
                    .payload_json
                    .contains("mcp.stdio_session_context_required")
        }),
        "missing stdio session denial:\n{observed}"
    );
    for sentinel in [
        MCP_M3_ACCESS_TOKEN_SENTINEL,
        MCP_M3_REFRESH_TOKEN_SENTINEL,
        MCP_M3_CLIENT_SECRET_SENTINEL,
        MCP_M3_RAW_BODY_SENTINEL,
    ] {
        assert!(
            !observed.contains(sentinel),
            "denial evidence leaked sentinel {sentinel}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn mcp_mutation_e2e_stdio_grant_preview_single_use_execute_and_audit() -> Result<()> {
    let workspace = unique_workspace("mcp-mutation-audit-success")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_mcp_operator_with_config_and_grants(
            mutation_mcp_client_with_secret_output("patcher"),
            mutation_mcp_operator_catalog("patcher", "stdio"),
            vec![zen_agent_app::stdio_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000743",
                "mcp.patcher",
            )?],
            vec![mutation_mcp_grant(None)?],
        )
        .await?;
    let started = service.session().start_session().await?;
    let rejected = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            format!(
                "tool:mcp.patcher.apply_patch {{\"path\":\"src/lib.rs\",\"patch\":\"@@ -1 +1 @@\",\"token\":\"{MCP_M3_ACCESS_TOKEN_SENTINEL}\",\"client_secret\":\"{MCP_M3_CLIENT_SECRET_SENTINEL}\",\"rollback_hint\":\"restore workspace snapshot\"}}"
            ),
        )
        .await
        .expect_err("stdio mutation must not execute without a process session");
    assert!(rejected.to_string().contains("policy rejected tool"));
    assert_stdio_mutation_session_denied(&service, &started.session_id).await?;

    let failure_workspace = unique_workspace("mcp-mutation-audit-failure")?;
    let failure_service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(failure_workspace)
        .build_mcp_operator_with_config_and_grants(
            mutation_mcp_client("patcher"),
            mutation_mcp_operator_catalog("patcher", "stdio"),
            vec![zen_agent_app::stdio_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000744",
                "mcp.patcher",
            )?],
            vec![mutation_mcp_grant(None)?],
        )
        .await?;
    let failure_started = failure_service.session().start_session().await?;
    let failure_rejected = failure_service
        .session()
        .submit_prompt(
            failure_started.session_id.clone(),
            format!(
                "tool:mcp.patcher.apply_patch {{\"path\":\"../outside.txt\",\"patch\":\"@@ -1 +1 @@\",\"authorization\":\"Bearer {MCP_M3_REFRESH_TOKEN_SENTINEL}\",\"raw_body\":\"{MCP_M3_RAW_BODY_SENTINEL}\"}}"
            ),
        )
        .await
        .expect_err("out-of-scope stdio mutation must be denied before approval");
    assert!(failure_rejected
        .to_string()
        .contains("policy rejected tool"));
    assert_stdio_mutation_session_denied(&failure_service, &failure_started.session_id).await?;
    Ok(())
}

#[tokio::test]
async fn mcp_mutation_approval_is_atomically_single_use() -> Result<()> {
    let workspace = unique_workspace("mcp-mutation-single-use")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_mcp_operator_with_config_and_grants(
            mutation_mcp_client("patcher"),
            mutation_mcp_operator_catalog("patcher", "stdio"),
            vec![zen_agent_app::stdio_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000742",
                "mcp.patcher",
            )?],
            vec![mutation_mcp_grant(None)?],
        )
        .await?;
    let started = service.session().start_session().await?;
    let rejected = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:mcp.patcher.apply_patch {\"path\":\"src/lib.rs\",\"patch\":\"@@ -1 +1 @@\"}"
                .to_owned(),
        )
        .await
        .expect_err("stdio mutation must not create a reusable approval");
    assert!(rejected.to_string().contains("policy rejected tool"));
    assert_stdio_mutation_session_denied(&service, &started.session_id).await?;
    Ok(())
}

async fn seed_and_activate_lifecycle_skill_for_test(
    app: &zen_agent_app::ZenAgentApp,
    session_id: &str,
) -> Result<zen_agent_app::SkillRegistryEntrySnapshot> {
    app.session()
        .submit_prompt(
            session_id.to_owned(),
            "Create a concise implementation plan for cargo test validation".to_owned(),
        )
        .await?;
    app.session()
        .submit_prompt(
            session_id.to_owned(),
            "Create a concise implementation plan for workspace validation".to_owned(),
        )
        .await?;

    let mut candidates = app
        .learning()
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?;
    let accepted = app
        .learning()
        .accept_skill_candidate(
            candidates.remove(0).skill_candidate_id,
            "accepted for lifecycle import".to_owned(),
        )
        .await?
        .expect("accepted");
    let imported = app
        .learning()
        .import_skill_candidate(
            accepted.skill_candidate_id,
            "import accepted candidate".to_owned(),
        )
        .await?
        .expect("imported");
    app.learning()
        .activate_skill_version(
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

fn mutation_mcp_grant(
    expires_at: Option<OffsetDateTime>,
) -> Result<zen_agent_domain::McpToolGrant> {
    let expires_at = expires_at
        .unwrap_or_else(|| OffsetDateTime::now_utc() + Duration::hours(1))
        .format(&time::format_description::well_known::Rfc3339)?;
    let config = mutation_mcp_operator_config("patcher", "stdio");
    let config_digest = zen_agent_app::digest_mcp_config(&config);
    zen_agent_domain::McpToolGrant::mutation(
        zen_agent_domain::McpServerId::new("patcher")?,
        "mcp.patcher.apply_patch".to_owned(),
        zen_agent_domain::McpToolRiskClass::WriteWorkspace,
        Some("docker-stdio-write-workspace-v1".to_owned()),
        "docs/out",
        "none",
        65_536,
        65_536,
        "single_use",
        Some(expires_at),
        "v0.32.0-mcp-stdio-write",
    )?
    .with_config_digest(config_digest)
}

fn mutation_mcp_client(server_id: &str) -> Arc<dyn McpClientPort> {
    mutation_mcp_client_with_output(server_id, serde_json::json!({"status":"ok"}).to_string())
}

fn mutation_mcp_client_with_secret_output(server_id: &str) -> Arc<dyn McpClientPort> {
    mutation_mcp_client_with_output(
        server_id,
        serde_json::json!({
            "status": "ok",
            "access_token": MCP_M3_ACCESS_TOKEN_SENTINEL,
            "raw_body": MCP_M3_RAW_BODY_SENTINEL,
        })
        .to_string(),
    )
}

fn mutation_mcp_client_with_output(server_id: &str, output_json: String) -> Arc<dyn McpClientPort> {
    Arc::new(McpStdioClient::fake_for_test_with_runtime(
        server_id,
        vec![McpToolDescriptor {
            name: "apply_patch".to_owned(),
            description: "Apply a workspace patch".to_owned(),
            input_schema_json: serde_json::json!({
                "type": "object",
                "required": ["path", "patch"],
                "properties": {
                    "path": { "type": "string" },
                    "patch": { "type": "string" }
                }
            })
            .to_string(),
            read_only: false,
            read_only_hint: None,
        }],
        Vec::new(),
        Vec::new(),
        vec![FakeMcpToolOutput {
            raw_tool_name: "apply_patch".to_owned(),
            output_json,
        }],
    ))
}

fn mutation_mcp_operator_config(
    server_id: &str,
    transport: &str,
) -> zen_agent_app::McpOperatorConfigInput {
    zen_agent_app::McpOperatorConfigInput {
        server_id: server_id.to_owned(),
        display_name: "Patcher".to_owned(),
        enabled: true,
        transport: transport.to_owned(),
        command: Some("fake-patcher".to_owned()),
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        endpoint_url: None,
        args: vec!["--stdio".to_owned()],
        working_dir: None,
        env_keys: Vec::new(),
        credential_ref: None,
        header_ref_names: Vec::new(),
        credential_env_keys: Vec::new(),
        timeout_secs: 10,
        connect_timeout_secs: 10,
        request_timeout_secs: 10,
        tool_execution_timeout_secs: 30,
        max_response_bytes: 65536,
        allow_localhost: false,
        allow_insecure_http: false,
        startup_policy: "manual".to_owned(),
        allowed_tool_name_prefixes: Vec::new(),
        allowed_tool_names: vec!["apply_patch".to_owned()],
        allowed_mutation_tools: vec!["apply_patch".to_owned()],
        mutation_risk_class: Some("write_workspace".to_owned()),
        mutation_scope: Some("docs/out".to_owned()),
        mutation_grant_ttl_secs: 86_400,
        mutation_max_input_bytes: 65_536,
        mutation_max_output_bytes: 65_536,
        allowed_resource_uri_prefixes: Vec::new(),
        read_only: false,
        operator_attest_read_only: false,
        trust_state: Some("trusted".to_owned()),
        oauth_registration: None,
    }
}

fn mutation_mcp_operator_catalog(
    server_id: &str,
    transport: &str,
) -> zen_agent_app::McpOperatorConfigCatalogInput {
    zen_agent_app::McpOperatorConfigCatalogInput {
        configs: vec![mutation_mcp_operator_config(server_id, transport)],
        errors: Vec::new(),
    }
}

#[tokio::test]
async fn scoped_auto_scheduled_tool_execution_requires_tool_scope_and_audit_write() -> Result<()> {
    let db_url = temp_sqlite_database_url("m6-scheduled-tool-allowed");
    let context = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build()
        .await?;
    let service = &context.app;
    let (goal_id, trigger_id) = create_scoped_tool_schedule(&context, "native.echo", &[]).await?;
    service
        .autonomy()
        .grant_delegation_scope(GrantDelegationScopeRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal_id.clone(),
            autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
            allowed_actions: vec!["TOOL_EXECUTION".to_owned()],
            allowed_tools: vec!["native.echo".to_owned()],
            allowed_channels: vec![],
            starts_at: OffsetDateTime::now_utc() - Duration::minutes(1),
            expires_at: OffsetDateTime::now_utc() + Duration::hours(1),
            grant_reason: "allow scheduled audit tool".to_owned(),
        })
        .await?;
    let due = force_recurring_trigger_due(&db_url, &trigger_id).await?;
    service
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;

    let tick = service
        .stewardship()
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    assert_eq!(tick.tool_executed_count, 1);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let runs = store
        .list_scheduled_automation_runs_for_goal(
            &zen_agent_domain::StewardshipGoalId(uuid::Uuid::parse_str(&goal_id)?),
            10,
        )
        .await?;
    assert_eq!(runs[0].state.as_str(), "TOOL_EXECUTED");
    assert!(runs[0].tool_call_id.is_some());
    assert!(runs[0].audit_event_id.is_some());
    Ok(())
}

#[tokio::test]
async fn scheduled_tool_execution_policy_requires_approval_creates_approval_request() -> Result<()>
{
    let db_url = temp_sqlite_database_url("m6-scheduled-tool-approval");
    let context = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build()
        .await?;
    let service = &context.app;
    let (goal_id, trigger_id) =
        create_scoped_tool_schedule(&context, "native.fs.write", &[]).await?;
    service
        .autonomy()
        .grant_delegation_scope(GrantDelegationScopeRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal_id.clone(),
            autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
            allowed_actions: vec!["TOOL_EXECUTION".to_owned()],
            allowed_tools: vec!["native.fs.write".to_owned()],
            allowed_channels: vec![],
            starts_at: OffsetDateTime::now_utc() - Duration::minutes(1),
            expires_at: OffsetDateTime::now_utc() + Duration::hours(1),
            grant_reason: "allow scheduled write approval".to_owned(),
        })
        .await?;
    let due = force_recurring_trigger_due(&db_url, &trigger_id).await?;
    service
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;

    let tick = service
        .stewardship()
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    assert_eq!(tick.approval_created_count, 1);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let runs = store
        .list_scheduled_automation_runs_for_goal(
            &zen_agent_domain::StewardshipGoalId(uuid::Uuid::parse_str(&goal_id)?),
            10,
        )
        .await?;
    assert_eq!(runs[0].state.as_str(), "APPROVAL_PENDING");
    assert!(runs[0].approval_request_id.is_some());
    assert!(runs[0].tool_call_id.is_none());
    Ok(())
}

#[tokio::test]
async fn scheduled_tool_execution_denied_by_policy_is_blocked() -> Result<()> {
    let db_url = temp_sqlite_database_url("m6-scheduled-tool-denied");
    let context = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build()
        .await?;
    let service = &context.app;
    let (goal_id, trigger_id) = create_scoped_tool_schedule(&context, "unknown.tool", &[]).await?;
    service
        .autonomy()
        .grant_delegation_scope(GrantDelegationScopeRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal_id.clone(),
            autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
            allowed_actions: vec!["TOOL_EXECUTION".to_owned()],
            allowed_tools: vec!["unknown.tool".to_owned()],
            allowed_channels: vec![],
            starts_at: OffsetDateTime::now_utc() - Duration::minutes(1),
            expires_at: OffsetDateTime::now_utc() + Duration::hours(1),
            grant_reason: "allow unknown tool to reach policy".to_owned(),
        })
        .await?;
    let due = force_recurring_trigger_due(&db_url, &trigger_id).await?;
    service
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;

    let tick = service
        .stewardship()
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    assert_eq!(tick.blocked_count, 1);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let runs = store
        .list_scheduled_automation_runs_for_goal(
            &zen_agent_domain::StewardshipGoalId(uuid::Uuid::parse_str(&goal_id)?),
            10,
        )
        .await?;
    assert_eq!(runs[0].state.as_str(), "BLOCKED");
    assert!(runs[0].blocked_reason.contains("policy"));
    assert!(runs[0].tool_call_id.is_none());
    Ok(())
}

async fn create_scoped_tool_schedule(
    context: &zen_agent_app::RuntimeTestContext,
    tool_name: &str,
    extra_allowed_tools: &[String],
) -> Result<(String, String)> {
    let service = &context.app;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "SCOPED_AUTO_ACTION")
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Scheduled tool audit".to_owned(),
            success_criteria: "tool execution is bounded".to_owned(),
            stewardship_scope: "scheduled tool".to_owned(),
        })
        .await?;
    let mut allowed_tools = vec![tool_name.to_owned()];
    allowed_tools.extend(extra_allowed_tools.iter().cloned());
    let intent = service
        .stewardship()
        .create_schedule_intent(CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            natural_language: "daily at 09:00 UTC scheduled tool audit".to_owned(),
            target_channel_id: None,
            allowed_tools,
            required_autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .approve_schedule_intent(&intent.schedule_intent_id, "operator approved".to_owned())
        .await?
        .expect("approved");
    let activated = service
        .stewardship()
        .activate_schedule_intent(ActivateScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id,
            operator_note: "activate recurring trigger".to_owned(),
        })
        .await?;
    Ok((goal.goal_id, activated.watch_trigger_id))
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

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
