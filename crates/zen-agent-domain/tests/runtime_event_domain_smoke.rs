use zen_agent_domain::{
    ApprovalRememberedDecisionAppliedPayload, ApprovalRememberedDecisionRejectedPayload,
    ApprovalRequiredPayload, ApprovalResolvedPayload, AssistantDeltaPayload,
    AssistantTurnCompletedPayload, CalibrationObservationDegradedPayload,
    ContextFinalGuardEvaluatedPayload, ContextSignalEmittedPayload, ModelCallCompletedPayload,
    ModelCallStartedPayload, NormalizedProviderError, ProviderErrorClassifiedPayload,
    ProviderUsageRecordedPayload, RuntimeEventKind, SessionInterruptedPayload,
    SessionResumedPayload, SessionSkillStateRestoredPayload, SkillContextSkippedPayload,
    SkillPromptIndexMeasuredPayload, TaskStateChangedPayload, ToolCallCompletedPayload,
    ToolCallRequestedPayload, ToolCallStartedPayload, TurnCancelledPayload,
    UserPromptSubmittedPayload,
};

#[test]
fn final_guard_event_payload_is_bounded_and_round_trips() -> anyhow::Result<()> {
    assert_eq!(
        RuntimeEventKind::ContextFinalGuardEvaluated.as_str(),
        "ContextFinalGuardEvaluated"
    );
    let payload = ContextFinalGuardEvaluatedPayload {
        task_id: "task-1".to_owned(),
        model_call_id: "call-1".to_owned(),
        attempt_id: "attempt-1".to_owned(),
        provider: "provider-1".to_owned(),
        model: "model-1".to_owned(),
        state: "context_exhausted".to_owned(),
        reason: "final_hard_limit_exceeded".to_owned(),
        estimated_input_units: 2_001,
        hard_input_limit_units: 2_000,
        remaining_reducible_stage_count: 0,
        degraded_stage_count: 1,
        provider_call_allowed: false,
        context_control_evidence_v2: None,
        context_evidence_projection_degraded_reason: None,
    };
    let json = serde_json::to_string(&payload)?;
    assert_eq!(
        serde_json::from_str::<ContextFinalGuardEvaluatedPayload>(&json)?,
        payload
    );
    assert!(!json.contains("prompt"));
    Ok(())
}

#[test]
fn m4_final_guard_payload_loads_pre_rollout_json() -> anyhow::Result<()> {
    let legacy = r#"{
        "task_id":"task-legacy","model_call_id":"call-legacy",
        "attempt_id":"attempt-legacy","provider":"stub","model":"stub",
        "state":"safe","reason":"within_hard_limit",
        "estimated_input_units":100,"hard_input_limit_units":200,
        "remaining_reducible_stage_count":0,"degraded_stage_count":0,
        "provider_call_allowed":true
    }"#;

    let decoded: ContextFinalGuardEvaluatedPayload = serde_json::from_str(legacy)?;
    assert_eq!(decoded.state, "safe");
    assert_eq!(decoded.reason, "within_hard_limit");
    assert!(decoded.provider_call_allowed);
    Ok(())
}

#[test]
fn provider_usage_legacy_json_defaults_calibration_fields() -> anyhow::Result<()> {
    let payload: ProviderUsageRecordedPayload = serde_json::from_str(
        r#"{"task_id":"task-1","provider":"p","model":"m","input_tokens":10,"output_tokens":2,"total_tokens":12}"#,
    )?;

    assert_eq!(payload.invocation_id, None);
    assert_eq!(payload.estimator_revision, None);
    assert_eq!(payload.estimated_input_units, None);
    assert_eq!(payload.observed_ratio_millis, None);
    assert_eq!(payload.calibration_state, None);
    Ok(())
}

#[test]
fn provider_usage_calibration_fields_round_trip() -> anyhow::Result<()> {
    let payload = ProviderUsageRecordedPayload {
        task_id: "task-1".to_owned(),
        provider: "p".to_owned(),
        model: "m".to_owned(),
        policy_digest: None,
        section_schema_revision: None,
        input_tokens: Some(512),
        output_tokens: Some(8),
        total_tokens: Some(520),
        invocation_id: Some("call-1".to_owned()),
        estimator_revision: Some(1),
        estimated_input_units: Some(480),
        observed_ratio_millis: Some(1_067),
        calibration_state: Some("valid_same_invocation".to_owned()),
        calibration_observation_id: None,
    };

    let decoded: ProviderUsageRecordedPayload =
        serde_json::from_str(&serde_json::to_string(&payload)?)?;
    assert_eq!(decoded, payload);
    Ok(())
}

#[test]
fn calibration_observation_degraded_payload_is_sanitized_and_round_trips() -> anyhow::Result<()> {
    assert_eq!(
        RuntimeEventKind::CalibrationObservationDegraded.as_str(),
        "CalibrationObservationDegraded"
    );
    let payload = CalibrationObservationDegradedPayload {
        task_id: "task-1".to_owned(),
        observation_id: "digest-1".to_owned(),
        provider: "provider-a".to_owned(),
        model: "model-a".to_owned(),
        estimator_revision: 1,
        reason: "calibration.store_unavailable".to_owned(),
    };
    let json = serde_json::to_string(&payload)?;
    assert_eq!(
        serde_json::from_str::<CalibrationObservationDegradedPayload>(&json)?,
        payload
    );
    assert!(!json.contains("prompt"));
    assert!(!json.contains("secret"));
    Ok(())
}

