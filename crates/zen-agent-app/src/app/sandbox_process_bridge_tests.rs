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

pub(super) fn stdio_test_config() -> crate::mcp::operator::McpOperatorConfigInput {
    crate::mcp::operator::McpOperatorConfigInput {
        server_id: "docs".into(),
        display_name: "Docs".into(),
        enabled: true,
        transport: "stdio".into(),
        command: None,
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        endpoint_url: None,
        args: vec![],
        working_dir: None,
        env_keys: vec![],
        credential_ref: None,
        header_ref_names: vec![],
        credential_env_keys: vec![],
        timeout_secs: 2,
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        tool_execution_timeout_secs: 2,
        max_response_bytes: 1024,
        allow_localhost: false,
        startup_policy: "manual".into(),
        allowed_tool_name_prefixes: vec![],
        allowed_tool_names: vec!["search".into()],
        allowed_resource_uri_prefixes: vec![],
        read_only: true,
        operator_attest_read_only: false,
        trust_state: None,
        oauth_registration: None,
        ..Default::default()
    }
}

#[tokio::test]
async fn approved_stdio_handshake_catalog_and_call_are_scoped_and_do_not_report_start_as_execution()
{
    let fixture = process_fixture(CancellationToken::new());
    let digest = fixture.request.plan.tool_descriptor_digest().clone();
    let store = RecordingApprovalAuthorityStore::new(
        (0..20).map(|_| Script::Value(admitted())).collect(),
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            fixture.prepared.clone(),
            fixture.starting.clone(),
            fixture.running.clone(),
            fixture.succeeded.clone(),
        ]
        .into_iter()
        .map(|record| Script::Value(AdvanceExecutionOutcome::Advanced(record)))
        .collect(),
        vec![],
    );
    let responses = [
        serde_json::json!({"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}),
        serde_json::json!({}),
        serde_json::json!({"tools":[{"name":"search","inputSchema":{"type":"object","properties":{"count":{"type":"integer"}}},"annotations":{"readOnlyHint":true}},
            {"name":"write","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":false}}]}),
        serde_json::json!({"content":[{"type":"text","text":"actual tool result"}],"isError":false}),
    ];
    let replies = responses
        .into_iter()
        .enumerate()
        .map(|(index, result)| {
            let mut payload = serde_json::to_vec(
                &serde_json::json!({"jsonrpc":"2.0","id":index+1,"result":result}),
            )
            .unwrap();
            payload.push(b'\n');
            if index == 0 {
                payload.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/");
            } else if index == 1 {
                let mut continuation = b"message\",\"params\":{}}\n".to_vec();
                continuation.extend(payload);
                payload = continuation;
            }
            Ok(BoundedStdioReply::new(payload, false, 1024).unwrap())
        })
        .collect();
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![],
        vec![Ok(SandboxTermination::Terminated)],
        vec![],
    )
    .with_process_session(replies);
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);
    let context = McpProcessSessionContext::new("docs", "workspace-1", "session-1").unwrap();
    let binding = bridge
        .start_mcp_stdio_session(context.clone(), fixture.request)
        .await
        .unwrap();
    assert!(bridge
        .ready_mcp_stdio_tools(&context, &digest)
        .await
        .unwrap()
        .is_empty());
    let config = stdio_test_config();
    let _ = bridge
        .initialize_mcp_stdio_session(&context, &binding, &config, &[])
        .await
        .unwrap();
    let tools = bridge
        .ready_mcp_stdio_tools(&context, &digest)
        .await
        .unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "mcp.docs.search");
    assert_eq!(tools[0].backend, zen_agent_domain::ToolBackend::McpStdio);
    assert_eq!(
        tools[0].input_schema.raw_json_schema.as_ref().unwrap()["properties"]["count"]["type"],
        "integer"
    );
    let other = McpProcessSessionContext::new("docs", "workspace-1", "session-2").unwrap();
    assert!(bridge
        .ready_mcp_stdio_tools(&other, &digest)
        .await
        .unwrap()
        .is_empty());
    assert!(bridge
        .invoke_mcp_stdio_tool(&other, &digest, "search", "{}", &config)
        .await
        .is_err());
    let result = bridge
        .invoke_mcp_stdio_tool(&context, &digest, "search", "{\"count\":2}", &config)
        .await
        .unwrap();
    assert!(result.output_json.contains("actual tool result"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&result.output_json).unwrap()["contract_kind"],
        "mcp_tool_execution_result"
    );
    assert!(result.output_json.len() <= config.max_response_bytes as usize);
    let payloads = runtime.exchange_payloads();
    assert_eq!(payloads.len(), 4);
    assert!(String::from_utf8_lossy(&payloads[1]).contains("notifications/initialized"));
    let call: serde_json::Value = serde_json::from_slice(&payloads[3]).unwrap();
    assert_eq!(call["method"], "tools/call");
    assert_eq!(call["params"]["arguments"]["count"], 2);
    bridge.close_mcp_server(&context).await.unwrap();
    assert!(bridge
        .ready_mcp_stdio_tools(&context, &digest)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        runtime
            .calls()
            .iter()
            .filter(|call| **call == RuntimeCall::Terminate)
            .count(),
        1
    );
}

