use uuid::Uuid;
use zen_agent_domain::{
    ApprovalRequestState, CompactionCheckpointRecord, CompressionLayer, McpConnectionState,
    McpReadOnlyMode, McpServerId, McpTransport, NormalizedProviderError,
    ReactiveRetryAttemptRecordedPayload, RuntimeEventKind, SessionId, ToolBackend,
    ToolCallLifecycleState, ToolOutputCompactionEvidence, ToolOutputCompactionRule,
    ToolRuntimeContractKind, ToolRuntimeMatrixRow, ToolRuntimeOutcome, ToolSource,
};

#[test]
fn tool_and_approval_lifecycle_contracts_hold() {
    assert!(ToolCallLifecycleState::Requested.can_transition_to(ToolCallLifecycleState::Running));
    assert!(ToolCallLifecycleState::Running.can_transition_to(ToolCallLifecycleState::Succeeded));
    assert!(ToolCallLifecycleState::Running.can_transition_to(ToolCallLifecycleState::Failed));
    assert!(ApprovalRequestState::Pending.can_transition_to(ApprovalRequestState::Approved));
    assert!(ApprovalRequestState::Pending.can_transition_to(ApprovalRequestState::Denied));
    assert!(!ApprovalRequestState::Approved.can_transition_to(ApprovalRequestState::Pending));
}

#[test]
fn approval_request_carries_operator_visible_safety_context() {
    let context = zen_agent_domain::ApprovalSafetyContext {
        command: Some("cargo test -q".to_owned()),
        path: None,
        workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
        estimated_tool_units: 3,
        risk_reason: "workspace shell command requires approval".to_owned(),
        pattern_key:
            "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q"
                .to_owned(),
        operator_explanation: "Runs a shell command inside the configured workspace.".to_owned(),
    };

    assert_eq!(context.sandbox_profile_name, "WORKSPACE_SHELL");
    assert!(context.pattern_key.contains("native.shell.run"));
    assert!(context.operator_explanation.contains("workspace"));
}

#[test]
fn tool_runtime_outcome_contract_names_are_stable() {
    assert_eq!(ToolRuntimeOutcome::Succeeded.as_str(), "SUCCEEDED");
    assert_eq!(ToolRuntimeOutcome::Denied.as_str(), "DENIED");
    assert_eq!(ToolRuntimeOutcome::Rejected.as_str(), "REJECTED");
    assert_eq!(ToolRuntimeOutcome::Failed.as_str(), "FAILED");

    assert_eq!(
        ToolRuntimeContractKind::ApprovalDenied.as_str(),
        "approval_denied"
    );
    assert_eq!(
        ToolRuntimeContractKind::PolicyRejected.as_str(),
        "policy_rejected"
    );
    assert_eq!(
        ToolRuntimeContractKind::SandboxRejected.as_str(),
        "sandbox_rejected"
    );
    assert_eq!(ToolRuntimeContractKind::ToolFailed.as_str(), "tool_failed");
    assert_eq!(
        ToolRuntimeContractKind::ToolSucceeded.as_str(),
        "tool_succeeded"
    );
}

#[test]
fn tool_runtime_matrix_rows_expose_operator_contract() {
    let denied = ToolRuntimeMatrixRow::approval_denied();
    assert_eq!(denied.outcome, ToolRuntimeOutcome::Denied);
    assert_eq!(
        denied.contract_kind,
        ToolRuntimeContractKind::ApprovalDenied
    );
    assert!(denied.not_executed);
    assert_eq!(denied.task_terminal_state, "CANCELED");
    assert_eq!(denied.assistant_continuation, "denial_only");

    let timeout = ToolRuntimeMatrixRow::tool_timeout();
    assert_eq!(timeout.outcome, ToolRuntimeOutcome::Failed);
    assert_eq!(timeout.contract_kind, ToolRuntimeContractKind::ToolFailed);
    assert!(!timeout.not_executed);
    assert_eq!(timeout.task_terminal_state, "FAILED");
    assert_eq!(timeout.assistant_continuation, "terminal_error");

    let partial = ToolRuntimeMatrixRow::partial_output();
    assert_eq!(partial.outcome, ToolRuntimeOutcome::Succeeded);
    assert_eq!(
        partial.contract_kind,
        ToolRuntimeContractKind::ToolSucceeded
    );
    assert!(!partial.not_executed);
    assert_eq!(partial.assistant_continuation, "normal_with_partial_flag");
}