#[test]
fn session_skill_metrics_events_are_bounded_and_backward_compatible() -> anyhow::Result<()> {
    assert_eq!(
        RuntimeEventKind::SkillPromptIndexMeasured.as_str(),
        "SkillPromptIndexMeasured"
    );
    assert_eq!(
        RuntimeEventKind::SessionSkillStateRestored.as_str(),
        "SessionSkillStateRestored"
    );

    let prompt = SkillPromptIndexMeasuredPayload::new("session-1", 16, 1024, 123)?;
    let restored = SessionSkillStateRestoredPayload::new("session-1", 2, 7, 123)?;
    assert_eq!(
        serde_json::from_str::<SkillPromptIndexMeasuredPayload>(&serde_json::to_string(&prompt)?)?,
        prompt
    );
    assert_eq!(
        serde_json::from_str::<SessionSkillStateRestoredPayload>(&serde_json::to_string(
            &restored
        )?)?,
        restored
    );
    assert!(SkillPromptIndexMeasuredPayload::new("session-1", 17, 1024, 123).is_err());
    assert!(SkillPromptIndexMeasuredPayload::new("session-1", 1, 16 * 1024 + 1, 123).is_err());
    assert!(SessionSkillStateRestoredPayload::new("session-1", 17, 1, 123).is_err());

    let legacy: zen_agent_domain::SkillDiscoveryEventPayload = serde_json::from_str(
        r#"{"session_id":"session-1","stable_skill_name":null,"reason_codes":["skill.discovery.viewed"],"candidate_count":1,"returned_count":1,"occurred_at_unix_secs":123}"#,
    )?;
    assert_eq!(legacy.preview_output_bytes, 0);
    Ok(())
}

#[test]
fn v0_15_2_m1_approval_events_roundtrip_identity_state_and_deadline() -> anyhow::Result<()> {
    let required = ApprovalRequiredPayload {
        approval_request_id: "approval-1".to_owned(),
        task_id: "task-1".to_owned(),
        session_id: "session-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        tool_call_id: "tool-1".to_owned(),
        approval_state: "PENDING".to_owned(),
        expires_at: Some("2026-07-19T12:05:00Z".to_owned()),
        requested_action: "native.shell.run".to_owned(),
        reason: "approval required".to_owned(),
        command: Some("cargo test -q".to_owned()),
        path: None,
        workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
        estimated_tool_units: 1,
        risk_reason: "shell".to_owned(),
        pattern_key: String::new(),
        operator_explanation: "Review the command.".to_owned(),
        cwd_relative: None,
        timeout_secs: None,
        classification: None,
        execpolicy_family: None,
        execpolicy_digest: None,
    };
    let resolved = ApprovalResolvedPayload {
        approval_request_id: required.approval_request_id.clone(),
        task_id: required.task_id.clone(),
        session_id: required.session_id.clone(),
        turn_id: required.turn_id.clone(),
        tool_call_id: required.tool_call_id.clone(),
        approval_state: "DENIED".to_owned(),
        expires_at: required.expires_at.clone(),
        decision: "DENIED".to_owned(),
        note: "operator rejected".to_owned(),
        effective_scope: None,
    };

    let required: ApprovalRequiredPayload =
        serde_json::from_str(&serde_json::to_string(&required)?)?;
    let resolved: ApprovalResolvedPayload =
        serde_json::from_str(&serde_json::to_string(&resolved)?)?;
    assert_eq!(required.session_id, "session-1");
    assert_eq!(required.approval_state, "PENDING");
    assert_eq!(required.expires_at.as_deref(), Some("2026-07-19T12:05:00Z"));
    assert_eq!(resolved.session_id, "session-1");
    assert_eq!(resolved.approval_state, "DENIED");
    Ok(())
}

#[test]
fn v0_15_2_m1_historical_approval_events_default_new_fields() -> anyhow::Result<()> {
    let required: ApprovalRequiredPayload = serde_json::from_str(
        r#"{"approval_request_id":"approval-1","task_id":"task-1","requested_action":"legacy","reason":"legacy","command":null,"path":null,"workspace_root":null,"sandbox_profile_name":"","estimated_tool_units":0,"risk_reason":"","pattern_key":"","operator_explanation":""}"#,
    )?;
    let resolved: ApprovalResolvedPayload = serde_json::from_str(
        r#"{"approval_request_id":"approval-1","task_id":"task-1","decision":"DENIED","note":"legacy"}"#,
    )?;
    assert_eq!(required.session_id, "");
    assert_eq!(required.approval_state, "");
    assert_eq!(required.expires_at, None);
    assert_eq!(required.cwd_relative, None);
    assert_eq!(required.timeout_secs, None);
    assert_eq!(required.classification, None);
    assert_eq!(required.execpolicy_family, None);
    assert_eq!(required.execpolicy_digest, None);
    assert_eq!(resolved.session_id, "");
    assert_eq!(resolved.approval_state, "");
    assert_eq!(resolved.expires_at, None);
    Ok(())
}