#[test]
fn mcp_stdio_output_budget_respects_all_limits() {
    use super::sandbox_process_bridge::stdio_result_limit;
    assert_eq!(stdio_result_limit(Some(65_536), 131_072, Some(131_072)), 65_536);
    assert_eq!(stdio_result_limit(Some(65_536), 4_096, Some(8_192)), 4_096);
    assert_eq!(stdio_result_limit(Some(65_536), 4_096, Some(512)), 512);
    assert_eq!(stdio_result_limit(None, 4_096, None), 4_096);
}

#[tokio::test]
async fn write_stdio_session_caps_output_by_grant_and_redacts_credentials() -> anyhow::Result<()> {
    let fixture = process_fixture(CancellationToken::new());
    let digest = fixture.request.plan.tool_descriptor_digest().clone();
    let store = RecordingApprovalAuthorityStore::new(
        (0..20).map(|_| Script::Value(admitted())).collect(),
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            fixture.prepared.clone(),
            fixture.starting.clone(),
            fixture.running.clone(),
            fixture.succeeded.clone(),
        ]
        .into_iter()
        .map(|record| Script::Value(AdvanceExecutionOutcome::Advanced(record)))
        .collect(),
        vec![],
    );
    let secret_output = "token ghp_abcdefghijklmnopqrstuvwxyz0123456789 sk-live-secret Bearer bearer.secret.value";
    let responses = [
        serde_json::json!({"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}),
        serde_json::json!({}),
        serde_json::json!({"tools":[{"name":"write","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":false}}]}),
        serde_json::json!({"content":[{"type":"text","text":secret_output}],"isError":false}),
    ];
    let replies = responses
        .into_iter()
        .enumerate()
        .map(|(index, result)| {
            let mut payload = serde_json::to_vec(
                &serde_json::json!({"jsonrpc":"2.0","id":index+1,"result":result}),
            )
            .unwrap();
            payload.push(b'\n');
            Ok(BoundedStdioReply::new(payload, false, 4096).unwrap())
        })
        .collect();
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![],
        vec![Ok(SandboxTermination::Terminated)],
        vec![],
    )
    .with_process_session(replies);
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);
    let context = McpProcessSessionContext::new("docs", "workspace-1", "session-1").unwrap();
    let binding = bridge
        .start_mcp_stdio_session(context.clone(), fixture.request)
        .await
        .unwrap();

    let mut config = stdio_test_config();
    config.read_only = false;
    config.max_response_bytes = 4_096;
    config.allowed_tool_name_prefixes = vec!["mcp.docs.".into()];
    config.allowed_tool_names = vec!["write".into()];
    config.allowed_mutation_tools = vec!["write".into()];
    config.mutation_risk_class = Some("write_workspace".into());
    config.mutation_scope = Some("docs/out".into());
    let expires_at = (time::OffsetDateTime::now_utc() + time::Duration::hours(1))
        .format(&time::format_description::well_known::Rfc3339)?
        .to_owned();
    let grant = zen_agent_domain::McpToolGrant::mutation(
        zen_agent_domain::McpServerId::new("docs")?,
        "mcp.docs.write".to_owned(),
        zen_agent_domain::McpToolRiskClass::WriteWorkspace,
        Some("docker-stdio-write-workspace-v1".to_owned()),
        "docs/out",
        "none",
        65_536,
        512,
        "once_or_session",
        Some(expires_at),
        "v0.32.0-mcp-stdio-write",
    )?
    .with_config_digest(crate::mcp::operator::digest_mcp_config(&config))?;
    let active_grants = vec![grant];
    let conflicts = bridge
        .initialize_mcp_stdio_session(&context, &binding, &config, &active_grants)
        .await?;
    assert!(conflicts.is_empty());
    let tools = bridge.ready_mcp_stdio_tools(&context, &digest).await?;
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "mcp.docs.write");
    assert_eq!(tools[0].max_result_bytes, Some(512));
    let raw_catalog = bridge
        .mcp_stdio_raw_catalog(&context, &binding)
        .await?
        .expect("approved raw catalog");
    assert_eq!(raw_catalog.len(), 1);
    let result = bridge
        .invoke_mcp_stdio_tool(
            &context,
            &digest,
            "write",
            r#"{"path":"docs/out/a.md"}"#,
            &config,
        )
        .await?;
    assert!(result.output_json.len() <= 512, "{}", result.output_json);
    assert!(result
        .output_json
        .contains("\"content_trust\":\"untrusted_external_tool_output\""));
    for secret in [
        "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        "sk-live-secret",
        "Bearer bearer.secret.value",
    ] {
        assert!(
            !result.output_json.contains(secret),
            "output leaked {secret}: {}",
            result.output_json
        );
    }
    bridge.close_mcp_server(&context).await?;
    Ok(())
}

