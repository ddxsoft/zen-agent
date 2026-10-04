use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    AuditBreakerHealth, BackendKind, BoundedStdioExchange, BoundedStdioReply, ExecutionAuditState,
    ExecutionMode, SandboxExecResult, SandboxStartupReconcileReport,
    SandboxStartupReconcileRequest, SandboxTermination,
};
use zen_agent_ports::{
    AdvanceExecutionOutcome, BeginExecutionIntentOutcome, BreakerMutationOutcome,
    EffectAdmissionOutcome,
};

use super::sandbox_process_bootstrap::{install_recovered_bridge, load_or_create_service_identity};
use super::sandbox_process_bridge::{McpProcessSessionContext, SandboxProcessBridge};
use crate::sandbox_execution::{
    tests::output_broker::{OutputCall, ScriptedOutputBroker},
    tests::support::{
        admitted, fixture, one_shot_fixture_for_operation, process_fixture, snapshot,
        RecordingApprovalAuthorityStore, RuntimeCall, Script, ScriptedSandboxRuntime,
    },
    EffectAdmissionGate, ProcessSessionDisposition,
};

#[tokio::test]
async fn internal_bridge_with_typed_authority_reaches_one_activation() {
    let fixture = fixture(CancellationToken::new());
    let output = SandboxExecResult::new(0, b"ok".to_vec(), Vec::new(), false, 1024).unwrap();
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.succeeded.clone())),
        ],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![Ok(output.clone())],
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    );
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);

    let result = bridge.execute_one_shot(fixture.request).await.unwrap();

    assert_eq!(result.execution.state, ExecutionAuditState::Succeeded);
    assert_eq!(result.output, output);
    assert_eq!(
        runtime.calls(),
        [
            RuntimeCall::Prepare,
            RuntimeCall::Activate,
            RuntimeCall::CollectOutput,
            RuntimeCall::Terminate,
        ]
    );
}

#[tokio::test]
async fn typed_shell_one_shot_maps_coordinator_output_to_tool_result() {
    let fixture = fixture(CancellationToken::new());
    assert_eq!(
        fixture.request.plan.process().operation,
        zen_agent_domain::ProcessOperationKind::OpaqueShell
    );
    assert_eq!(
        fixture.request.plan.process().mode,
        zen_agent_domain::ExecutionMode::OneShot
    );
    let output = SandboxExecResult::new(
        0,
        b"shell stdout".to_vec(),
        b"shell stderr".to_vec(),
        false,
        1024,
    )
    .unwrap();
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.succeeded.clone())),
        ],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![Ok(output)],
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    );
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);

    let result = bridge
        .execute_shell_one_shot(fixture.request)
        .await
        .unwrap();
    let output: serde_json::Value = serde_json::from_str(&result.output_json).unwrap();

    assert_eq!(output["exit_code"], 0);
    assert_eq!(output["stdout"], "shell stdout");
    assert_eq!(output["stderr"], "shell stderr");
    assert_eq!(output["stdout_truncated"], false);
    assert_eq!(output["stderr_truncated"], false);
    assert_eq!(output["shell_host"], "docker");
    assert_eq!(output["shell_classification"], "sandboxed_opaque");
    assert_eq!(output["sandbox_working_directory"], "/workspace");
    assert_eq!(output["workspace_view"], "isolated_snapshot");
    assert_eq!(output["host_absolute_paths_available"], false);
    assert!(output["workspace_path_hint"]
        .as_str()
        .unwrap()
        .contains("relative paths"));
    assert_eq!(
        runtime.calls(),
        [
            RuntimeCall::Prepare,
            RuntimeCall::Activate,
            RuntimeCall::CollectOutput,
            RuntimeCall::Terminate,
        ]
    );
}

#[tokio::test]
async fn shell_bridge_rejects_non_shell_session_before_any_port_call() {
    let fixture = process_fixture(CancellationToken::new());
    let store =
        RecordingApprovalAuthorityStore::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);

    let error = bridge
        .execute_shell_one_shot(fixture.request)
        .await
        .unwrap_err();

    assert_eq!(error.reason_code(), "approval.execution_admission_denied");
    assert!(runtime.calls().is_empty());
}

