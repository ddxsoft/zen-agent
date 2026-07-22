use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    suggested_exact_tool_names, ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState,
    ApprovalSource, CompactionCheckpointRecord, CompressionLayer, LlmCompactionAttemptId,
    LlmCompactionAttemptRecord, LlmCompactionAttemptState, LlmCompactionBreakerPolicy,
    LlmCompactionBreakerReason, LlmCompactionBreakerRecord, LlmCompactionBreakerState,
    LlmCompactionFallbackPolicy, LlmCompactionMode, LlmCompactionPolicy,
    LlmCompactionValidationFailure, McpApprovalBinding, McpApprovalBindingInput,
    McpConnectionState, McpReadOnlyMode, McpServerId, McpTransport, NormalizedProviderError,
    ReactiveRetryAttemptRecordedPayload, RuntimeEventKind, SessionId, TaskId, ToolBackend,
    ToolCallLifecycleState, ToolOutputCompactionEvidence, ToolOutputCompactionRule,
    ToolRuntimeContractKind, ToolRuntimeMatrixRow, ToolRuntimeOutcome, ToolSource,
    SUGGESTED_EXACT_NAME_LIST_CAP, UNKNOWN_OR_INVISIBLE_TOOL_RETRY_BUDGET,
    VISIBLE_TOOL_NAME_LIST_CAP,
};

#[test]
fn approval_source_record_carries_stable_tool_and_expiry_contract() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let record = ApprovalRequestRecord {
        approval_request_id: ApprovalRequestId(Uuid::new_v4()),
        task_id: TaskId(Uuid::new_v4()),
        session_id: SessionId(Uuid::new_v4()),
        tool_call_id: "tool-call-1".to_owned(),
        source: ApprovalSource::AcpV0150FailClosed,
        expires_at: Some(now + time::Duration::seconds(60)),
        requested_action: "deploy".to_owned(),
        reason: "operator approval".to_owned(),
        safety_context: None,
        approval_pattern_key: None,
        operator_explanation: None,
        approval_state: ApprovalRequestState::Pending,
        resolution_note: None,
        created_at: now,
        updated_at: now,
        resolved_at: None,
    };

    assert_eq!(record.tool_call_id, "tool-call-1");
    assert_eq!(record.source.as_str(), "ACP_V0150_FAIL_CLOSED");
    assert_eq!(record.expires_at, Some(now + time::Duration::seconds(60)));
    assert_eq!(
        ApprovalSource::parse("EXISTING_CLIENT").unwrap(),
        ApprovalSource::ExistingClient
    );
    assert!(ApprovalSource::parse("").is_err());
}

#[test]
fn mcp_approval_binding_digest_changes_for_each_security_input() {
    let build = |suffix: &str, field: &str| {
        McpApprovalBinding::new(McpApprovalBindingInput {
            workspace_id: zen_agent_domain::WorkspaceId(format!("workspace-{suffix}")),
            server_id: McpServerId::new("docs-server").expect("server id"),
            raw_tool_name: format!("search_{suffix}"),
            canonical_input_digest: format!("sha256:{}", "a".repeat(64)),
            grant_revision: if field == "grant" {
                "grant-2"
            } else {
                "grant-1"
            }
            .to_owned(),
            policy_revision: if field == "policy" {
                "policy-2"
            } else {
                "policy-1"
            }
            .to_owned(),
            config_digest: format!(
                "sha256:{}",
                if field == "config" { "b" } else { "c" }.repeat(64)
            ),
            catalog_snapshot_digest: format!(
                "sha256:{}",
                if field == "catalog" { "d" } else { "e" }.repeat(64)
            ),
            trust_digest: format!(
                "sha256:{}",
                if field == "trust" { "f" } else { "0" }.repeat(64)
            ),
            descriptor_digest: format!(
                "sha256:{}",
                if field == "descriptor" { "1" } else { "2" }.repeat(64)
            ),
            expires_at: OffsetDateTime::UNIX_EPOCH
                + time::Duration::hours(if field == "expiry" { 2 } else { 1 }),
        })
        .expect("valid binding")
    };

    let baseline = build("baseline", "none");
    for field in [
        "workspace",
        "tool",
        "grant",
        "policy",
        "config",
        "catalog",
        "trust",
        "descriptor",
        "expiry",
    ] {
        assert_ne!(
            baseline.digest(),
            build(field, field).digest(),
            "{field} must bind approval"
        );
    }
}