#[test]
fn tool_output_compaction_evidence_preserves_original_and_compacted_sizes() {
    let evidence = ToolOutputCompactionEvidence::new(
        "call-1",
        "native.shell.run",
        ToolOutputCompactionRule::ShellOutputHeadTail,
        4096,
        512,
        Some("stdout exceeded replay budget".to_owned()),
    )
    .expect("valid evidence");

    assert_eq!(evidence.rule.as_str(), "shell_output_head_tail");
    assert_eq!(evidence.original_byte_count, 4096);
    assert_eq!(evidence.compacted_byte_count, 512);
}

#[test]
fn tool_output_compaction_evidence_validates_ids_and_byte_relationships() {
    let empty_id = ToolOutputCompactionEvidence::new(
        "",
        "native.shell.run",
        ToolOutputCompactionRule::ShellOutputHeadTail,
        10,
        5,
        None,
    )
    .expect_err("empty id should fail");
    assert!(empty_id.to_string().contains("tool_call_id"));

    let byte_error = ToolOutputCompactionEvidence::new(
        "call-1",
        "native.shell.run",
        ToolOutputCompactionRule::ShellOutputHeadTail,
        10,
        11,
        None,
    )
    .expect_err("compacted bytes above original should fail");
    assert!(byte_error.to_string().contains("compacted_byte_count"));

    ToolOutputCompactionEvidence::new(
        "call-1",
        "native.echo",
        ToolOutputCompactionRule::None,
        10,
        10,
        None,
    )
    .expect("rule none may preserve original size");
}

#[test]
fn compression_layer_vocabulary_serializes_stably() {
    assert_eq!(CompressionLayer::None.as_str(), "none");
    assert_eq!(
        CompressionLayer::ToolOutputCompaction.as_str(),
        "tool_output_compaction"
    );
    assert_eq!(CompressionLayer::Microcompact.as_str(), "microcompact");
    assert_eq!(
        CompressionLayer::SessionMemoryCheckpoint.as_str(),
        "session_memory_checkpoint"
    );
    assert_eq!(
        CompressionLayer::ReactiveRetryCompaction.as_str(),
        "reactive_retry_compaction"
    );
}

#[test]
fn mcp_vocabulary_string_values_are_stable() {
    assert_eq!(McpTransport::Stdio.as_str(), "stdio");
    assert_eq!(McpConnectionState::NotStarted.as_str(), "not_started");
    assert_eq!(McpConnectionState::Ready.as_str(), "ready");
    assert_eq!(McpConnectionState::Degraded.as_str(), "degraded");
    assert_eq!(McpConnectionState::Blocked.as_str(), "blocked");
    assert_eq!(McpReadOnlyMode::ReadOnly.as_str(), "read_only");
    assert_eq!(McpReadOnlyMode::Blocked.as_str(), "blocked");
}

#[test]
fn mcp_normalized_names_are_stable_and_bounded() -> anyhow::Result<()> {
    let server_id = McpServerId::new("docs-server")?;
    assert_eq!(server_id.as_str(), "docs-server");
    assert_eq!(server_id.source_name(), "mcp:docs-server");
    assert_eq!(
        server_id.normalized_tool_name("search_docs")?,
        "mcp.docs-server.search_docs"
    );
    assert_eq!(
        server_id.normalized_resource_uri("file:///README.md")?,
        "mcp://docs-server/file:///README.md"
    );

    let invalid = McpServerId::new("../secret").expect_err("invalid id");
    assert!(invalid.to_string().contains("server_id"));
    Ok(())
}