#[test]
fn approval_required_payload_display_context_fields_roundtrip_and_are_optional(
) -> anyhow::Result<()> {
    let payload = ApprovalRequiredPayload {
        approval_request_id: "approval-1".to_owned(),
        task_id: "task-1".to_owned(),
        session_id: "session-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        tool_call_id: "tool-1".to_owned(),
        approval_state: "PENDING".to_owned(),
        expires_at: None,
        requested_action: "native.shell.run".to_owned(),
        reason: "sandbox.opaque_shell".to_owned(),
        command: Some("echo hello".to_owned()),
        path: None,
        workspace_root: None,
        sandbox_profile_name: "windows_native".to_owned(),
        estimated_tool_units: 0,
        risk_reason: "sandbox.opaque_shell".to_owned(),
        pattern_key: String::new(),
        operator_explanation: "native.shell.run".to_owned(),
        cwd_relative: Some("crates/app".to_owned()),
        timeout_secs: Some(300),
        classification: Some("read".to_owned()),
        execpolicy_family: Some("git_read".to_owned()),
        execpolicy_digest: Some("sha256:execpolicy".to_owned()),
    };
    let encoded = serde_json::to_string(&payload)?;
    let decoded: ApprovalRequiredPayload = serde_json::from_str(&encoded)?;
    assert_eq!(decoded.cwd_relative.as_deref(), Some("crates/app"));
    assert_eq!(decoded.timeout_secs, Some(300));
    assert_eq!(decoded.classification.as_deref(), Some("read"));
    assert_eq!(decoded.execpolicy_family.as_deref(), Some("git_read"));
    assert_eq!(
        decoded.execpolicy_digest.as_deref(),
        Some("sha256:execpolicy")
    );

    let mut omitted = payload;
    omitted.cwd_relative = None;
    omitted.timeout_secs = None;
    omitted.classification = None;
    omitted.execpolicy_family = None;
    omitted.execpolicy_digest = None;
    let encoded = serde_json::to_string(&omitted)?;
    for key in [
        "cwd_relative",
        "timeout_secs",
        "classification",
        "execpolicy_family",
        "execpolicy_digest",
    ] {
        assert!(!encoded.contains(key), "{key} must be omitted: {encoded}");
    }
    Ok(())
}

#[test]
fn v0_15_2_m1_turn_cancelled_payload_is_typed_and_terminal() -> anyhow::Result<()> {
    assert_eq!(RuntimeEventKind::TurnCancelled.as_str(), "TurnCancelled");
    let payload = TurnCancelledPayload {
        session_id: "session-1".to_owned(),
        task_id: "task-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        cancel_request_id: "cancel-1".to_owned(),
        reason: "client requested cancellation".to_owned(),
        quiesced_at: "2026-07-19T12:00:00Z".to_owned(),
        last_tool_call_id: Some("tool-1".to_owned()),
        terminal_outcome: "CANCELLED".to_owned(),
    };
    let decoded: TurnCancelledPayload = serde_json::from_str(&serde_json::to_string(&payload)?)?;
    assert_eq!(decoded, payload);
    assert_eq!(decoded.terminal_outcome, "CANCELLED");
    Ok(())
}