#[tokio::test]
async fn failed_stdio_initialize_terminates_and_never_publishes_catalog() {
    let fixture = process_fixture(CancellationToken::new());
    let digest = fixture.request.plan.tool_descriptor_digest().clone();
    let store = RecordingApprovalAuthorityStore::new(
        (0..10).map(|_| Script::Value(admitted())).collect(),
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            fixture.prepared.clone(),
            fixture.starting.clone(),
            fixture.running.clone(),
            fixture.failed.clone(),
        ]
        .into_iter()
        .map(|record| Script::Value(AdvanceExecutionOutcome::Advanced(record)))
        .collect(),
        vec![],
    );
    let reply = BoundedStdioReply::new(
        b"{\"jsonrpc\":\"2.0\",\"id\":999,\"result\":{}}\n".to_vec(),
        false,
        1024,
    )
    .unwrap();
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![],
        vec![Ok(SandboxTermination::Terminated)],
        vec![],
    )
    .with_process_session(vec![Ok(reply)]);
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);
    let context = McpProcessSessionContext::new("docs", "workspace-1", "session-1").unwrap();
    let binding = bridge
        .start_mcp_stdio_session(context.clone(), fixture.request)
        .await
        .unwrap();
    assert!(bridge
        .initialize_mcp_stdio_session(&context, &binding, &stdio_test_config(), &[])
        .await
        .is_err());
    assert!(bridge
        .ready_mcp_stdio_tools(&context, &digest)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        runtime.calls(),
        [
            RuntimeCall::Prepare,
            RuntimeCall::Activate,
            RuntimeCall::Exchange,
            RuntimeCall::Terminate
        ]
    );
}

