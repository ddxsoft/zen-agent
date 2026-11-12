use std::{collections::BTreeSet, future::Future, path::PathBuf, sync::Arc};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::build_mcp_mutation_preview;
use zen_agent_domain::{
    suggested_exact_tool_names, ApprovalRequestId, BudgetChargeId, BudgetChargeRecord,
    BudgetChargedPayload, LocalEcosystemSnapshot, McpApprovalBinding, McpApprovalBindingDigest,
    McpApprovalBindingInput, McpApprovalConsumeOutcome, McpServerId, McpToolRiskClass,
    ModelMessage, ModelToolCall, PersonalBudgetLimit, PolicyDecisionOutcome,
    PolicyDecisionRecordedPayload, RuntimeEventKind, SandboxProfileSelectedPayload, TaskId,
    ToolBackend, ToolCallCompletedPayload, ToolCallId, ToolCallLifecycleState, ToolCallRecord,
    ToolCallRequestedPayload, ToolCallStartedPayload, ToolPermissionLevel, ToolRuntimeContractKind,
    ToolRuntimeOutcome, ToolSource, ToolSpec, WorkspaceId, VISIBLE_TOOL_NAME_LIST_CAP,
};
use zen_agent_ports::{
    BudgetLedgerPort, BudgetUsageQuery, ExecutionCancellationSafety, McpToolGrantStorePort,
    PolicyEvaluatorPort, SandboxProfileCatalogPort, SessionStorePort, ToolCallStorePort,
    ToolExecutionContext, ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort,
    ToolOutputCompactorPort, ToolRegistryConflict, ToolRegistryPort, ToolSpecQuery,
    MCP_STDIO_SESSION_CONTEXT_REQUIRED,
};

use crate::{
    app::{
        constrained_process_descriptor::{
            ConstrainedProcessBuildContext, ConstrainedProcessDescriptor,
        },
        contracts::{
            ApprovalCommands, McpCatalogRegistryReader, MemoryRecallToolRuntime,
            ReadinessToolReader, RuntimeEventJournal, RuntimeSideEffects,
            SessionToolEcosystemDiagnosticsInput, SkillDiscoveryToolRuntime,
            ToolDiagnosticsEvidenceReader, ToolRuntime,
        },
        core_types::{
            ApprovedToolContinuationInput, ExecuteToolCallInput, PolicyToolApprovalOutcome,
            PolicyToolApprovalRequest, PromptExecutionMode, RegisteredToolCallAppOutcome,
            RegisteredToolExecutionOutcome, RegisteredToolExecutionResult,
            ScopedProcessApprovalRequest, TaskTransitionRecommendation, ToolCallExecutionOutcome,
            ToolCallFailureOutcome, ToolTaskTransitionIntent,
        },
        opaque_shell_admission::{
            opaque_shell_display_command, prepare_opaque_shell, shell_command_and_repeat_intent,
            OpaqueShellBuildContext,
        },
        sandbox_process_bridge::{McpProcessSessionContext, SandboxProcessBridge},
        scoped_approval_handoff::{
            PreparedSandboxContinuation, ScopedApprovalHandoff, ScopedOutputApprovalAdmission,
            ScopedOutputApprovalHandoffInput,
        },
    },
    autonomy::workflow::audit::{
        extract_mcp_mutation_scope_summary, mcp_mutation_risk_class,
        project_mcp_mutation_failure_output, project_mcp_mutation_success_output,
        McpMutationAuditInput,
    },
    ecosystem::{
        snapshot::{
            EcosystemSourceProjectionInput, EcosystemToolProjectionInput, LocalEcosystemBuildInput,
        },
        workflow::build_local_ecosystem_snapshot,
    },
    mcp::diagnostics::McpRuntimeDiagnosticsInput,
    memory::workflow::on_demand_recall::{
        MemoryOnDemandRecallInput, MemoryOnDemandRecallProjection,
    },
    readiness::{
        snapshot::ReadinessCheckSnapshot,
        workflow::{
            build_ecosystem_readiness_check, build_policy_sandbox_budget_readiness_check,
            build_tool_readiness_check, EcosystemReadinessInput, PolicySandboxBudgetReadinessInput,
            ToolReadinessInput,
        },
    },
    session::{
        cancellation::{TurnExecutionContext, TurnPhase},
        snapshot::BudgetUsageAppSnapshot,
    },
    task::{
        diagnostics::build_tool_diagnostics_snapshot_with_runtime_evidence,
        snapshot::{ToolCallSnapshot, ToolDiagnosticsSnapshot},
        workflow::{
            tool_calls::{
                build_tool_call_snapshot, tool_event_output_projection,
                tool_execution_failure_message, tool_failed_output_json,
                tool_failed_output_json_with_evidence, tool_runtime_contract_output_json,
                ParsedToolPrompt,
            },
            visible_tools::{
                resolve_visible_tools, runtime_visible_tool_sandbox_capabilities,
                VisibleToolPromptMode, VisibleToolResolution, VisibleToolResolverContext,
            },
        },
    },
};