#[tokio::test]
async fn typed_extension_one_shot_accepts_only_skill_or_plugin_operation() {
    for operation in [
        zen_agent_domain::ProcessOperationKind::LocalSkillExecutable,
        zen_agent_domain::ProcessOperationKind::LocalPluginExecutable,
    ] {
        let fixture = one_shot_fixture_for_operation(operation, CancellationToken::new());
        assert_eq!(fixture.request.plan.backend(), BackendKind::Docker);
        assert_eq!(fixture.request.plan.process().mode, ExecutionMode::OneShot);
        assert_eq!(fixture.request.plan.process().operation, operation);
        let output =
            SandboxExecResult::new(0, b"extension output".to_vec(), Vec::new(), false, 1024)
                .unwrap();
        let store = RecordingApprovalAuthorityStore::new(
            vec![Script::Value(admitted()), Script::Value(admitted())],
            vec![Script::Value(BeginExecutionIntentOutcome::Created(
                fixture.intent.clone(),
            ))],
            vec![
                Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
                Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
                Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
                Script::Value(AdvanceExecutionOutcome::Advanced(fixture.succeeded.clone())),
            ],
            Vec::new(),
        );
        let runtime = ScriptedSandboxRuntime::new(
            vec![Ok(fixture.lease)],
            vec![Ok(output.clone())],
            vec![Ok(SandboxTermination::Terminated)],
            Vec::new(),
        );
        let gate = Arc::new(EffectAdmissionGate::new());
        gate.mark_startup_complete_after_empty_recovery();
        let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);

        let result = bridge
            .execute_extension_one_shot(fixture.request)
            .await
            .unwrap();

        assert_eq!(result.output, output);
        assert_eq!(
            runtime.calls(),
            [
                RuntimeCall::Prepare,
                RuntimeCall::Activate,
                RuntimeCall::CollectOutput,
                RuntimeCall::Terminate,
            ]
        );
    }
}

#[tokio::test]
async fn constrained_snapshot_test_reaches_exactly_one_activation() {
    let fixture = one_shot_fixture_for_operation(
        zen_agent_domain::ProcessOperationKind::ConstrainedSnapshotTest,
        CancellationToken::new(),
    );
    let output = SandboxExecResult::new(0, Vec::new(), Vec::new(), false, 1024).unwrap();
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.succeeded.clone())),
        ],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![Ok(output)],
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    );
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);

    bridge
        .execute_constrained_one_shot(fixture.request)
        .await
        .unwrap();

    assert_eq!(
        runtime.calls(),
        [
            RuntimeCall::Prepare,
            RuntimeCall::Activate,
            RuntimeCall::CollectOutput,
            RuntimeCall::Terminate,
        ]
    );
}

#[tokio::test]
async fn extension_bridge_rejects_shell_before_any_port_call() {
    let fixture = fixture(CancellationToken::new());
    let store =
        RecordingApprovalAuthorityStore::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);

    let error = bridge
        .execute_extension_one_shot(fixture.request)
        .await
        .unwrap_err();

    assert_eq!(error.reason_code(), "approval.execution_admission_denied");
    assert!(runtime.calls().is_empty());
}

#[tokio::test]
async fn mcp_registry_starts_once_exchanges_twice_and_closes_idempotently() {
    let fixture = process_fixture(CancellationToken::new());
    let store = RecordingApprovalAuthorityStore::new(
        vec![
            Script::Value(admitted()),
            Script::Value(admitted()),
            Script::Value(admitted()),
            Script::Value(admitted()),
        ],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.succeeded.clone())),
        ],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        Vec::new(),
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    )
    .with_process_session(vec![
        Ok(BoundedStdioReply::new(b"one".to_vec(), false, 1024).unwrap()),
        Ok(BoundedStdioReply::new(b"two".to_vec(), false, 1024).unwrap()),
    ]);
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);
    let context = McpProcessSessionContext::new("docs", "workspace-1", "session-1").unwrap();

    let binding = bridge
        .start_mcp_stdio_session(context.clone(), fixture.request)
        .await
        .unwrap();
    for expected in [b"one".as_slice(), b"two".as_slice()] {
        let reply = bridge
            .exchange_mcp_stdio_session(
                &context,
                &binding,
                BoundedStdioExchange::new(Vec::new(), 100, 1024).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(reply.payload(), expected);
    }
    bridge
        .close_mcp_stdio_session(&context, &binding, ProcessSessionDisposition::Succeeded)
        .await
        .unwrap();
    bridge
        .close_mcp_stdio_session(&context, &binding, ProcessSessionDisposition::Succeeded)
        .await
        .unwrap();

    assert_eq!(
        runtime.calls(),
        [
            RuntimeCall::Prepare,
            RuntimeCall::Activate,
            RuntimeCall::Exchange,
            RuntimeCall::Exchange,
            RuntimeCall::Terminate,
        ]
    );
}