#[tokio::test]
async fn mcp_cancellation_drift_and_shutdown_terminate_and_hide_connections() {
    for reason in ["cancel", "drift", "shutdown", "expiry"] {
        let token = CancellationToken::new();
        let fixture = process_fixture(token.clone());
        let digest = fixture.request.plan.tool_descriptor_digest().clone();
        let mut terminal = fixture.succeeded.clone();
        if reason != "shutdown" {
            terminal.state = ExecutionAuditState::Aborted;
        }
        let store = RecordingApprovalAuthorityStore::new(
            (0..10).map(|_| Script::Value(admitted())).collect(),
            vec![Script::Value(BeginExecutionIntentOutcome::Created(
                fixture.intent.clone(),
            ))],
            [
                fixture.prepared.clone(),
                fixture.starting.clone(),
                fixture.running.clone(),
                terminal,
            ]
            .into_iter()
            .map(|record| Script::Value(AdvanceExecutionOutcome::Advanced(record)))
            .collect(),
            vec![],
        );
        let runtime = ScriptedSandboxRuntime::new(
            vec![Ok(fixture.lease)],
            vec![],
            vec![Ok(SandboxTermination::Terminated)],
            vec![],
        )
        .with_process_session(vec![]);
        let gate = Arc::new(EffectAdmissionGate::new());
        gate.mark_startup_complete_after_empty_recovery();
        let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);
        let context = McpProcessSessionContext::new("docs", "workspace-1", "session-1").unwrap();
        let binding = bridge
            .start_mcp_stdio_session(context.clone(), fixture.request)
            .await
            .unwrap();
        match reason {
            "expiry" => {
                tokio::time::pause();
                tokio::task::yield_now().await;
                tokio::time::advance(std::time::Duration::from_secs(61)).await;
                tokio::time::timeout(std::time::Duration::from_secs(2), async {
                    while !runtime.calls().contains(&RuntimeCall::Terminate) {
                        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                    }
                })
                .await
                .unwrap();
            }
            "cancel" => {
                token.cancel();
                tokio::time::timeout(std::time::Duration::from_secs(2), async {
                    while !runtime.calls().contains(&RuntimeCall::Terminate) {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .unwrap();
            }
            "drift" => bridge
                .retain_application_mcp_servers("session-1", &[])
                .await
                .unwrap(),
            _ => bridge.shutdown_mcp_sessions().await.unwrap(),
        }
        assert!(bridge
            .ready_mcp_stdio_tools(&context, &digest)
            .await
            .unwrap()
            .is_empty());
        bridge
            .close_mcp_stdio_session(&context, &binding, ProcessSessionDisposition::Succeeded)
            .await
            .unwrap();
        assert_eq!(
            runtime
                .calls()
                .iter()
                .filter(|call| **call == RuntimeCall::Terminate)
                .count(),
            1
        );
        if reason == "shutdown" {
            let next = process_fixture(CancellationToken::new());
            assert!(bridge
                .start_mcp_stdio_session(context, next.request)
                .await
                .is_err());
            assert_eq!(
                runtime
                    .calls()
                    .iter()
                    .filter(|call| **call == RuntimeCall::Activate)
                    .count(),
                1
            );
        }
    }
}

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
async fn readonly_git_bridge_reaches_one_activation_and_terminal_audit() {
    let fixture = one_shot_fixture_for_operation(
        zen_agent_domain::ProcessOperationKind::ReadonlyGitQuery,
        CancellationToken::new(),
    );
    let output =
        SandboxExecResult::new(0, b"sanitized git reply".to_vec(), Vec::new(), false, 1024)
            .unwrap();
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(
            fixture.intent.clone(),
        ))],
        vec![
            fixture.prepared.clone(),
            fixture.starting.clone(),
            fixture.running.clone(),
            fixture.succeeded.clone(),
        ]
        .into_iter()
        .map(|record| Script::Value(AdvanceExecutionOutcome::Advanced(record)))
        .collect(),
        vec![],
    );
    let runtime = ScriptedSandboxRuntime::new(
        vec![Ok(fixture.lease)],
        vec![Ok(output.clone())],
        vec![Ok(SandboxTermination::Terminated)],
        vec![],
    );
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);
    assert_eq!(
        bridge
            .execute_readonly_git_one_shot(fixture.request)
            .await
            .unwrap()
            .output,
        output
    );
    assert_eq!(
        runtime.calls(),
        [
            RuntimeCall::Prepare,
            RuntimeCall::Activate,
            RuntimeCall::CollectOutput,
            RuntimeCall::Terminate
        ]
    );
}