fn assert_runtime_event_domain_smoke() {
    assert_eq!(
        RuntimeEventKind::SessionInterrupted.as_str(),
        "SessionInterrupted"
    );
    assert_eq!(RuntimeEventKind::SessionResumed.as_str(), "SessionResumed");
    assert_eq!(
        RuntimeEventKind::ModelCallStarted.as_str(),
        "ModelCallStarted"
    );
    assert_eq!(
        RuntimeEventKind::ModelCallCompleted.as_str(),
        "ModelCallCompleted"
    );
    assert_eq!(RuntimeEventKind::AssistantDelta.as_str(), "AssistantDelta");
    assert_eq!(
        RuntimeEventKind::TaskStateChanged.as_str(),
        "TaskStateChanged"
    );
    assert_eq!(
        RuntimeEventKind::ContextSignalEmitted.as_str(),
        "ContextSignalEmitted"
    );

    let interrupted = SessionInterruptedPayload {
        reason: "operator request".to_owned(),
    };
    let resumed = SessionResumedPayload {
        resumed_from: "INTERRUPTED".to_owned(),
    };
    let delta = AssistantDeltaPayload {
        task_id: "task-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        delta_text: "hello".to_owned(),
        delta_index: 0,
        is_final_delta: false,
    };
    let model_started = ModelCallStartedPayload {
        task_id: "task-1".to_owned(),
        provider: "stub".to_owned(),
        model: "stub".to_owned(),
        model_call_id: String::new(),
        attempt_id: String::new(),
        attempt_no: 0,
        provider_generation: 0,
        is_fallback: false,
        streaming_state: String::new(),
        streaming_unsupported_reason: None,
        tool_calls_state: String::new(),
        tool_calls_unsupported_reason: None,
        max_context_units: None,
        global_planner_shadow_state: String::new(),
        global_planner_shadow_reason: None,
        global_planner_candidate_count: 0,
        global_planner_decision_count: 0,
        global_planner_estimated_input_units: None,
        global_planner_rendered_input_units: None,
        global_planner_estimate_drift_units: None,
        global_planner_requires_reduction: false,
        context_request_source: String::new(),
        context_policy_source: String::new(),
        context_policy_normalization_reason: None,
        global_planner_selected_candidate_count: 0,
        global_planner_dropped_candidate_count: 0,
        global_planner_planning_latency_micros: None,
        calibration_configured_mode: None,
        calibration_production_path: None,
        calibration_reason: None,
        calibration_canary_bucket: None,
        calibration_raw_estimated_input_units: None,
        calibration_effective_estimated_input_units: None,
        context_control_evidence_v2: None,
        context_evidence_projection_degraded_reason: None,
    };
    let model_completed = ModelCallCompletedPayload {
        task_id: "task-1".to_owned(),
        outcome: "SUCCEEDED".to_owned(),
        output_text_len: 5,
        tool_input_digests: Vec::new(),
    };
    let task_changed = TaskStateChangedPayload {
        task_id: "task-1".to_owned(),
        from_state: "RUNNING".to_owned(),
        to_state: "COMPLETED".to_owned(),
        reason: "assistant turn completed".to_owned(),
    };
    let context = ContextSignalEmittedPayload {
        task_id: "task-1".to_owned(),
        pressure_state: "OK".to_owned(),
        used_context_units: 0,
        current_estimated_input_units: 0,
        estimator_revision: 1,
        budget_envelope: None,
        max_context_units: 0,
        note: "context accounting not yet enabled".to_owned(),
        pressure_source: "heuristic_estimate".to_owned(),
        pressure_source_legacy_alias: Some("heuristic".to_owned()),
        calibration_source: "none".to_owned(),
        degraded_reason: None,
        context_policy_source: "release_default".to_owned(),
        provider_window_clamped: false,
        unsafe_provider_window_override: false,
        memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
        memory_recall_adapter_path: None,
        memory_recall_candidate_count: None,
        memory_recall_scored_count: None,
        memory_recall_post_min_score_count: None,
        memory_recall_selected_count: None,
        memory_recall_zero_match_bucket: None,
        memory_recall_degraded_reason: None,
        memory_recall_top_result_breakdown: None,
        memory_recall_vector_readiness_state: None,
        memory_recall_vector_policy_state: None,
        memory_recall_vector_degraded_reason: None,
        memory_recall_vector_candidate_count: None,
        memory_recall_hybrid_selected_count: None,
        memory_recall_index_state: None,
        tool_rule_projection_state: String::new(),
        tool_rule_projection_count: 0,
        tool_rule_projection_rendered_chars: 0,
        tool_rule_projection_truncated: false,
        tool_rule_projection_note: String::new(),
        pressure_controller_decision: "normal".to_owned(),
        deterministic_compaction_attempted: false,
        reduction_outcome: "noop".to_owned(),
        reduction_stage: "shadow".to_owned(),
        reduction_bytes_freed: 0,
        reduction_invocation: "submit_prompt".to_owned(),
        effective_units_before: None,
        effective_units_after: None,
        reduction_apply_mode: "no_apply".to_owned(),
        reduction_apply_degraded_reason: None,
        reduction_applied_stages: Vec::new(),
        reduction_skipped_stages: Vec::new(),
        reduction_degraded_reasons: Vec::new(),
        reduction_stage_remeasure_count: 0,
        reduction_final_estimated_input_units: None,
        context_control_evidence_v2: None,
        context_evidence_projection_degraded_reason: None,
    };
    let tool_requested = ToolCallRequestedPayload {
        provider_tool_call_id: None,
        tool_call_id: "call-1".to_owned(),
        task_id: "task-1".to_owned(),
        turn_id: String::new(),
        tool_name: "native.echo".to_owned(),
    };
    let tool_started = ToolCallStartedPayload {
        tool_call_id: "call-1".to_owned(),
        task_id: "task-1".to_owned(),
        turn_id: String::new(),
        tool_name: "native.echo".to_owned(),
    };
    let tool_completed = ToolCallCompletedPayload {
        tool_call_id: "call-1".to_owned(),
        task_id: "task-1".to_owned(),
        turn_id: String::new(),
        tool_name: "native.echo".to_owned(),
        outcome: "SUCCEEDED".to_owned(),
        output_json: "{\"text\":\"hello\"}".to_owned(),
        output_projection_json: None,
    };
    let approval_resolved = ApprovalResolvedPayload {
        approval_request_id: "approval-1".to_owned(),
        task_id: "task-1".to_owned(),
        session_id: "session-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        tool_call_id: "tool-1".to_owned(),
        approval_state: "APPROVED".to_owned(),
        expires_at: None,
        decision: "APPROVED".to_owned(),
        note: "ok".to_owned(),
        effective_scope: None,
    };

    assert_eq!(interrupted.reason, "operator request");
    assert_eq!(resumed.resumed_from, "INTERRUPTED");
    assert_eq!(delta.delta_text, "hello");
    assert_eq!(model_started.provider, "stub");
    assert_eq!(model_completed.output_text_len, 5);
    assert_eq!(task_changed.to_state, "COMPLETED");
    assert_eq!(context.pressure_state, "OK");
    assert_eq!(tool_requested.tool_name, "native.echo");
    assert_eq!(tool_started.task_id, "task-1");
    assert_eq!(tool_completed.tool_name, "native.echo");
    assert_eq!(approval_resolved.task_id, "task-1");
}

#[test]
fn runtime_event_domain_smoke() {
    assert_runtime_event_domain_smoke();
}

#[test]
fn skill_context_skipped_payload_carries_bounded_reason() -> anyhow::Result<()> {
    let payload = SkillContextSkippedPayload {
        task_id: "task-1".to_owned(),
        skill_name: "skill.requires-missing-toolset".to_owned(),
        skill_version_id: None,
        source: Some("filesystem".to_owned()),
        reason_code: "missing_required_toolset".to_owned(),
        reason: "missing required toolsets: browser".to_owned(),
    };

    assert_eq!(
        RuntimeEventKind::SkillContextSkipped.as_str(),
        "SkillContextSkipped"
    );
    let encoded = serde_json::to_string(&payload)?;
    assert!(encoded.contains("\"reason_code\":\"missing_required_toolset\""));
    assert!(!encoded.contains("SECRET_VALUE"));

    let decoded: SkillContextSkippedPayload = serde_json::from_str(&encoded)?;
    assert_eq!(decoded.reason_code, "missing_required_toolset");
    assert_eq!(decoded.source.as_deref(), Some("filesystem"));
    assert!(!decoded.reason.contains("SECRET_VALUE"));
    Ok(())
}