#[test]
fn mcp_approval_binding_disallows_remembered_approval() {
    let binding = McpApprovalBinding::new(McpApprovalBindingInput {
        workspace_id: zen_agent_domain::WorkspaceId("workspace-a".to_owned()),
        server_id: McpServerId::new("docs-server").expect("server id"),
        raw_tool_name: "search".to_owned(),
        canonical_input_digest: format!("sha256:{}", "a".repeat(64)),
        grant_revision: "grant-1".to_owned(),
        policy_revision: "policy-1".to_owned(),
        config_digest: format!("sha256:{}", "b".repeat(64)),
        catalog_snapshot_digest: format!("sha256:{}", "c".repeat(64)),
        trust_digest: format!("sha256:{}", "d".repeat(64)),
        descriptor_digest: format!("sha256:{}", "e".repeat(64)),
        expires_at: OffsetDateTime::UNIX_EPOCH + time::Duration::hours(1),
    })
    .expect("binding");

    assert!(!binding.allows_remembered_approval());
}

#[test]
fn mcp_approval_reason_codes_are_stable() {
    assert_eq!(
        zen_agent_domain::McpApprovalConsumeOutcome::AlreadyConsumed.as_reason_code(),
        "mcp.tool.approval_replayed"
    );
    assert_eq!(
        zen_agent_domain::McpApprovalConsumeOutcome::BindingMismatch.as_reason_code(),
        "mcp.tool.binding_stale"
    );
}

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
        authorization_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        working_directory: Some("E:/taiyi-soft/zen-agent/crates".to_owned()),
        sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
        estimated_tool_units: 3,
        risk_reason: "workspace shell command requires approval".to_owned(),
        pattern_key:
            "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q"
                .to_owned(),
        operator_explanation: "Runs a shell command inside the configured workspace.".to_owned(),
    };

    assert_eq!(context.sandbox_profile_name, "WORKSPACE_SHELL");
    assert_eq!(
        context.authorization_root.as_deref(),
        Some("E:/taiyi-soft/zen-agent")
    );
    assert_eq!(
        context.working_directory.as_deref(),
        Some("E:/taiyi-soft/zen-agent/crates")
    );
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
    assert_eq!(
        ToolRuntimeContractKind::UnknownOrInvisibleTool.as_str(),
        "unknown_or_invisible_tool"
    );
    assert_eq!(UNKNOWN_OR_INVISIBLE_TOOL_RETRY_BUDGET, 2);
    assert_eq!(VISIBLE_TOOL_NAME_LIST_CAP, 64);
    assert_eq!(SUGGESTED_EXACT_NAME_LIST_CAP, 16);
}

#[test]
fn suggested_exact_tool_names_filters_prefix_matches_and_sets_did_you_mean() {
    let visible = vec![
        "native.echo".to_owned(),
        "native.fs.list".to_owned(),
        "memory.recall_on_demand".to_owned(),
    ];
    let (names, rem, did) = suggested_exact_tool_names("native", &visible);
    assert_eq!(
        names,
        vec!["native.echo".to_owned(), "native.fs.list".to_owned()]
    );
    assert_eq!(rem, 0);
    assert!(did.is_none());

    let single = vec!["native.fs.list".to_owned()];
    let (names, rem, did) = suggested_exact_tool_names("native", &single);
    assert_eq!(names, vec!["native.fs.list".to_owned()]);
    assert_eq!(rem, 0);
    assert_eq!(did.as_deref(), Some("native.fs.list"));

    let (names, _, did) = suggested_exact_tool_names("foo", &visible);
    assert!(names.is_empty());
    assert!(did.is_none());

    let mixed = vec![
        "native".to_owned(),
        "native_fs_list".to_owned(),
        "native.fs.read".to_owned(),
    ];
    let (names, _, _) = suggested_exact_tool_names("native", &mixed);
    assert_eq!(
        names,
        vec!["native_fs_list".to_owned(), "native.fs.read".to_owned()]
    );
}