#[tokio::test]
async fn mcp_registry_rejects_cross_workspace_reuse_before_exchange() {
    let fixture = process_fixture(CancellationToken::new());
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
        ],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        Vec::new(),
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    )
    .with_process_session(Vec::new());
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);
    let context = McpProcessSessionContext::new("docs", "workspace-1", "session-1").unwrap();
    let binding = bridge
        .start_mcp_stdio_session(context.clone(), fixture.request)
        .await
        .unwrap();
    let other = McpProcessSessionContext::new("docs", "workspace-2", "session-1").unwrap();

    let error = bridge
        .exchange_mcp_stdio_session(
            &other,
            &binding,
            BoundedStdioExchange::new(Vec::new(), 100, 1024).unwrap(),
        )
        .await
        .unwrap_err();

    assert_eq!(error.reason_code(), "approval.execution_admission_denied");
    assert_eq!(
        runtime.calls(),
        [RuntimeCall::Prepare, RuntimeCall::Activate]
    );
}

#[tokio::test]
async fn mcp_registry_rejects_cross_application_session_reuse_before_exchange() {
    let fixture = process_fixture(CancellationToken::new());
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
        ],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        Vec::new(),
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    )
    .with_process_session(Vec::new());
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);
    let context = McpProcessSessionContext::new("docs", "workspace-1", "session-1").unwrap();
    let binding = bridge
        .start_mcp_stdio_session(context, fixture.request)
        .await
        .unwrap();
    let other = McpProcessSessionContext::new("docs", "workspace-1", "session-2").unwrap();

    let error = bridge
        .exchange_mcp_stdio_session(
            &other,
            &binding,
            BoundedStdioExchange::new(Vec::new(), 100, 1024).unwrap(),
        )
        .await
        .unwrap_err();

    assert_eq!(error.reason_code(), "approval.execution_admission_denied");
    assert_eq!(
        runtime.calls(),
        [RuntimeCall::Prepare, RuntimeCall::Activate]
    );
}

#[tokio::test]
async fn mcp_registry_rejects_mismatched_execution_plan_without_second_activation() {
    let first = process_fixture(CancellationToken::new());
    let second = process_fixture(CancellationToken::new());
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            first.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(first.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(first.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(first.running.clone())),
        ],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(first.lease)],
        Vec::new(),
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    )
    .with_process_session(Vec::new());
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);
    let context = McpProcessSessionContext::new("docs", "workspace-1", "session-1").unwrap();
    bridge
        .start_mcp_stdio_session(context.clone(), first.request)
        .await
        .unwrap();

    let error = bridge
        .start_mcp_stdio_session(context, second.request)
        .await
        .unwrap_err();

    assert_eq!(error.reason_code(), "approval.execution_admission_denied");
    assert_eq!(
        runtime.calls(),
        [RuntimeCall::Prepare, RuntimeCall::Activate]
    );
}

#[tokio::test]
async fn mcp_registry_concurrent_close_terminates_once() {
    let fixture = process_fixture(CancellationToken::new());
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.succeeded.clone())),
        ],
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        Vec::new(),
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    )
    .with_process_session(Vec::new());
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = Arc::new(SandboxProcessBridge::new(store, runtime.clone(), gate));
    let context = McpProcessSessionContext::new("docs", "workspace-1", "session-1").unwrap();
    let binding = bridge
        .start_mcp_stdio_session(context.clone(), fixture.request)
        .await
        .unwrap();

    let (left, right) = tokio::join!(
        bridge.close_mcp_stdio_session(&context, &binding, ProcessSessionDisposition::Succeeded),
        bridge.close_mcp_stdio_session(&context, &binding, ProcessSessionDisposition::Succeeded)
    );

    left.unwrap();
    right.unwrap();
    assert_eq!(
        runtime
            .calls()
            .iter()
            .filter(|call| **call == RuntimeCall::Terminate)
            .count(),
        1
    );
}

#[tokio::test]
async fn breaker_epoch_change_prevents_starting() {
    let fixture = fixture(CancellationToken::new());
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(EffectAdmissionOutcome::EpochChanged(
            snapshot(AuditBreakerHealth::Closed, 1),
        ))],
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);

    let error = bridge.execute_one_shot(fixture.request).await.unwrap_err();

    assert_eq!(error.reason_code(), "approval.execution_admission_denied");
    assert!(runtime.calls().is_empty());
}

