use uuid::Uuid;
use zen_agent_domain::{
    ContextBudgetPolicy, ContextBudgetPolicyOverride, ContextPolicyResolutionInput,
    ContextPolicySource, ContextPressureSource, ContextReductionPolicy,
    ProviderUsageCalibrationKey, ProviderUsageCalibrationRecord, ReductionInvocation,
    ReductionOutcome,
};

#[test]
fn default_context_budget_policy_matches_legacy_m1_constants() {
    let policy = ContextBudgetPolicy::legacy_default();

    assert_eq!(policy.max_context_units, Some(8_000));
    assert_eq!(policy.warn_context_percent, 70);
    assert_eq!(policy.critical_context_percent, 90);
    assert_eq!(policy.memory_recall_limit, 12);
    assert_eq!(policy.memory_recall_char_budget, 4_096);
    assert_eq!(policy.memory_recall_min_score, 1);
    assert_eq!(policy.tool_rule_prompt_char_cap, 768);
    assert!(policy.section_budgets.is_empty());
    assert!(!policy.hybrid_recall_enabled);
    assert!(!policy.remote_embedding_enabled);
    assert_eq!(policy.embedding_query_max_chars, 512);
    assert!(policy.require_vector_triage_evidence);
}

#[test]
fn workspace_override_is_clamped_to_provider_window_by_default() {
    let resolved = ContextBudgetPolicy::resolve(ContextPolicyResolutionInput {
        workspace_override: Some(ContextBudgetPolicyOverride {
            max_context_units: Some(32_000),
            ..ContextBudgetPolicyOverride::default()
        }),
        provider_max_context_units: Some(16_000),
        unsafe_allow_exceed_provider_window: false,
    });

    assert_eq!(resolved.policy.max_context_units, Some(16_000));
    assert_eq!(
        resolved.policy_source,
        ContextPolicySource::WorkspaceOverride
    );
    assert_eq!(resolved.provider_window_clamped, true);
    assert_eq!(resolved.unsafe_provider_window_override, false);
}

#[test]
fn workspace_override_can_lower_provider_window() {
    let resolved = ContextBudgetPolicy::resolve(ContextPolicyResolutionInput {
        workspace_override: Some(ContextBudgetPolicyOverride {
            max_context_units: Some(4_000),
            ..ContextBudgetPolicyOverride::default()
        }),
        provider_max_context_units: Some(16_000),
        unsafe_allow_exceed_provider_window: false,
    });

    assert_eq!(resolved.policy.max_context_units, Some(4_000));
    assert_eq!(resolved.provider_window_clamped, false);
}

#[test]
fn pressure_source_contract_exposes_canonical_names_and_legacy_aliases() {
    assert_eq!(
        ContextPressureSource::HeuristicEstimate.canonical_name(),
        "heuristic_estimate"
    );
    assert_eq!(
        ContextPressureSource::ProviderMetadataEstimate.canonical_name(),
        "provider_metadata_estimate"
    );
    assert_eq!(
        ContextPressureSource::ProviderUsageCalibrated.canonical_name(),
        "provider_usage_calibrated"
    );

    assert_eq!(
        ContextPressureSource::from_diagnostic_name("heuristic"),
        Some(ContextPressureSource::HeuristicEstimate)
    );
    assert_eq!(
        ContextPressureSource::from_diagnostic_name("estimate_provider_metadata"),
        Some(ContextPressureSource::ProviderMetadataEstimate)
    );
    assert_eq!(
        ContextPressureSource::from_diagnostic_name("provider_usage_calibrated"),
        Some(ContextPressureSource::ProviderUsageCalibrated)
    );
}

#[test]
fn provider_usage_calibration_record_matches_key_and_freshness() {
    let key = ProviderUsageCalibrationKey {
        workspace_id: "workspace-a".to_owned(),
        session_id: "session-a".to_owned(),
        provider: "openai".to_owned(),
        model: "gpt-test".to_owned(),
        policy_digest: "policy-1".to_owned(),
        section_schema_revision: 1,
    };
    let record = ProviderUsageCalibrationRecord {
        key: key.clone(),
        prompt_tokens: 512,
        estimated_context_units: 480,
        calibration_ratio_millis: 1_067,
        recorded_sequence_no: 42,
        created_at_unix_secs: 1_000,
    };

    assert_eq!(record.calibration_ratio_bucket(), "near_1x");
    assert!(!record.is_stale_for_projection(41));
    assert!(record.is_stale_for_projection(42));
    assert_eq!(
        record.pressure_source_for(&key, 1_030, 60),
        ContextPressureSource::ProviderUsageCalibrated
    );

    let mut other_key = key.clone();
    other_key.model = "other-model".to_owned();
    assert_ne!(record.key, other_key);
    assert!(record.is_stale(1_061, 60));
}