#[test]
fn llm_compaction_policy_vocabulary_serializes_stably_and_defaults_disabled() {
    assert_eq!(LlmCompactionMode::Deterministic.as_str(), "deterministic");
    assert_eq!(LlmCompactionMode::LlmAssisted.as_str(), "llm_assisted");
    assert_eq!(LlmCompactionMode::Fallback.as_str(), "fallback");

    assert_eq!(
        LlmCompactionFallbackPolicy::Deterministic.as_str(),
        "deterministic"
    );
    assert_eq!(LlmCompactionFallbackPolicy::Reject.as_str(), "reject");

    assert_eq!(LlmCompactionAttemptState::Disabled.as_str(), "disabled");
    assert_eq!(LlmCompactionAttemptState::Prepared.as_str(), "prepared");
    assert_eq!(LlmCompactionAttemptState::Succeeded.as_str(), "succeeded");
    assert_eq!(LlmCompactionAttemptState::FellBack.as_str(), "fell_back");
    assert_eq!(LlmCompactionAttemptState::Rejected.as_str(), "rejected");

    assert_eq!(
        LlmCompactionValidationFailure::EmptySummary.as_str(),
        "empty_summary"
    );
    assert_eq!(
        LlmCompactionValidationFailure::OutputOversize.as_str(),
        "output_oversize"
    );
    assert_eq!(
        LlmCompactionValidationFailure::UnsafeSecretLikeOutput.as_str(),
        "unsafe_secret_like_output"
    );
    assert_eq!(
        LlmCompactionValidationFailure::ToolCallRequested.as_str(),
        "tool_call_requested"
    );

    let policy = LlmCompactionPolicy::default();
    assert!(!policy.enabled);
    assert_eq!(policy.mode.as_str(), "deterministic");
    assert_eq!(policy.fallback.as_str(), "deterministic");
}

#[test]
fn llm_compaction_breaker_vocabulary_is_stable() {
    assert_eq!(LlmCompactionBreakerState::Closed.as_str(), "closed");
    assert_eq!(LlmCompactionBreakerState::Open.as_str(), "open");
    assert_eq!(LlmCompactionBreakerState::HalfOpen.as_str(), "half_open");
    assert_eq!(
        LlmCompactionBreakerState::OperatorDisabled.as_str(),
        "operator_disabled"
    );
    assert_eq!(
        LlmCompactionBreakerReason::ProviderTimeout.as_str(),
        "provider_timeout"
    );
    assert_eq!(
        LlmCompactionBreakerReason::ProviderUnavailable.as_str(),
        "provider_unavailable"
    );
    assert_eq!(
        LlmCompactionBreakerReason::ProviderAuthFailed.as_str(),
        "provider_auth_failed"
    );
    assert_eq!(
        LlmCompactionBreakerReason::ProviderPromptTooLong.as_str(),
        "provider_prompt_too_long"
    );
    assert_eq!(
        LlmCompactionBreakerReason::UnsafeOutput.as_str(),
        "unsafe_output"
    );
    assert_eq!(
        LlmCompactionBreakerReason::OutputOversize.as_str(),
        "output_oversize"
    );
    assert_eq!(
        LlmCompactionBreakerReason::CostOverrun.as_str(),
        "cost_overrun"
    );
    assert_eq!(
        LlmCompactionBreakerReason::ConsecutiveFailures.as_str(),
        "consecutive_failures"
    );
    assert_eq!(
        LlmCompactionBreakerReason::OperatorDisabled.as_str(),
        "operator_disabled"
    );
}

#[test]
fn llm_compaction_breaker_policy_rejects_zero_thresholds() {
    let valid = LlmCompactionBreakerPolicy::default();
    valid.validate().expect("default breaker policy");

    let mut invalid_failures = valid.clone();
    invalid_failures.failure_threshold = 0;
    assert!(invalid_failures.validate().is_err());

    let mut invalid_cooldown = valid;
    invalid_cooldown.open_cooldown_seconds = 0;
    assert!(invalid_cooldown.validate().is_err());
}