#[tokio::test]
async fn internal_bridge_process_session_starts_once() {
    let fixture = process_fixture(CancellationToken::new());
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.prepared.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.starting.clone())),
            Script::Value(AdvanceExecutionOutcome::Advanced(fixture.running.clone())),
        ],
        Vec::new(),
    );
    let runtime =
        ScriptedSandboxRuntime::new(vec![Ok(fixture.lease)], Vec::new(), Vec::new(), Vec::new())
            .with_process_session(Vec::new());
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);

    let session = bridge.start_process_session(fixture.request).await.unwrap();

    assert_eq!(session.execution_state(), ExecutionAuditState::Running);
    assert_eq!(
        runtime
            .calls()
            .iter()
            .filter(|call| **call == RuntimeCall::Activate)
            .count(),
        1
    );
}

#[tokio::test]
async fn readiness_changes_only_after_empty_recovery_and_healthy_admission() {
    let store =
        RecordingApprovalAuthorityStore::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
            .with_startup_recovery(
                vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
                vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
                    snapshot(AuditBreakerHealth::Closed, 0),
                ))],
                vec![Script::Value(Vec::new()), Script::Value(Vec::new())],
                Vec::new(),
            );
    let request = SandboxStartupReconcileRequest::new(Vec::new()).unwrap();
    let report = SandboxStartupReconcileReport::new(&request, Vec::new(), 0, 0, 0, 0).unwrap();
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![Ok(report)]);
    let gate = Arc::new(EffectAdmissionGate::new());
    let bridge = SandboxProcessBridge::new(store, runtime, gate);

    assert!(!bridge.is_ready());
    let summary = bridge.recover_startup(256).await.unwrap();

    assert!(summary.startup_complete);
    assert!(bridge.is_ready());
}

#[test]
fn service_identity_is_stable_and_missing_or_corrupt_recovery_metadata_denies() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let identity = format!("sha256:{}", "a".repeat(64));

    let first = load_or_create_service_identity(root, &identity, false).unwrap();
    let second = load_or_create_service_identity(root, &identity, false).unwrap();
    assert_eq!(first, second);

    let wrong = format!("sha256:{}", "b".repeat(64));
    assert!(load_or_create_service_identity(root, &wrong, false).is_err());

    let metadata = root.join("service-instance-v1.json");
    std::fs::write(&metadata, b"corrupt").unwrap();
    assert!(load_or_create_service_identity(root, &identity, true).is_err());
    std::fs::remove_file(&metadata).unwrap();
    assert!(load_or_create_service_identity(root, &identity, true).is_err());
}

#[tokio::test]
async fn bridge_is_installed_only_after_empty_startup_recovery() {
    let store =
        RecordingApprovalAuthorityStore::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
            .with_startup_recovery(
                vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
                vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
                    snapshot(AuditBreakerHealth::Closed, 0),
                ))],
                vec![Script::Value(Vec::new()), Script::Value(Vec::new())],
                Vec::new(),
            );
    let request = SandboxStartupReconcileRequest::new(Vec::new()).unwrap();
    let report = SandboxStartupReconcileReport::new(&request, Vec::new(), 0, 0, 0, 0).unwrap();
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![Ok(report)]);
    let output = ScriptedOutputBroker::new(Vec::new());

    let bridge = install_recovered_bridge(store, runtime, output.clone())
        .await
        .unwrap();

    assert!(bridge.is_ready());
    assert_eq!(output.calls(), [OutputCall::Reconcile]);
}

#[tokio::test]
async fn startup_recovery_more_work_keeps_bridge_uninstalled() {
    let candidate = fixture(CancellationToken::new()).intent;
    let store =
        RecordingApprovalAuthorityStore::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
            .with_startup_recovery(
                vec![Script::Value(snapshot(AuditBreakerHealth::Closed, 0))],
                vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
                    snapshot(AuditBreakerHealth::Closed, 0),
                ))],
                vec![Script::Value(Vec::new()), Script::Value(vec![candidate])],
                Vec::new(),
            );
    let request = SandboxStartupReconcileRequest::new(Vec::new()).unwrap();
    let report = SandboxStartupReconcileReport::new(&request, Vec::new(), 0, 0, 0, 0).unwrap();
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(vec![Ok(report)]);
    let output = ScriptedOutputBroker::new(Vec::new());

    let result = install_recovered_bridge(store, runtime.clone(), output).await;

    assert!(result.is_err());
    assert_eq!(runtime.calls(), [RuntimeCall::ReconcileStartup]);
}