#[test]
fn model_call_started_payload_carries_provider_metadata_snapshot() -> anyhow::Result<()> {
    let payload = ModelCallStartedPayload {
        task_id: "task-1".to_owned(),
        provider: "stub".to_owned(),
        model: "stub-alt".to_owned(),
        model_call_id: "call-1".to_owned(),
        attempt_id: "call-1:attempt:1:generation:0".to_owned(),
        attempt_no: 1,
        provider_generation: 0,
        is_fallback: false,
        streaming_state: "supported".to_owned(),
        streaming_unsupported_reason: None,
        tool_calls_state: "unsupported".to_owned(),
        tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
        max_context_units: Some(4_000),
        global_planner_shadow_state: "planned_match".to_owned(),
        global_planner_shadow_reason: Some("required_candidate".to_owned()),
        global_planner_candidate_count: 3,
        global_planner_decision_count: 3,
        global_planner_estimated_input_units: Some(100),
        global_planner_rendered_input_units: Some(101),
        global_planner_estimate_drift_units: Some(1),
        global_planner_requires_reduction: false,
        context_request_source: "planned".to_owned(),
        context_policy_source: "workspace_override".to_owned(),
        context_policy_normalization_reason: None,
        global_planner_selected_candidate_count: 3,
        global_planner_dropped_candidate_count: 0,
        global_planner_planning_latency_micros: Some(7),
        calibration_configured_mode: Some("canary".to_owned()),
        calibration_production_path: Some("calibrated".to_owned()),
        calibration_reason: Some("canary_selected".to_owned()),
        calibration_canary_bucket: Some(42),
        calibration_raw_estimated_input_units: Some(100),
        calibration_effective_estimated_input_units: Some(125),
        context_control_evidence_v2: None,
        context_evidence_projection_degraded_reason: None,
    };

    let encoded = serde_json::to_string(&payload)?;
    assert!(encoded.contains("\"tool_calls_state\":\"unsupported\""));
    assert!(encoded.contains("\"max_context_units\":4000"));
    assert!(encoded.contains("\"context_request_source\""));
    assert!(encoded.contains("\"context_policy_source\""));
    assert!(encoded.contains("\"global_planner_selected_candidate_count\""));
    assert!(encoded.contains("\"global_planner_dropped_candidate_count\""));
    assert!(encoded.contains("\"global_planner_planning_latency_micros\""));
    assert!(encoded.contains("\"calibration_production_path\":\"calibrated\""));

    let decoded: ModelCallStartedPayload = serde_json::from_str(&encoded)?;
    assert_eq!(decoded.model, "stub-alt");
    assert_eq!(
        decoded.tool_calls_unsupported_reason.as_deref(),
        Some("model_unsupported")
    );
    Ok(())
}

#[test]
fn calibration_rollout_fields_load_legacy_defaults() -> anyhow::Result<()> {
    let legacy = r#"{
        "task_id":"task-legacy","provider":"stub","model":"stub",
        "streaming_state":"unsupported","model_call_id":"call-legacy",
        "attempt_id":"attempt-legacy","attempt_no":1,"provider_generation":0,
        "is_fallback":false
    }"#;
    let decoded: ModelCallStartedPayload = serde_json::from_str(legacy)?;
    assert_eq!(decoded.calibration_configured_mode, None);
    assert_eq!(decoded.calibration_production_path, None);
    assert_eq!(decoded.calibration_reason, None);
    assert_eq!(decoded.calibration_canary_bucket, None);
    assert_eq!(decoded.calibration_raw_estimated_input_units, None);
    assert_eq!(decoded.calibration_effective_estimated_input_units, None);
    Ok(())
}

#[test]
fn m4_model_call_started_payload_loads_legacy_json_with_additive_defaults() -> anyhow::Result<()> {
    let legacy = r#"{
        "task_id":"task-legacy","provider":"stub","model":"stub",
        "streaming_state":"unsupported","model_call_id":"call-legacy",
        "attempt_id":"attempt-legacy","attempt_no":1,"provider_generation":0,
        "is_fallback":false,"streaming_unsupported_reason":null,
        "tool_calls_state":"supported","tool_calls_unsupported_reason":null,
        "max_context_units":8000
    }"#;

    let decoded: ModelCallStartedPayload = serde_json::from_str(legacy)?;
    assert_eq!(decoded.global_planner_shadow_state, "");
    assert_eq!(decoded.global_planner_shadow_reason, None);
    assert_eq!(decoded.global_planner_candidate_count, 0);
    assert_eq!(decoded.global_planner_decision_count, 0);
    assert_eq!(decoded.global_planner_estimated_input_units, None);
    assert_eq!(decoded.global_planner_rendered_input_units, None);
    assert_eq!(decoded.global_planner_estimate_drift_units, None);
    assert!(!decoded.global_planner_requires_reduction);
    assert_eq!(decoded.context_request_source, "");
    assert_eq!(decoded.context_policy_source, "");
    assert_eq!(decoded.context_policy_normalization_reason, None);
    assert_eq!(decoded.global_planner_selected_candidate_count, 0);
    assert_eq!(decoded.global_planner_dropped_candidate_count, 0);
    assert_eq!(decoded.calibration_configured_mode, None);
    assert_eq!(decoded.calibration_production_path, None);
    assert_eq!(decoded.global_planner_planning_latency_micros, None);
    Ok(())
}