#[test]
fn llm_compaction_breaker_record_starts_closed_or_operator_disabled() {
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    let enabled = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
    let disabled = LlmCompactionBreakerRecord::new(session_id, false, now);

    assert_eq!(enabled.state, LlmCompactionBreakerState::Closed);
    assert_eq!(enabled.reason, None);
    assert_eq!(disabled.state, LlmCompactionBreakerState::OperatorDisabled);
    assert_eq!(
        disabled.reason,
        Some(LlmCompactionBreakerReason::OperatorDisabled)
    );
}

#[test]
fn llm_compaction_attempt_rejects_unsafe_labels_and_invalid_units() {
    let session_id = SessionId(Uuid::new_v4());
    let valid = LlmCompactionAttemptRecord::new(
        session_id.clone(),
        CompressionLayer::Microcompact,
        LlmCompactionMode::LlmAssisted,
        Some("stub".to_owned()),
        Some("stub-model".to_owned()),
        1000,
        120,
        LlmCompactionAttemptState::Succeeded,
        None,
        None,
        None,
        Some(42),
        None,
    )
    .expect("valid attempt");
    assert_ne!(valid.attempt_id, LlmCompactionAttemptId(Uuid::nil()));

    let unsafe_label = LlmCompactionAttemptRecord::new(
        session_id.clone(),
        CompressionLayer::Microcompact,
        LlmCompactionMode::LlmAssisted,
        Some("api_key=raw-secret".to_owned()),
        None,
        1000,
        120,
        LlmCompactionAttemptState::FellBack,
        Some("provider_error".to_owned()),
        None,
        Some(LlmCompactionBreakerReason::ProviderUnavailable),
        None,
        None,
    )
    .expect_err("unsafe provider label");
    assert!(unsafe_label.to_string().contains("provider_label"));

    let invalid_units = LlmCompactionAttemptRecord::new(
        session_id,
        CompressionLayer::Microcompact,
        LlmCompactionMode::Fallback,
        None,
        None,
        100,
        101,
        LlmCompactionAttemptState::FellBack,
        Some("output_oversize".to_owned()),
        Some(LlmCompactionValidationFailure::OutputOversize),
        Some(LlmCompactionBreakerReason::OutputOversize),
        None,
        None,
    )
    .expect_err("output units must not exceed input units");
    assert!(invalid_units.to_string().contains("output_units"));
}

#[test]
fn llm_compaction_policy_validates_unit_budget_and_timeout() {
    let valid = LlmCompactionPolicy {
        enabled: true,
        mode: LlmCompactionMode::LlmAssisted,
        max_input_units: 4096,
        max_output_units: 1024,
        timeout_ms: 3_000,
        min_pressure_state: "WARN".to_owned(),
        fallback: LlmCompactionFallbackPolicy::Deterministic,
    };
    valid.validate().expect("valid policy");

    let mut invalid_output = valid.clone();
    invalid_output.max_output_units = invalid_output.max_input_units;
    assert!(invalid_output
        .validate()
        .expect_err("output must be smaller than input")
        .to_string()
        .contains("max_output_units"));

    let mut invalid_timeout = valid.clone();
    invalid_timeout.timeout_ms = 0;
    assert!(invalid_timeout
        .validate()
        .expect_err("timeout must be positive")
        .to_string()
        .contains("timeout_ms"));

    let mut invalid_pressure = valid;
    invalid_pressure.min_pressure_state.clear();
    assert!(invalid_pressure
        .validate()
        .expect_err("pressure state must be present")
        .to_string()
        .contains("min_pressure_state"));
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

    let unknown = ToolRuntimeMatrixRow::unknown_or_invisible_tool();
    assert_eq!(unknown.outcome, ToolRuntimeOutcome::Rejected);
    assert_eq!(
        unknown.contract_kind,
        ToolRuntimeContractKind::UnknownOrInvisibleTool
    );
    assert!(unknown.not_executed);
    assert_eq!(unknown.task_terminal_state, "EXECUTING");
    assert_eq!(unknown.assistant_continuation, "tool_result_retry");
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
    assert_eq!(CompressionLayer::PromptReplay.as_str(), "prompt_replay");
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