#[tokio::test]
async fn internal_bridge_with_real_m3_authority_reaches_one_activation() {
    use zen_agent_adapters::{migrate_approval_authority_v0200, SqliteApprovalAuthorityStore};
    use zen_agent_domain::{
        ApprovalRequestLifecycle, ApprovalScope, BackendKind, ExecutionOrigin, RiskClass,
        ScopedApprovalRequestRecord, SessionId, TaskId,
    };
    use zen_agent_ports::{
        ApprovalAuthorityStorePort, ApprovalDecision, CreateScopedApprovalOutcome,
        DecideScopedApprovalCommand, DecideScopedApprovalOutcome, ExecutionAuthority,
    };

    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("m5-real-authority.db");
    migrate_approval_authority_v0200(&database).await.unwrap();
    let fixture = fixture(CancellationToken::new());
    let store = Arc::new(
        SqliteApprovalAuthorityStore::connect_v0200_fenced(
            &database,
            fixture.request.ttl_policy.clone(),
        )
        .await
        .unwrap(),
    );
    let now = time::OffsetDateTime::now_utc();
    let request_id = match &fixture.request.authority {
        ExecutionAuthority::Once { request_id } => request_id.clone(),
        ExecutionAuthority::Reusable { .. } => panic!("fixture must use once authority"),
    };
    let approval = ScopedApprovalRequestRecord {
        request_id: request_id.clone(),
        requested_execution_id: fixture.request.plan.execution_id().clone(),
        task_id: TaskId(uuid::Uuid::new_v4()),
        session_id: SessionId(uuid::Uuid::new_v4()),
        turn_id: format!("turn-{}", uuid::Uuid::new_v4()),
        tool_call_id: format!("call-{}", uuid::Uuid::new_v4()),
        origin: ExecutionOrigin::LocalInteractive,
        operator_routing_identity: "local-user".to_owned(),
        tool_name: "native.shell.run".to_owned(),
        tool_descriptor_digest: zen_agent_domain::SecurityDigest::parse(format!(
            "sha256:{}",
            "1".repeat(64)
        ))
        .unwrap(),
        risk_classes: [RiskClass::ProcessExecute].into_iter().collect(),
        reason_codes: ["approval.required".to_owned()].into_iter().collect(),
        summary: zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
            "native.shell.run",
            &fixture.request.plan.execution_plan_digest().clone(),
            None,
        )
        .unwrap(),
        backend: BackendKind::Docker,
        execution_plan_digest: fixture.request.plan.execution_plan_digest().clone(),
        candidate_grant_scope_digest: None,
        candidate_grant_scope_json: None,
        requested_scope: ApprovalScope::Once,
        legal_scopes: [ApprovalScope::Once].into_iter().collect(),
        effective_scope: None,
        policy_revision: "policy-v1".to_owned(),
        state: ApprovalRequestLifecycle::Pending,
        expires_at: now + time::Duration::minutes(10),
        decision_actor: None,
        decision_note: None,
        created_at: now,
        updated_at: now,
    };
    assert!(matches!(
        store.create_scoped_request(approval.clone()).await.unwrap(),
        CreateScopedApprovalOutcome::Created(_)
    ));
    assert!(matches!(
        store
            .decide_scoped_request(DecideScopedApprovalCommand {
                request_id,
                expected_updated_at: approval.updated_at,
                decision: ApprovalDecision::Approve,
                selected_scope: approval.requested_scope,
                actor: "operator-a".to_owned(),
                note: "approve once".to_owned(),
                ttl_policy: fixture.request.ttl_policy.clone(),
                now: now + time::Duration::seconds(1),
            })
            .await
            .unwrap(),
        DecideScopedApprovalOutcome::Resolved(_)
    ));
    let request = SandboxStartupReconcileRequest::new(Vec::new()).unwrap();
    let report = SandboxStartupReconcileReport::new(&request, Vec::new(), 0, 0, 0, 0).unwrap();
    let output = SandboxExecResult::new(0, b"ok".to_vec(), Vec::new(), false, 1024).unwrap();
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![Ok(output)],
        vec![Ok(SandboxTermination::Terminated)],
        Vec::new(),
    )
    .with_startup_reconcile(vec![Ok(report)]);
    let output_broker = ScriptedOutputBroker::new(Vec::new());
    let bridge = install_recovered_bridge(store, runtime.clone(), output_broker)
        .await
        .unwrap();

    let result = bridge.execute_one_shot(fixture.request).await.unwrap();

    assert_eq!(result.execution.state, ExecutionAuditState::Succeeded);
    assert_eq!(
        runtime
            .calls()
            .iter()
            .filter(|call| **call == RuntimeCall::Activate)
            .count(),
        1
    );
}