#[test]
fn streaming_runtime_event_smoke() {
    assert_runtime_event_domain_smoke();
}

#[test]
fn context_pressure_payload_carries_non_placeholder_accounting() {
    let payload = ContextSignalEmittedPayload {
        task_id: "task-1".to_owned(),
        pressure_state: "WARN".to_owned(),
        used_context_units: 90,
        current_estimated_input_units: 90,
        estimator_revision: 1,
        budget_envelope: None,
        max_context_units: 100,
        note: "context pressure WARN: 90/100 units; memory=2 projection=persisted replay_events=4"
            .to_owned(),
        pressure_source: "provider_metadata_estimate".to_owned(),
        pressure_source_legacy_alias: Some("estimate_provider_metadata".to_owned()),
        calibration_source: "none".to_owned(),
        degraded_reason: None,
        context_policy_source: "provider_metadata".to_owned(),
        provider_window_clamped: false,
        unsafe_provider_window_override: false,
        memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
        memory_recall_adapter_path: None,
        memory_recall_candidate_count: None,
        memory_recall_scored_count: None,
        memory_recall_post_min_score_count: None,
        memory_recall_selected_count: None,
        memory_recall_zero_match_bucket: None,
        memory_recall_degraded_reason: None,
        memory_recall_top_result_breakdown: None,
        memory_recall_vector_readiness_state: None,
        memory_recall_vector_policy_state: None,
        memory_recall_vector_degraded_reason: None,
        memory_recall_vector_candidate_count: None,
        memory_recall_hybrid_selected_count: None,
        memory_recall_index_state: None,
        tool_rule_projection_state: String::new(),
        tool_rule_projection_count: 0,
        tool_rule_projection_rendered_chars: 0,
        tool_rule_projection_truncated: false,
        tool_rule_projection_note: String::new(),
        pressure_controller_decision: "warn".to_owned(),
        deterministic_compaction_attempted: false,
        reduction_outcome: "noop".to_owned(),
        reduction_stage: "shadow".to_owned(),
        reduction_bytes_freed: 0,
        reduction_invocation: "submit_prompt".to_owned(),
        effective_units_before: None,
        effective_units_after: None,
        reduction_apply_mode: "no_apply".to_owned(),
        reduction_apply_degraded_reason: None,
        reduction_applied_stages: Vec::new(),
        reduction_skipped_stages: Vec::new(),
        reduction_degraded_reasons: Vec::new(),
        reduction_stage_remeasure_count: 0,
        reduction_final_estimated_input_units: None,
        context_control_evidence_v2: None,
        context_evidence_projection_degraded_reason: None,
    };

    assert_eq!(payload.pressure_state, "WARN");
    assert_eq!(payload.used_context_units, 90);
    assert_eq!(payload.max_context_units, 100);
    assert!(payload.note.contains("projection=persisted"));
}

#[test]
fn context_signal_payload_carries_safe_hybrid_recall_diagnostics() -> anyhow::Result<()> {
    let payload = ContextSignalEmittedPayload {
        task_id: "task-1".to_owned(),
        pressure_state: "OK".to_owned(),
        used_context_units: 20,
        current_estimated_input_units: 20,
        estimator_revision: 1,
        budget_envelope: None,
        max_context_units: 100,
        note: "context pressure OK: 20/100 units; memory=1".to_owned(),
        pressure_source: "heuristic_estimate".to_owned(),
        pressure_source_legacy_alias: Some("heuristic".to_owned()),
        calibration_source: "none".to_owned(),
        degraded_reason: None,
        context_policy_source: "release_default".to_owned(),
        provider_window_clamped: false,
        unsafe_provider_window_override: false,
        memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
        memory_recall_adapter_path: Some("hybrid_vector_fts".to_owned()),
        memory_recall_candidate_count: Some(4),
        memory_recall_scored_count: Some(4),
        memory_recall_post_min_score_count: Some(3),
        memory_recall_selected_count: Some(2),
        memory_recall_zero_match_bucket: None,
        memory_recall_degraded_reason: None,
        memory_recall_top_result_breakdown: Some(
            "score=91 lexical=40 vector=51 normalized=91".to_owned(),
        ),
        memory_recall_vector_readiness_state: Some("candidate_ready".to_owned()),
        memory_recall_vector_policy_state: Some("enabled".to_owned()),
        memory_recall_vector_degraded_reason: None,
        memory_recall_vector_candidate_count: Some(2),
        memory_recall_hybrid_selected_count: Some(2),
        memory_recall_index_state: Some("ready".to_owned()),
        tool_rule_projection_state: String::new(),
        tool_rule_projection_count: 0,
        tool_rule_projection_rendered_chars: 0,
        tool_rule_projection_truncated: false,
        tool_rule_projection_note: String::new(),
        pressure_controller_decision: "normal".to_owned(),
        deterministic_compaction_attempted: false,
        reduction_outcome: "noop".to_owned(),
        reduction_stage: "shadow".to_owned(),
        reduction_bytes_freed: 0,
        reduction_invocation: "submit_prompt".to_owned(),
        effective_units_before: None,
        effective_units_after: None,
        reduction_apply_mode: "no_apply".to_owned(),
        reduction_apply_degraded_reason: None,
        reduction_applied_stages: Vec::new(),
        reduction_skipped_stages: Vec::new(),
        reduction_degraded_reasons: Vec::new(),
        reduction_stage_remeasure_count: 0,
        reduction_final_estimated_input_units: None,
        context_control_evidence_v2: None,
        context_evidence_projection_degraded_reason: None,
    };

    let encoded = serde_json::to_string(&payload)?;
    assert!(encoded.contains("\"memory_recall_vector_readiness_state\":\"candidate_ready\""));
    assert!(encoded.contains("\"memory_recall_vector_policy_state\":\"enabled\""));
    assert!(encoded.contains("\"memory_recall_index_state\":\"ready\""));
    assert!(!encoded.contains("raw prompt text"));
    assert!(!encoded.contains("query_vector"));

    let decoded: ContextSignalEmittedPayload = serde_json::from_str(&encoded)?;
    assert_eq!(
        decoded.memory_recall_vector_candidate_count,
        payload.memory_recall_vector_candidate_count
    );
    assert_eq!(
        decoded.memory_recall_hybrid_selected_count,
        payload.memory_recall_hybrid_selected_count
    );
    Ok(())
}