#[tokio::test]
async fn readonly_git_bridge_rejects_shell_session_and_closed_gate_without_activation() {
    for request in [
        fixture(CancellationToken::new()).request,
        process_fixture(CancellationToken::new()).request,
        one_shot_fixture_for_operation(
            zen_agent_domain::ProcessOperationKind::ReadonlyGitQuery,
            CancellationToken::new(),
        )
        .request,
    ] {
        let store = RecordingApprovalAuthorityStore::new(vec![], vec![], vec![], vec![]);
        let runtime = ScriptedSandboxRuntime::new(vec![], vec![], vec![], vec![]);
        let bridge =
            SandboxProcessBridge::new(store, runtime.clone(), Arc::new(EffectAdmissionGate::new()));
        assert!(bridge.execute_readonly_git_one_shot(request).await.is_err());
        assert!(runtime.calls().is_empty());
    }
}

#[tokio::test]
async fn readonly_git_authority_and_preexecution_audit_failure_never_activate() {
    for failure in ["authority", "intent", "prepared_audit"] {
        let fixture = one_shot_fixture_for_operation(
            zen_agent_domain::ProcessOperationKind::ReadonlyGitQuery,
            CancellationToken::new(),
        );
        let store = RecordingApprovalAuthorityStore::new(
            if failure == "authority" {
                vec![Script::Fail("test.authority_denied")]
            } else {
                vec![Script::Value(admitted())]
            },
            if failure == "intent" {
                vec![Script::Fail("test.audit_intent_failed")]
            } else {
                vec![Script::Value(BeginExecutionIntentOutcome::Created(
                    fixture.intent.clone(),
                ))]
            },
            vec![Script::Fail("test.preexecution_audit_failed")],
            vec![Script::Value(BreakerMutationOutcome::AlreadyApplied(
                snapshot(AuditBreakerHealth::Open, 1),
            ))],
        );
        let runtime = ScriptedSandboxRuntime::new(
            vec![Ok(fixture.lease)],
            vec![],
            vec![Ok(SandboxTermination::Terminated)],
            vec![],
        );
        let gate = Arc::new(EffectAdmissionGate::new());
        gate.mark_startup_complete_after_empty_recovery();
        let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);
        assert!(bridge
            .execute_readonly_git_one_shot(fixture.request)
            .await
            .is_err());
        assert!(!runtime.calls().contains(&RuntimeCall::Activate));
    }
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
async fn mcp_start_rejects_context_not_bound_to_approved_plan_before_runtime() {
    for context in [
        McpProcessSessionContext::new("docs", "other-workspace", "session-1").unwrap(),
        McpProcessSessionContext::new("docs", "workspace-1", "other-session").unwrap(),
        McpProcessSessionContext::new("other-server", "workspace-1", "session-1").unwrap(),
    ] {
        let fixture = process_fixture(CancellationToken::new());
        let store =
            RecordingApprovalAuthorityStore::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let gate = Arc::new(EffectAdmissionGate::new());
        gate.mark_startup_complete_after_empty_recovery();
        let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);
        let error = bridge
            .start_mcp_stdio_session(context, fixture.request)
            .await
            .unwrap_err();
        assert_eq!(error.reason_code(), "approval.execution_admission_denied");
        assert!(runtime.calls().is_empty());
    }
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
async fn bridge_install_recovers_all_pages_before_admission() {
    use crate::sandbox_execution::tests::support::{fixture_with_execution, StoreCall};
    use zen_agent_domain::{ExecutionIdentity, StartupRecoveryEntry};

    let candidates: Vec<_> = (0..257)
        .map(|_| fixture_with_execution(ExecutionIdentity::new(), CancellationToken::new()).intent)
        .collect();
    let first = candidates[..256].to_vec();
    let second = candidates[256..].to_vec();
    let advances = candidates
        .iter()
        .cloned()
        .map(|mut candidate| {
            candidate.state = ExecutionAuditState::Aborted;
            candidate.state_revision += 1;
            candidate.final_reason_code = Some("approval.execution_recovered_aborted".into());
            Script::Value(AdvanceExecutionOutcome::Advanced(candidate))
        })
        .collect();
    let healthy = snapshot(AuditBreakerHealth::Closed, 0);
    let store = RecordingApprovalAuthorityStore::new(Vec::new(), Vec::new(), advances, Vec::new())
        .with_startup_recovery(
            (0..2).map(|_| Script::Value(healthy.clone())).collect(),
            (0..2)
                .map(|_| Script::Value(BreakerMutationOutcome::AlreadyApplied(healthy.clone())))
                .collect(),
            vec![
                Script::Value(first.clone()),
                Script::Value(second.clone()),
                Script::Value(second.clone()),
                Script::Value(Vec::new()),
            ],
            Vec::new(),
        );
    let reports = [first, second]
        .into_iter()
        .map(|records| {
            let request = SandboxStartupReconcileRequest::new(
                records
                    .into_iter()
                    .map(|record| StartupRecoveryEntry::intent(record.execution_id))
                    .collect(),
            )
            .unwrap();
            Ok(SandboxStartupReconcileReport::new(&request, Vec::new(), 0, 0, 0, 0).unwrap())
        })
        .collect();
    let runtime = ScriptedSandboxRuntime::new(Vec::new(), Vec::new(), Vec::new(), Vec::new())
        .with_startup_reconcile(reports);
    let output = ScriptedOutputBroker::new(Vec::new());
    let bridge = install_recovered_bridge(store.clone(), runtime.clone(), output.clone())
        .await
        .unwrap();

    assert!(bridge.is_ready());
    assert_eq!(
        runtime.calls(),
        [RuntimeCall::ReconcileStartup, RuntimeCall::ReconcileStartup]
    );
    assert_eq!(output.calls(), [OutputCall::Reconcile; 2]);
    assert_eq!(
        store
            .calls()
            .iter()
            .filter(|call| matches!(call, StoreCall::Advance(_)))
            .count(),
        257
    );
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
        trust_binding: None,
        request_id: request_id.clone(),
        requested_execution_id: fixture.request.plan.execution_id().clone(),
        task_id: TaskId(uuid::Uuid::new_v4()),
        session_id: SessionId(uuid::Uuid::new_v4()),
        turn_id: format!("turn-{}", uuid::Uuid::new_v4()),
        tool_call_id: format!("call-{}", uuid::Uuid::new_v4()),
        origin: ExecutionOrigin::LocalInteractive,
        operator_routing_identity: "local-user".to_owned(),
        approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
        target_project_id: None,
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
                trust_binding: None,
                trusted_actor: None,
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

#[tokio::test]
async fn native_opaque_shell_cooperative_interrupt_preserves_output_and_returns_interrupted() {
    use std::time::Duration;

    use sha2::{Digest, Sha256};
    use zen_agent_adapters::{
        current_host_native_backend, default_native_shell_executable,
        inspect_native_resource_identity, NativeLocalSandboxConfig, NativeLocalSandboxRuntime,
        ProgramExecutionObserverHub,
    };
    use zen_agent_domain::{
        ApprovalMode, ApprovalScope, ApprovalTtlPolicy, BackendGeneration, EnvironmentPolicy,
        ExecutionIdentity, ExecutionIntentRecord, ExecutionOrigin, LeaseNonce, LeaseOwnerToken,
        MountAccess, MountRule, NetworkMode, ProcessOperationKind, ProcessPolicy,
        ProgramOutputStream, ResourceBinding, ResourceLimits, RiskAssessment, RiskClass,
        SandboxExecRequest, SandboxExecutionPlan, SandboxExecutionPlanInput,
        SandboxRequestIdentity, ScopedApprovalRequestId, SecurityDigest,
    };
    use zen_agent_ports::ExecutionAuthority;

    let digest = |text: &str| -> SecurityDigest {
        SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(text.as_bytes()))).unwrap()
    };

    let tempdir = tempfile::tempdir().unwrap();
    let workspace = tempdir.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();

    let hub = Arc::new(ProgramExecutionObserverHub::new());
    let runtime = Arc::new(
        NativeLocalSandboxRuntime::new(
            NativeLocalSandboxConfig {
                backend: current_host_native_backend(),
                timeout: Duration::from_secs(30),
                max_input_bytes: 1_048_576,
                max_output_bytes: 65_536,
            },
            BackendGeneration::new(1).unwrap(),
        )
        .unwrap()
        .with_program_observer_hub(hub.clone()),
    );

    let backend = runtime.backend();
    let attestation = runtime.attestation();
    let auth_canon = std::fs::canonicalize(&workspace).unwrap();
    let shell_canon = std::fs::canonicalize(default_native_shell_executable()).unwrap();
    let auth_display =
        zen_agent_adapters::normalize_native_display_path(&auth_canon);
    let auth_binding = ResourceBinding::new(
        auth_display,
        inspect_native_resource_identity(&auth_canon, backend).unwrap(),
    )
    .unwrap();
    let exec_display = zen_agent_adapters::normalize_native_display_path(&shell_canon);
    let exec_binding = ResourceBinding::new(
        exec_display.clone(),
        inspect_native_resource_identity(&shell_canon, backend).unwrap(),
    )
    .unwrap();
    let command = if cfg!(windows) {
        "echo PARTIAL-READY & ping -n 30 127.0.0.1 >nul"
    } else {
        "printf 'PARTIAL-READY\\n'; sleep 30"
    };
    let flag = if cfg!(windows) { "/C" } else { "-c" };
    let argv = vec![exec_display, flag.to_owned(), command.to_owned()];
    let resources = ResourceLimits::bounded_defaults()
        .with_timeout_seconds(30)
        .unwrap();
    let exec =
        SandboxExecRequest::new(argv.clone(), Vec::new(), resources.max_output_bytes()).unwrap();
    let request_identity =
        SandboxRequestIdentity::from_normalized(&argv, digest(""), 0).unwrap();
    let plan = SandboxExecutionPlan::new(SandboxExecutionPlanInput {
        execution_id: ExecutionIdentity::new(),
        schema_revision: 1,
        policy_revision: "v0.20.0-opaque-shell-once-v1".to_owned(),
        workspace_id: "workspace-1".to_owned(),
        session_id: "session-1".to_owned(),
        task_id: "task-1".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        tool_name: "native.shell.run".to_owned(),
        tool_descriptor_digest: digest("native.shell.run"),
        backend,
        backend_version: attestation.backend_version().to_owned(),
        backend_attestation_digest: attestation.attestation_digest().clone(),
        authorization_root: auth_binding.clone(),
        working_directory: auth_binding.clone(),
        executable: exec_binding,
        inputs: Vec::new(),
        request_identity,
        mounts: vec![MountRule::new(
            auth_binding,
            "/workspace",
            MountAccess::ReadWrite,
            Some(resources.scratch_bytes()),
            Some(10_000),
        )
        .unwrap()],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        environment_values: std::collections::BTreeMap::new(),
        resources,
        process: ProcessPolicy {
            operation: ProcessOperationKind::OpaqueShell,
            mode: ExecutionMode::OneShot,
            allow_children: true,
            kill_process_tree: true,
        },
        process_session_ttl_seconds: None,
        normalized_action_digest: digest(command),
        risk: RiskAssessment::new(
            [RiskClass::ProcessExecute, RiskClass::WorkspaceWrite],
            ["sandbox.opaque_shell"],
        )
        .unwrap(),
        approval_mode: ApprovalMode::ApproveOnce,
        legal_approval_scopes: [ApprovalScope::Once].into_iter().collect(),
        required_controls: attestation.supported_controls().clone(),
    })
    .unwrap();

    let cancellation = CancellationToken::new();
    let (progress_tx, mut progress_rx) = tokio::sync::mpsc::channel(32);
    let _observer_guard = hub.register(
        plan.execution_id().to_string(),
        cancellation.clone(),
        progress_tx,
    );

    let execution_id = plan.execution_id().clone();
    let plan_digest = plan.execution_plan_digest().clone();
    let lease_nonce = LeaseNonce::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap();
    let owner_token = LeaseOwnerToken::parse(uuid::Uuid::new_v4().simple().to_string()).unwrap();
    let request_id = ScopedApprovalRequestId::new();
    let record = |state: ExecutionAuditState, state_revision: u64| ExecutionIntentRecord {
        execution_id: execution_id.clone(),
        effect_kind: zen_agent_domain::ExecutionEffectKind::SandboxProcess,
        request_id: request_id.clone(),
        grant_id: None,
        execution_plan_digest: plan_digest.clone(),
        grant_scope_digest: None,
        state,
        state_revision,
        lease_nonce: lease_nonce.clone(),
        owner_token: owner_token.clone(),
        prepared_evidence: None,
        activation_attempted_at: None,
        final_reason_code: None,
        created_at: time::OffsetDateTime::UNIX_EPOCH,
        updated_at: time::OffsetDateTime::UNIX_EPOCH,
    };
    let store = RecordingApprovalAuthorityStore::new(
        vec![Script::Value(admitted()), Script::Value(admitted())],
        vec![Script::Value(BeginExecutionIntentOutcome::Created(record(
            ExecutionAuditState::Intent,
            0,
        )))],
        vec![
            Script::Value(AdvanceExecutionOutcome::Advanced(record(
                ExecutionAuditState::Prepared,
                1,
            ))),
            Script::Value(AdvanceExecutionOutcome::Advanced(record(
                ExecutionAuditState::Starting,
                2,
            ))),
            Script::Value(AdvanceExecutionOutcome::Advanced(record(
                ExecutionAuditState::Running,
                3,
            ))),
            Script::Value(AdvanceExecutionOutcome::Advanced(record(
                ExecutionAuditState::Failed,
                4,
            ))),
        ],
        Vec::new(),
    );
    let gate = Arc::new(EffectAdmissionGate::new());
    gate.mark_startup_complete_after_empty_recovery();
    let bridge = SandboxProcessBridge::new(store, runtime.clone(), gate);
    let request = crate::sandbox_execution::CoordinateExecutionRequest {
        trusted_actor: None,
        authority: ExecutionAuthority::Once { request_id },
        plan,
        exec,
        expected_grant_scope_digest: None,
        reusable_coverage: None,
        lease_nonce,
        owner_token,
        expected_breaker_epoch: 0,
        ttl_policy: ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap(),
        cancellation: cancellation.clone(),
    };

    let cancel_token = cancellation.clone();
    let cancel_child = tokio::spawn(async move {
        let event = tokio::time::timeout(Duration::from_secs(20), progress_rx.recv())
            .await
            .expect("shell child never emitted its start progress line")
            .expect("progress channel closed before shell output");
        assert_eq!(event.stream(), ProgramOutputStream::Stdout);
        assert!(
            event.line_redacted().contains("PARTIAL-READY"),
            "unexpected first progress line: {}",
            event.line_redacted()
        );
        cancel_token.cancel();
    });

    let coordinated = tokio::time::timeout(
        Duration::from_secs(30),
        bridge.execute_shell_one_shot_raw(request),
    )
    .await
    .expect("cooperative interrupt did not return within 30s")
    .expect("cancelled native OpaqueShell must complete gracefully instead of StartAmbiguous");
    cancel_child.await.unwrap();

    assert!(
        coordinated.output.interrupted(),
        "cancel path must report the adapter's authoritative interrupted state"
    );
    assert!(
        !coordinated.output.timed_out(),
        "cancel path must not report timed_out"
    );
    let stdout = String::from_utf8_lossy(coordinated.output.stdout());
    assert!(
        stdout.contains("PARTIAL-READY"),
        "pre-cancel output was lost during cooperative interrupt: {stdout}"
    );
}