use super::admission_gate::find_successful_shell_duplicate;
use super::catalog_resolver::merge_registry_tools_with_snapshot;
use super::container_dispatcher::outcome::{
    persist_pending_output_tool_call, validate_session_tool_binding,
};
use super::container_dispatcher::process::{
    process_backend_requires_v0200_authority, trusted_mcp_process_session_context,
};
use super::ToolService;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    SessionLifecycleState, SessionRecord, TaskLifecycleState, TaskRecord, ToolInputSchema,
};
use zen_agent_ports::TaskStorePort;

#[test]
fn duplicate_shell_guard_only_matches_completed_successful_command() {
    let now = OffsetDateTime::now_utc();
    let mut prior = ToolCallRecord {
            tool_call_id: ToolCallId(Uuid::new_v4()),
            task_id: TaskId(Uuid::new_v4()),
            session_id: zen_agent_domain::SessionId(Uuid::new_v4()),
            tool_name: "native.shell.run".to_owned(),
            input_json: r#"{"command":"seq 1 100 | python3 guess_number.py"}"#.to_owned(),
            lifecycle_state: ToolCallLifecycleState::Succeeded,
            output_json: Some(r#"{"exit_code":0,"timed_out":false,"stdout_truncated":false,"stderr_truncated":false}"#.to_owned()),
            created_at: now,
            updated_at: now,
        };
    let input = r#"{"command":"seq 1 100 | python3 guess_number.py"}"#;
    assert!(find_successful_shell_duplicate(&[prior.clone()], input).is_some());
    assert!(find_successful_shell_duplicate(
        &[prior.clone()],
        r#"{"command":"seq 1 100 | python3 guess_number.py","workspace_files":"data.csv"}"#
    )
    .is_none());
    assert!(
        find_successful_shell_duplicate(&[prior.clone()], r#"{"command":"echo hi"}"#).is_none()
    );
    prior.output_json = Some(r#"{"exit_code":1,"timed_out":false}"#.to_owned());
    assert!(find_successful_shell_duplicate(&[prior.clone()], input).is_none());
    prior.output_json = Some(r#"{"exit_code":0,"timed_out":true}"#.to_owned());
    assert!(find_successful_shell_duplicate(&[prior.clone()], input).is_none());
    prior.lifecycle_state = ToolCallLifecycleState::Failed;
    assert!(find_successful_shell_duplicate(&[prior], input).is_none());
}

#[test]
fn scoped_process_continuation_uses_live_breaker_epoch() {
    let source = include_str!("container_dispatcher/process.rs");
    let marker = "async fn execute_scoped_process_continuation(";
    let start = source
        .find(marker)
        .expect("execute_scoped_process_continuation must exist");
    let body = &source[start..];
    let end = body
        .find("\n    async fn ")
        .or_else(|| body.find("\n    pub("))
        .unwrap_or(body.len().min(start + 4_000));
    let fn_body = &body[..end];
    assert!(
        fn_body.contains("handoff.current_breaker_epoch().await?"),
        "approved process continuation must load the live breaker epoch"
    );
    assert!(
        !fn_body.contains("expected_breaker_epoch: 0"),
        "approved process continuation must not hardcode expected_breaker_epoch: 0"
    );
}

#[test]
fn m5_process_origins_require_typed_authority() {
    for backend in [
        ToolBackend::LocalSkillExecutable,
        ToolBackend::LocalPluginExecutable,
        ToolBackend::McpStdio,
    ] {
        assert!(process_backend_requires_v0200_authority(&backend));
    }
    assert!(!process_backend_requires_v0200_authority(&ToolBackend::Mcp));
    assert!(!process_backend_requires_v0200_authority(
        &ToolBackend::NativeBuiltin,
    ));
}

#[test]
fn mcp_process_session_context_uses_trusted_workspace_and_application_session() {
    let context = trusted_mcp_process_session_context(
        "mcp.docs.search_docs",
        "workspace-trusted",
        "session-trusted",
    )
    .unwrap();

    assert_eq!(context.server_id, "docs");
    assert_eq!(context.workspace_id, "workspace-trusted");
    assert_eq!(context.application_session_id, "session-trusted");
}

#[test]
fn registry_and_snapshot_name_collision_hides_both_tools() {
    let registry_tool = ToolSpec::native(
        "mcp.docs.search_docs",
        "Unexpected registry tool",
        ToolInputSchema::object(Vec::new()),
    );
    let mut snapshot_tool = registry_tool.clone();
    snapshot_tool.source = ToolSource::Mcp;
    snapshot_tool.backend = zen_agent_domain::ToolBackend::Mcp;
    let (tools, conflicts) = merge_registry_tools_with_snapshot(
        vec![registry_tool],
        Vec::new(),
        crate::mcp::catalog_projection::McpSnapshotRegistryProjection {
            tools: vec![snapshot_tool],
            conflicts: Vec::new(),
        },
    );

    assert!(tools.is_empty());
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].tool_name, "mcp.docs.search_docs");
    assert_eq!(conflicts[0].reason, "mcp.catalog.registry_conflict");
}

#[test]
fn workspace_binding_dispatch_revalidates_canonical_containment() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let cwd = root.join("project");
    std::fs::create_dir_all(&cwd)?;
    validate_session_tool_binding(&root, &cwd)?;

    std::fs::remove_dir(&cwd)?;
    let outside = temp.path().join("outside");
    std::fs::create_dir_all(&outside)?;
    create_directory_link(&outside, &cwd)?;
    let error = validate_session_tool_binding(&root, &cwd)
        .expect_err("a replaced working-directory link must fail closed");
    assert_eq!(
        error.to_string(),
        "session.working_directory.outside_authorization_root"
    );
    Ok(())
}

#[cfg(unix)]
fn create_directory_link(target: &std::path::Path, link: &std::path::Path) -> anyhow::Result<()> {
    std::os::unix::fs::symlink(target, link)?;
    Ok(())
}

#[cfg(windows)]
fn create_directory_link(target: &std::path::Path, link: &std::path::Path) -> anyhow::Result<()> {
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()?;
    anyhow::ensure!(output.status.success(), "failed to create test junction");
    Ok(())
}

#[tokio::test]
async fn process_result_remains_running_until_write_approval() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("tool-calls.sqlite3");
    let url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&url).await?;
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
            workspace_id: "workspace-output".to_owned(),
            authorization_root: directory.path().to_path_buf(),
            working_directory: directory.path().to_path_buf(),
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
            workspace_id: session.workspace_id,
            input_text: "tool:constrained.snapshot.test".to_owned(),
            lifecycle_state: TaskLifecycleState::Executing,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let call = store
        .create_tool_call(ToolCallRecord {
            tool_call_id: ToolCallId(Uuid::new_v4()),
            task_id: task.task_id,
            session_id: task.session_id,
            tool_name: "constrained.snapshot.test".to_owned(),
            input_json: "{}".to_owned(),
            lifecycle_state: ToolCallLifecycleState::Running,
            output_json: None,
            created_at: now,
            updated_at: now,
        })
        .await?;

    persist_pending_output_tool_call(&store, call.clone(), "{\"exit_code\":0}".to_owned()).await?;
    let persisted = store.get_tool_call(&call.tool_call_id).await?.unwrap();
    assert_eq!(persisted.lifecycle_state, ToolCallLifecycleState::Running);
    assert_eq!(persisted.output_json.as_deref(), Some("{\"exit_code\":0}"));
    Ok(())
}

#[test]
fn tool_service_modules_stay_under_line_budget() {
    fn visit(dir: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("tool directory") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                visit(&path, files);
            } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                files.push(path);
            }
        }
    }
    let services = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app/services");
    let facade_lines = std::fs::read_to_string(services.join("tool.rs"))
        .unwrap()
        .lines()
        .count();
    assert!(facade_lines < 600, "tool.rs has {facade_lines} lines");
    let mut files = Vec::new();
    visit(&services.join("tool"), &mut files);
    for required in [
        "catalog_resolver.rs",
        "admission_gate.rs",
        "diagnostics_reader.rs",
        "container_dispatcher/mod.rs",
        "container_dispatcher/process.rs",
        "container_dispatcher/special_tools.rs",
        "container_dispatcher/outcome.rs",
        "tests.rs",
    ] {
        assert!(
            services.join("tool").join(required).is_file(),
            "missing {required}"
        );
    }
    for file in files {
        let lines = std::fs::read_to_string(&file).unwrap().lines().count();
        assert!(lines < 1500, "{} has {lines} lines", file.display());
    }
}