#[test]
fn context_signal_legacy_json_defaults_m3_pipeline_fields() -> anyhow::Result<()> {
    let payload: ContextSignalEmittedPayload = serde_json::from_str(
        r#"{"task_id":"task-1","pressure_state":"OK","used_context_units":10,"max_context_units":8000,"note":"ok"}"#,
    )?;

    assert_eq!(payload.pressure_source, "");
    assert_eq!(payload.pressure_source_legacy_alias, None);
    assert_eq!(payload.calibration_source, "");
    assert_eq!(payload.degraded_reason, None);
    assert!(payload.reduction_applied_stages.is_empty());
    assert!(payload.reduction_skipped_stages.is_empty());
    assert!(payload.reduction_degraded_reasons.is_empty());
    assert_eq!(payload.reduction_stage_remeasure_count, 0);
    assert_eq!(payload.reduction_final_estimated_input_units, None);
    Ok(())
}

#[test]
fn provider_error_event_payload_classifies_operator_visible_error() {
    let payload = ProviderErrorClassifiedPayload {
        task_id: "task-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        provider: "openai-compatible".to_owned(),
        model: "qwen2.5-coder".to_owned(),
        category: "auth_missing".to_owned(),
        message: "missing api key env value for OPENAI_API_KEY".to_owned(),
        operator_note: "Set the configured api_key_env before starting the service.".to_owned(),
        attempt_id: String::new(),
        retryable: false,
        fallback_allowed: false,
        visible_output_committed: false,
        recovery_disposition: "fail".to_owned(),
    };

    assert_eq!(
        RuntimeEventKind::ProviderErrorClassified.as_str(),
        "ProviderErrorClassified"
    );
    assert_eq!(payload.category, "auth_missing");
    assert!(payload.message.contains("OPENAI_API_KEY"));
}

#[test]
fn normalized_provider_error_roundtrips_with_operator_note() -> anyhow::Result<()> {
    let error = NormalizedProviderError::timeout("provider request timed out");
    assert_eq!(error.category, "timeout");
    assert_eq!(error.message, "provider request timed out");
    assert!(error.operator_note.contains("timeout_secs"));

    let payload = ProviderErrorClassifiedPayload {
        task_id: "task-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        provider: "openai-compatible".to_owned(),
        model: "qwen2.5-coder".to_owned(),
        category: error.category.clone(),
        message: error.message.clone(),
        operator_note: error.operator_note.clone(),
        attempt_id: String::new(),
        retryable: true,
        fallback_allowed: false,
        visible_output_committed: false,
        recovery_disposition: "retry_same_provider".to_owned(),
    };
    let encoded = serde_json::to_string(&payload)?;
    assert!(encoded.contains("\"operator_note\""));

    let decoded: ProviderErrorClassifiedPayload = serde_json::from_str(&encoded)?;
    assert!(decoded.operator_note.contains("timeout_secs"));
    Ok(())
}

#[test]
fn approval_required_event_carries_safety_context() {
    let payload = ApprovalRequiredPayload {
        approval_request_id: "approval-1".to_owned(),
        task_id: "task-1".to_owned(),
        session_id: "session-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        tool_call_id: "tool-1".to_owned(),
        approval_state: "PENDING".to_owned(),
        expires_at: None,
        requested_action: "native.shell.run".to_owned(),
        reason: "workspace shell command".to_owned(),
        command: Some("cargo test -q".to_owned()),
        path: None,
        workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
        estimated_tool_units: 3,
        risk_reason: "shell command can read workspace state".to_owned(),
        pattern_key:
            "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q"
                .to_owned(),
        operator_explanation: "Runs a shell command inside the configured workspace.".to_owned(),
        cwd_relative: None,
        timeout_secs: None,
        classification: None,
        execpolicy_family: None,
        execpolicy_digest: None,
    };

    assert_eq!(payload.command.as_deref(), Some("cargo test -q"));
    assert_eq!(payload.estimated_tool_units, 3);
}

#[test]
fn approval_remembered_decision_runtime_events_have_operator_visible_payloads() {
    assert_eq!(
        RuntimeEventKind::ApprovalRememberedDecisionApplied.as_str(),
        "ApprovalRememberedDecisionApplied"
    );
    assert_eq!(
        RuntimeEventKind::ApprovalRememberedDecisionRejected.as_str(),
        "ApprovalRememberedDecisionRejected"
    );

    let applied = ApprovalRememberedDecisionAppliedPayload {
        task_id: "task-1".to_owned(),
        pattern_key:
            "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:echo hello|path:"
                .to_owned(),
        reason: "reused exact remembered approval".to_owned(),
    };
    let rejected = ApprovalRememberedDecisionRejectedPayload {
        task_id: "task-1".to_owned(),
        pattern_key:
            "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:echo hello|path:"
                .to_owned(),
        reason: "collision".to_owned(),
    };

    assert!(applied.pattern_key.contains("native.shell.run"));
    assert_eq!(rejected.reason, "collision");
}