#[test]
fn context_reduction_policy_defaults_preserve_v0_10_0() {
    let policy = ContextReductionPolicy::default();

    assert!(policy.orchestrator_enabled);
    assert!(!policy.new_reduction_stages_enabled);
    assert_eq!(policy.tool_result_budget_bytes, 0);
    assert!(!policy.deterministic_tool_rules_enabled);
    assert!(!policy.prefer_markdown_tool_output);
    assert!(!policy.microcompact_enabled);
    assert_eq!(policy.microcompact_keep_recent, 0);
    assert!(!policy.deterministic_autocompact_enabled);
    assert_eq!(policy.autocompact_keep_recent_messages, 0);
    assert!(!policy.tool_llm_summarizer_enabled);
    assert_eq!(policy.tool_summarizer_threshold_tokens, 0);
    assert_eq!(policy.tool_summarizer_max_payload_tokens, 0);
    assert_eq!(policy.tool_summarizer_model, None);
    assert_eq!(policy.compaction_trigger_percent, 70);
    assert_eq!(policy.hard_limit_percent, 90);
    assert_eq!(policy.max_consecutive_compaction_failures, 3);

    assert_eq!(
        ReductionInvocation::SubmitPrompt.canonical_name(),
        "submit_prompt"
    );
    assert_eq!(
        ReductionInvocation::ToolLoopRecheck.canonical_name(),
        "tool_loop_recheck"
    );
    assert_eq!(ReductionOutcome::NoOp.canonical_name(), "noop");
}

#[test]
fn context_reduction_policy_default_still_preserves_v0_10_1_parity() {
    let policy = ContextReductionPolicy::default();

    assert!(policy.orchestrator_enabled);
    assert!(!policy.new_reduction_stages_enabled);
    assert_eq!(policy.tool_result_budget_bytes, 0);
    assert!(!policy.deterministic_tool_rules_enabled);
    assert!(!policy.prefer_markdown_tool_output);
    assert!(!policy.microcompact_enabled);
    assert_eq!(policy.microcompact_keep_recent, 0);
    assert!(!policy.deterministic_autocompact_enabled);
    assert_eq!(policy.autocompact_keep_recent_messages, 0);
    assert!(!policy.tool_llm_summarizer_enabled);
    assert!(!policy.transcript_llm_autocompact_enabled);
    assert_eq!(policy.compaction_trigger_percent, 70);
    assert_eq!(policy.hard_limit_percent, 90);
    assert_eq!(policy.max_consecutive_compaction_failures, 3);

    assert_eq!(
        ReductionInvocation::SubmitPrompt.canonical_name(),
        "submit_prompt"
    );
    assert_eq!(
        ReductionInvocation::ToolLoopRecheck.canonical_name(),
        "tool_loop_recheck"
    );
    assert_eq!(
        ReductionOutcome::LegacyDeterministicPreserved.canonical_name(),
        "legacy_deterministic_preserved"
    );
}

#[test]
fn message_apply_contract_default_parity_with_v0_10_2() {
    let policy = ContextReductionPolicy::default();

    assert!(policy.orchestrator_enabled);
    assert!(!policy.new_reduction_stages_enabled);
    assert!(!policy.microcompact_enabled);
    assert!(!policy.deterministic_autocompact_enabled);
    assert!(!policy.tool_llm_summarizer_enabled);
    assert!(!policy.transcript_llm_autocompact_enabled);

    let metadata = zen_agent_domain::ReductionApplyMetadata::no_apply(123);

    assert_eq!(
        metadata.apply_mode,
        zen_agent_domain::ReductionApplyMode::NoApply
    );
    assert_eq!(metadata.effective_units_before, 123);
    assert_eq!(metadata.effective_units_after, 123);
    assert_eq!(metadata.applied_source_range, None);
    assert_eq!(metadata.apply_target, None);
    assert_eq!(metadata.degraded_reason, None);
}

#[test]
fn m4_policy_defaults_keep_optional_llm_and_working_memory_off() {
    let budget = zen_agent_domain::ContextBudgetPolicy::default();
    let reduction = zen_agent_domain::ContextReductionPolicy::default();

    assert!(!reduction.tool_llm_summarizer_enabled);
    assert!(!reduction.transcript_llm_autocompact_enabled);
    assert_eq!(reduction.transcript_summarizer_threshold_tokens, 0);
    assert_eq!(reduction.transcript_summarizer_max_payload_tokens, 0);
    assert_eq!(reduction.transcript_summarizer_model, None);

    assert!(!budget.working_memory_enabled);
    assert_eq!(budget.working_memory_key_prefix, "working.user.");
    assert_eq!(budget.working_memory_limit, 0);
    assert_eq!(budget.working_memory_char_budget, 0);
}

#[test]
fn context_guard_state_transitions_disable_compaction_and_exhaust() {
    let session_id = zen_agent_domain::SessionId(Uuid::from_u128(0x101));
    let now = time::OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    let policy = zen_agent_domain::ContextReductionPolicy {
        compaction_trigger_percent: 70,
        hard_limit_percent: 90,
        max_consecutive_compaction_failures: 3,
        ..zen_agent_domain::ContextReductionPolicy::default()
    };

    let state = zen_agent_domain::ContextGuardState::new(session_id.clone(), now)
        .record_compaction_failure(&policy, 72, "provider_unavailable", now)
        .record_compaction_failure(&policy, 80, "provider_timeout", now)
        .record_compaction_failure(&policy, 91, "consecutive_failures", now);

    assert_eq!(state.session_id, session_id);
    assert!(state.compaction_disabled);
    assert_eq!(state.consecutive_compaction_failures, 3);
    assert_eq!(state.last_utilization_pct, Some(91));
    assert_eq!(
        state.last_failure_reason.as_deref(),
        Some("consecutive_failures")
    );
    assert!(state.should_abort_for_context_exhausted(&policy, 91));

    let recovered = state.record_compaction_success(65, now);
    assert!(!recovered.compaction_disabled);
    assert_eq!(recovered.consecutive_compaction_failures, 0);
    assert!(!recovered.should_abort_for_context_exhausted(&policy, 91));
}