#[test]
fn mcp_tool_source_and_backend_strings_are_stable() {
    assert_eq!(ToolSource::Mcp.as_str(), "mcp");
    assert_eq!(ToolBackend::Mcp.as_str(), "mcp");
    assert_eq!(ToolBackend::McpStdio.as_str(), "mcp_stdio");
}

#[test]
fn normalized_provider_error_classifies_prompt_too_long() {
    let error = NormalizedProviderError::prompt_too_long("maximum context length exceeded");

    assert_eq!(error.category, "prompt_too_long");
    assert!(error.message.contains("maximum context length exceeded"));
    assert!(error.operator_note.contains("compression checkpoint"));
}

#[test]
fn normalized_provider_error_classifies_rate_limit() {
    let error = NormalizedProviderError::rate_limited(429);

    assert_eq!(error.category, "rate_limited");
    assert!(error.message.contains("429"));
    assert!(error.operator_note.contains("Back off"));
}

#[test]
fn provider_error_message_classifier_detects_context_length_variants() {
    assert!(NormalizedProviderError::is_prompt_too_long_message(
        "This model's maximum context length is 8192 tokens"
    ));
    assert!(NormalizedProviderError::is_prompt_too_long_message(
        "context_length_exceeded"
    ));
    assert!(NormalizedProviderError::is_prompt_too_long_message(
        "prompt is too long"
    ));
    assert!(!NormalizedProviderError::is_prompt_too_long_message(
        "provider timeout"
    ));
}

#[test]
fn reactive_retry_runtime_event_payload_carries_bounded_attempt_evidence() {
    assert_eq!(
        RuntimeEventKind::ReactiveRetryAttemptRecorded.as_str(),
        "ReactiveRetryAttemptRecorded"
    );

    let payload = ReactiveRetryAttemptRecordedPayload {
        task_id: "task-1".to_owned(),
        retry_attempt_id: "retry-1".to_owned(),
        trigger_error: "prompt_too_long".to_owned(),
        before_checkpoint_id: Some("checkpoint-before".to_owned()),
        after_checkpoint_id: Some("checkpoint-after".to_owned()),
        attempt_no: 1,
        result_state: "succeeded".to_owned(),
        input_units_before: 9000,
        input_units_after: 4200,
    };

    assert_eq!(payload.attempt_no, 1);
    assert!(payload.input_units_before > payload.input_units_after);
    assert_eq!(payload.result_state, "succeeded");
}

#[test]
fn compaction_checkpoint_evidence_validates_source_range_and_byte_relationships() {
    let session_id = SessionId(Uuid::new_v4());
    let valid = CompactionCheckpointRecord::new(
        session_id.clone(),
        CompressionLayer::Microcompact,
        "threshold_warn".to_owned(),
        3,
        9,
        4096,
        1024,
        1200,
        320,
        "retain_decisions_and_open_questions".to_owned(),
        "drop_repeated_tool_noise".to_owned(),
        None,
        None,
    )
    .expect("valid checkpoint");

    assert_eq!(valid.evidence.source_sequence_start, 3);
    assert_eq!(valid.evidence.source_sequence_end, 9);
    assert_eq!(valid.evidence.output_bytes, 1024);

    let invalid_range = CompactionCheckpointRecord::new(
        session_id.clone(),
        CompressionLayer::Microcompact,
        "threshold_warn",
        9,
        3,
        4096,
        1024,
        1200,
        320,
        "retain",
        "drop",
        None,
        None,
    )
    .expect_err("range should be rejected");
    assert!(invalid_range.to_string().contains("source_sequence_end"));

    let invalid_bytes = CompactionCheckpointRecord::new(
        session_id,
        CompressionLayer::Microcompact,
        "threshold_warn",
        3,
        9,
        1024,
        4096,
        1200,
        320,
        "retain",
        "drop",
        None,
        None,
    )
    .expect_err("output bytes should be rejected");
    assert!(invalid_bytes.to_string().contains("output_bytes"));
}