#[test]
fn historical_interactive_events_default_missing_turn_correlation() -> anyhow::Result<()> {
    let prompt: UserPromptSubmittedPayload = serde_json::from_str(r#"{"prompt_text":"legacy"}"#)?;
    let delta: AssistantDeltaPayload = serde_json::from_str(
        r#"{"task_id":"task-1","delta_text":"old","delta_index":0,"is_final_delta":false}"#,
    )?;
    let completed: AssistantTurnCompletedPayload =
        serde_json::from_str(r#"{"assistant_text":"old"}"#)?;
    let required: ApprovalRequiredPayload = serde_json::from_str(
        r#"{"approval_request_id":"approval-1","task_id":"task-1","requested_action":"legacy","reason":"legacy","command":null,"path":null,"workspace_root":null,"sandbox_profile_name":"","estimated_tool_units":0,"risk_reason":"","pattern_key":"","operator_explanation":""}"#,
    )?;
    let resolved: ApprovalResolvedPayload = serde_json::from_str(
        r#"{"approval_request_id":"approval-1","task_id":"task-1","decision":"DENIED","note":"legacy"}"#,
    )?;
    let tool_requested: ToolCallRequestedPayload = serde_json::from_str(
        r#"{"tool_call_id":"call-1","task_id":"task-1","tool_name":"native.echo"}"#,
    )?;
    let tool_started: ToolCallStartedPayload = serde_json::from_str(
        r#"{"tool_call_id":"call-1","task_id":"task-1","tool_name":"native.echo"}"#,
    )?;
    let tool_completed: ToolCallCompletedPayload = serde_json::from_str(
        r#"{"tool_call_id":"call-1","task_id":"task-1","tool_name":"native.echo","outcome":"SUCCEEDED","output_json":"{}"}"#,
    )?;

    assert_eq!(prompt.turn_id, "");
    assert_eq!(delta.turn_id, "");
    assert_eq!(completed.task_id, "");
    assert_eq!(completed.turn_id, "");
    assert_eq!(required.turn_id, "");
    assert_eq!(required.tool_call_id, "");
    assert_eq!(resolved.turn_id, "");
    assert_eq!(resolved.tool_call_id, "");
    assert_eq!(tool_requested.turn_id, "");
    assert_eq!(tool_started.turn_id, "");
    assert_eq!(tool_completed.turn_id, "");
    assert_eq!(tool_completed.output_projection_json, None);
    Ok(())
}

#[test]
fn current_tool_events_roundtrip_turn_and_output_projection() -> anyhow::Result<()> {
    let requested = ToolCallRequestedPayload {
        provider_tool_call_id: None,
        tool_call_id: "call-1".to_owned(),
        task_id: "task-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        tool_name: "native.echo".to_owned(),
    };
    let started = ToolCallStartedPayload {
        tool_call_id: "call-1".to_owned(),
        task_id: "task-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        tool_name: "native.echo".to_owned(),
    };
    let completed = ToolCallCompletedPayload {
        tool_call_id: "call-1".to_owned(),
        task_id: "task-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        tool_name: "native.echo".to_owned(),
        outcome: "SUCCEEDED".to_owned(),
        output_json: r#"{"text":"raw"}"#.to_owned(),
        output_projection_json: Some(r#"{"text":"display"}"#.to_owned()),
    };

    let requested: ToolCallRequestedPayload =
        serde_json::from_str(&serde_json::to_string(&requested)?)?;
    let started: ToolCallStartedPayload = serde_json::from_str(&serde_json::to_string(&started)?)?;
    let completed: ToolCallCompletedPayload =
        serde_json::from_str(&serde_json::to_string(&completed)?)?;

    assert_eq!(requested.turn_id, "turn-1");
    assert_eq!(started.turn_id, "turn-1");
    assert_eq!(completed.turn_id, "turn-1");
    assert_eq!(
        completed.output_projection_json.as_deref(),
        Some(r#"{"text":"display"}"#)
    );
    assert_eq!(completed.output_json, r#"{"text":"raw"}"#);
    Ok(())
}

#[test]
fn current_approval_resolution_roundtrips_explicit_correlation() -> anyhow::Result<()> {
    let payload = ApprovalResolvedPayload {
        approval_request_id: "approval-1".to_owned(),
        task_id: "task-1".to_owned(),
        session_id: "session-1".to_owned(),
        turn_id: "turn-1".to_owned(),
        tool_call_id: "tool-1".to_owned(),
        approval_state: "DENIED".to_owned(),
        expires_at: Some("2026-07-19T12:01:00Z".to_owned()),
        decision: "DENIED".to_owned(),
        note: "acp_v0150_fail_closed".to_owned(),
        effective_scope: None,
    };

    let encoded = serde_json::to_string(&payload)?;
    let decoded: ApprovalResolvedPayload = serde_json::from_str(&encoded)?;
    assert_eq!(decoded.turn_id, "turn-1");
    assert_eq!(decoded.tool_call_id, "tool-1");
    Ok(())
}
