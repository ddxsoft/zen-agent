use uuid::Uuid;
use zen_agent_domain::{
    resolve_context_budget_envelope, utilization_percent, ContextBudgetDegradedReason,
    ContextBudgetEnvelope, ContextBudgetEnvelopeError, ContextBudgetEnvelopeInput,
    ContextBudgetPolicy, ContextBudgetPolicyOverride, ContextCandidate, ContextCandidateDecision,
    ContextCandidateId, ContextCandidateIdError, ContextDecisionKind, ContextDecisionReason,
    ContextOrigin, ContextPolicyResolutionInput, ContextPolicySource, ContextPressureSource,
    ContextReductionPolicy, ContextSectionPriority, ContextSourceKind, ContextTrimStrategy,
    FinalGuardReason, FinalGuardState, GlobalBudgetPlanInput, PlannedContextItem,
    PromptAssemblyPlan, ReductionDegradedReason, ReductionInvocation, ReductionOutcome,
    ReductionSkipReason, ReductionStageId,
};

#[test]
fn context_candidate_id_rejects_empty_or_whitespace_ids() {
    for value in ["", " ", "\t"] {
        assert_eq!(
            ContextCandidateId::new(value),
            Err(ContextCandidateIdError::Empty)
        );
    }

    let id = ContextCandidateId::new(" stable:id ").expect("nonblank ID is valid");
    assert_eq!(id.as_str(), " stable:id ");
}

#[test]
fn v0_19_release_default_enables_planner_and_pipeline_together() {
    let policy = ContextReductionPolicy::default();
    let resolved =
        ContextReductionPolicy::resolve(zen_agent_domain::ContextReductionPolicyResolutionInput {
            release_default: policy.clone(),
            workspace_override: None,
        });

    assert!(policy.global_context_planner_enabled);
    assert!(!policy.global_context_planner_shadow_enabled);
    assert!(policy.composable_reduction_pipeline_enabled);
    assert_eq!(
        resolved.context_planning_mode,
        zen_agent_domain::ContextPlanningRuntimeMode::Planned
    );
    assert_eq!(resolved.normalization_reason, None);
}

#[test]
fn reduction_stage_and_control_reasons_have_stable_canonical_names() {
    let stages = [
        (
            ReductionStageId::ToolProjectionReload,
            "tool_projection_reload",
        ),
        (ReductionStageId::Microcompact, "microcompact"),
        (
            ReductionStageId::DeterministicAutocompact,
            "deterministic_autocompact",
        ),
        (
            ReductionStageId::TranscriptLlmAutocompact,
            "transcript_llm_autocompact",
        ),
    ];
    for (value, expected) in stages {
        assert_eq!(value.canonical_name(), expected);
    }

    let skip_reasons = [
        (ReductionSkipReason::BelowSoftTrigger, "below_soft_trigger"),
        (ReductionSkipReason::DisabledByPolicy, "disabled_by_policy"),
        (
            ReductionSkipReason::ReplayRangeCovered,
            "replay_range_covered",
        ),
        (ReductionSkipReason::NoEligibleInput, "no_eligible_input"),
        (ReductionSkipReason::BreakerOpen, "breaker_open"),
    ];
    for (value, expected) in skip_reasons {
        assert_eq!(value.canonical_name(), expected);
    }

    let degraded_reasons = [
        (
            ReductionDegradedReason::StageFailedContinue,
            "stage_failed_continue",
        ),
        (
            ReductionDegradedReason::ProvisionalRequestView,
            "provisional_request_view",
        ),
        (ReductionDegradedReason::RemeasureFailed, "remeasure_failed"),
    ];
    for (value, expected) in degraded_reasons {
        assert_eq!(value.canonical_name(), expected);
    }
}

#[test]
fn final_guard_states_and_reasons_have_stable_canonical_names() {
    let states = [
        (FinalGuardState::Safe, "safe"),
        (FinalGuardState::ContinueReduction, "continue_reduction"),
        (FinalGuardState::ContextExhausted, "context_exhausted"),
    ];
    for (value, expected) in states {
        assert_eq!(value.canonical_name(), expected);
    }

    let reasons = [
        (FinalGuardReason::WithinHardLimit, "within_hard_limit"),
        (
            FinalGuardReason::ReductionStillAvailable,
            "reduction_still_available",
        ),
        (
            FinalGuardReason::FinalHardLimitExceeded,
            "final_hard_limit_exceeded",
        ),
        (FinalGuardReason::EnvelopeInvalid, "envelope_invalid"),
        (
            FinalGuardReason::PipelineIncompleteAtProviderBoundary,
            "pipeline_incomplete_at_provider_boundary",
        ),
    ];
    for (value, expected) in reasons {
        assert_eq!(value.canonical_name(), expected);
    }
}

#[test]
fn context_source_and_decision_reasons_have_stable_canonical_names() {
    let sources = [
        (ContextSourceKind::System, "system"),
        (ContextSourceKind::ToolSchema, "tool_schema"),
        (ContextSourceKind::Profile, "profile"),
        (ContextSourceKind::Skill, "skill"),
        (ContextSourceKind::Memory, "memory"),
        (ContextSourceKind::Knowledge, "knowledge"),
        (ContextSourceKind::SessionProjection, "session_projection"),
        (ContextSourceKind::Replay, "replay"),
        (ContextSourceKind::CurrentUser, "current_user"),
        (ContextSourceKind::ActiveToolChain, "active_tool_chain"),
    ];
    for (value, expected) in sources {
        assert_eq!(value.canonical_name(), expected);
    }

    let trims = [
        (
            ContextTrimStrategy::RejectIfOversized,
            "reject_if_oversized",
        ),
        (
            ContextTrimStrategy::DropUnusedToolsThenReject,
            "drop_unused_tools_then_reject",
        ),
        (ContextTrimStrategy::StructuredTrim, "structured_trim"),
        (ContextTrimStrategy::OldestFrameFirst, "oldest_frame_first"),
        (ContextTrimStrategy::TailOrItemTrim, "tail_or_item_trim"),
        (ContextTrimStrategy::LowestValueFirst, "lowest_value_first"),
    ];
    for (value, expected) in trims {
        assert_eq!(value.canonical_name(), expected);
    }

    let kinds = [
        (ContextDecisionKind::Selected, "selected"),
        (ContextDecisionKind::Trimmed, "trimmed"),
        (ContextDecisionKind::Dropped, "dropped"),
        (ContextDecisionKind::Protected, "protected"),
        (ContextDecisionKind::Rejected, "rejected"),
    ];
    for (value, expected) in kinds {
        assert_eq!(value.canonical_name(), expected);
    }

    let reasons = [
        (
            ContextDecisionReason::RequiredCandidate,
            "required_candidate",
        ),
        (ContextDecisionReason::ExplicitUnitCap, "explicit_unit_cap"),
        (ContextDecisionReason::ExplicitByteCap, "explicit_byte_cap"),
        (ContextDecisionReason::BudgetExhausted, "budget_exhausted"),
        (ContextDecisionReason::LowerPriority, "lower_priority"),
        (ContextDecisionReason::LowerRelevance, "lower_relevance"),
        (
            ContextDecisionReason::MinimumAllocationUnsatisfied,
            "minimum_allocation_unsatisfied",
        ),
        (
            ContextDecisionReason::CriticalInputExceedsBudget,
            "critical_input_exceeds_budget",
        ),
        (
            ContextDecisionReason::ProviderWindowMissingFallback,
            "provider_window_missing_fallback",
        ),
    ];
    for (value, expected) in reasons {
        assert_eq!(value.canonical_name(), expected);
    }
}

fn m2_candidate(id: &str, priority: ContextSectionPriority, required: bool) -> ContextCandidate {
    ContextCandidate {
        id: ContextCandidateId::new(id).expect("fixture ID"),
        source: ContextSourceKind::System,
        content: "fixture".to_owned(),
        estimated_units: 2,
        rendered_bytes: 7,
        priority,
        min_units: 0,
        max_units: None,
        max_rendered_bytes: None,
        required,
        freshness: None,
        relevance_millis: None,
        origin: ContextOrigin {
            source_item_id: Some(id.to_owned()),
            source_sequence_start: None,
            source_sequence_end: None,
        },
        trim_strategy: ContextTrimStrategy::RejectIfOversized,
    }
}

#[test]
fn required_and_priority_are_independent_fields() {
    let optional_critical =
        m2_candidate("optional-critical", ContextSectionPriority::Critical, false);
    let required_high = m2_candidate("required-high", ContextSectionPriority::High, true);

    assert!(!optional_critical.required);
    assert_eq!(optional_critical.priority, ContextSectionPriority::Critical);
    assert!(required_high.required);
    assert_eq!(required_high.priority, ContextSectionPriority::High);
}

#[test]
fn global_context_planner_shadow_defaults_off_and_honors_explicit_override() {
    assert!(!ContextBudgetPolicy::legacy_default().global_context_planner_shadow_enabled);

    let resolved = ContextBudgetPolicy::resolve(ContextPolicyResolutionInput {
        workspace_override: Some(ContextBudgetPolicyOverride {
            global_context_planner_shadow_enabled: Some(true),
            ..ContextBudgetPolicyOverride::default()
        }),
        provider_max_context_units: Some(8_000),
        unsafe_allow_exceed_provider_window: false,
    });
    assert!(resolved.policy.global_context_planner_shadow_enabled);
}

#[test]
fn prompt_assembly_plan_round_trips_byte_identically() {
    let sources = [
        ContextSourceKind::System,
        ContextSourceKind::ToolSchema,
        ContextSourceKind::Profile,
        ContextSourceKind::Skill,
        ContextSourceKind::Memory,
        ContextSourceKind::Knowledge,
        ContextSourceKind::SessionProjection,
        ContextSourceKind::Replay,
        ContextSourceKind::CurrentUser,
        ContextSourceKind::ActiveToolChain,
    ];
    let trims = [
        ContextTrimStrategy::RejectIfOversized,
        ContextTrimStrategy::DropUnusedToolsThenReject,
        ContextTrimStrategy::StructuredTrim,
        ContextTrimStrategy::OldestFrameFirst,
        ContextTrimStrategy::TailOrItemTrim,
        ContextTrimStrategy::LowestValueFirst,
    ];
    let mut candidates = Vec::new();
    let mut selected = Vec::new();
    for (index, source) in sources.into_iter().enumerate() {
        let id = ContextCandidateId::new(format!("candidate:{index:02}")).expect("fixture ID");
        candidates.push(ContextCandidate {
            id: id.clone(),
            source,
            content: format!("content-{index}"),
            estimated_units: 3,
            rendered_bytes: 9,
            priority: ContextSectionPriority::Medium,
            min_units: 1,
            max_units: Some(3),
            max_rendered_bytes: Some(9),
            required: index % 2 == 0,
            freshness: Some(index as i64),
            relevance_millis: Some(index as u16),
            origin: ContextOrigin {
                source_item_id: Some(format!("origin-{index}")),
                source_sequence_start: Some(index as i64),
                source_sequence_end: Some(index as i64),
            },
            trim_strategy: trims[index % trims.len()],
        });
        selected.push(PlannedContextItem {
            candidate_id: id,
            source,
            rendered_content: format!("content-{index}"),
            selected_units: 3,
            render_order: index as u16,
        });
    }
    let decision_kinds = [
        ContextDecisionKind::Selected,
        ContextDecisionKind::Trimmed,
        ContextDecisionKind::Dropped,
        ContextDecisionKind::Protected,
        ContextDecisionKind::Rejected,
    ];
    let decision_reasons = [
        ContextDecisionReason::RequiredCandidate,
        ContextDecisionReason::ExplicitUnitCap,
        ContextDecisionReason::ExplicitByteCap,
        ContextDecisionReason::BudgetExhausted,
        ContextDecisionReason::LowerPriority,
        ContextDecisionReason::LowerRelevance,
        ContextDecisionReason::MinimumAllocationUnsatisfied,
        ContextDecisionReason::CriticalInputExceedsBudget,
        ContextDecisionReason::ProviderWindowMissingFallback,
    ];
    let decisions = decision_reasons
        .into_iter()
        .enumerate()
        .map(|(index, reason)| ContextCandidateDecision {
            candidate_id: candidates[index].id.clone(),
            kind: decision_kinds[index % decision_kinds.len()],
            reason,
            before_units: 3,
            after_units: index as u32 % 3,
        })
        .collect();
    let envelope = ContextBudgetEnvelope {
        provider_window_units: 8_000,
        effective_window_units: 8_000,
        requested_output_units: 1_024,
        output_reserve_units: 1_024,
        provider_input_capacity_units: 6_976,
        tool_schema_reserve_units: 32,
        protocol_overhead_units: 128,
        safety_margin_units: 0,
        hard_input_limit_units: 6_278,
        candidate_capacity_units: 6_150,
        soft_trigger_units: 4_883,
        estimator_revision: 1,
        degraded_reason: None,
    };
    let input = GlobalBudgetPlanInput {
        envelope,
        candidates,
    };
    let plan = PromptAssemblyPlan {
        selected,
        decisions,
        estimated_input_units: 158,
        remaining_units: 6_120,
        requires_reduction: false,
    };

    let bytes = serde_json::to_vec(&(input, plan)).expect("serialize full fixture");
    let decoded: (GlobalBudgetPlanInput, PromptAssemblyPlan) =
        serde_json::from_slice(&bytes).expect("deserialize full fixture");
    assert_eq!(
        serde_json::to_vec(&decoded).expect("reserialize full fixture"),
        bytes
    );
}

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
    assert!(resolved.provider_window_clamped);
    assert!(!resolved.unsafe_provider_window_override);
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
    assert!(!resolved.provider_window_clamped);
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
fn tool_projection_reload_apply_mode_is_projection_reload_when_eligible() {
    let metadata = zen_agent_domain::ReductionApplyMetadata {
        effective_units_before: 900,
        effective_units_after: 300,
        apply_mode: zen_agent_domain::ReductionApplyMode::ProjectionReload,
        applied_source_range: None,
        apply_target: Some(zen_agent_domain::ReductionApplyTarget::ToolCallId(
            "tool-1".to_owned(),
        )),
        degraded_reason: None,
    };

    assert_eq!(
        metadata.apply_mode,
        zen_agent_domain::ReductionApplyMode::ProjectionReload
    );
    assert_eq!(
        zen_agent_domain::CONTEXT_REDUCTION_STAGE_TOOL_PROJECTION_RELOAD,
        "tool_projection_reload"
    );
    assert_eq!(metadata.effective_units_before, 900);
    assert_eq!(metadata.effective_units_after, 300);
}

#[test]
fn tool_projection_reload_degraded_reason_vocabulary_is_stable() {
    let reasons = [
        zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_PROJECTION_MISSING,
        zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_PROJECTION_STALE,
        zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_LLM_VALIDATION_FAILED,
        zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_LLM_BREAKER_OPEN,
        zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_LLM_PROVIDER_TIMEOUT,
    ];

    assert_eq!(
        reasons,
        [
            "projection_missing",
            "projection_stale",
            "llm_validation_failed",
            "llm_breaker_open",
            "llm_provider_timeout",
        ]
    );
}

#[test]
fn transcript_llm_autocompact_stage_vocabulary_is_stable() {
    assert_eq!(
        zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT,
        "transcript_llm_autocompact"
    );
    assert_eq!(
        zen_agent_domain::ReductionApplyMode::InPlaceMutate.canonical_name(),
        "in_place_mutate"
    );

    let reused_degraded_reasons = [
        zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_LLM_VALIDATION_FAILED,
        zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_LLM_BREAKER_OPEN,
        zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_LLM_PROVIDER_TIMEOUT,
    ];

    assert_eq!(
        reused_degraded_reasons,
        [
            "llm_validation_failed",
            "llm_breaker_open",
            "llm_provider_timeout",
        ]
    );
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
fn v0_19_context_reduction_policy_defaults_preserve_non_planning_parity() {
    let default_policy = zen_agent_domain::ContextReductionPolicy::default();
    let resolved = zen_agent_domain::ContextReductionPolicy::resolve(
        zen_agent_domain::ContextReductionPolicyResolutionInput {
            release_default: default_policy.clone(),
            workspace_override: None,
        },
    );

    assert_eq!(resolved.policy, default_policy);
    assert_eq!(
        resolved.policy_source,
        zen_agent_domain::ContextPolicySource::ReleaseDefault
    );
    assert!(!resolved.canary_active);
    assert!(!resolved.policy.new_reduction_stages_enabled);
    assert!(!resolved.policy.microcompact_enabled);
    assert!(!resolved.policy.deterministic_autocompact_enabled);
    assert!(!resolved.policy.tool_llm_summarizer_enabled);
    assert!(!resolved.policy.transcript_llm_autocompact_enabled);
    assert!(resolved.policy.global_context_planner_enabled);
    assert!(!resolved.policy.global_context_planner_shadow_enabled);
    assert!(resolved.policy.composable_reduction_pipeline_enabled);
    assert_eq!(
        resolved.context_planning_mode,
        zen_agent_domain::ContextPlanningRuntimeMode::Planned
    );
    assert_eq!(resolved.normalization_reason, None);
}

#[test]
fn context_planning_rollout_matrix_resolves_only_legal_modes() {
    use zen_agent_domain::{
        ContextPlanningPolicyNormalizationReason, ContextPlanningRuntimeMode,
        ContextReductionPolicyResolutionInput,
    };

    let cases = [
        (
            false,
            false,
            false,
            ContextPlanningRuntimeMode::Legacy,
            None,
        ),
        (false, true, false, ContextPlanningRuntimeMode::Shadow, None),
        (true, false, true, ContextPlanningRuntimeMode::Planned, None),
        (true, true, true, ContextPlanningRuntimeMode::Planned, None),
        (
            false,
            false,
            true,
            ContextPlanningRuntimeMode::Legacy,
            Some(ContextPlanningPolicyNormalizationReason::PipelineRequiresPlanner),
        ),
        (
            false,
            true,
            true,
            ContextPlanningRuntimeMode::Shadow,
            Some(ContextPlanningPolicyNormalizationReason::PipelineRequiresPlanner),
        ),
        (
            true,
            false,
            false,
            ContextPlanningRuntimeMode::Legacy,
            Some(ContextPlanningPolicyNormalizationReason::PlannerRequiresPipeline),
        ),
        (
            true,
            true,
            false,
            ContextPlanningRuntimeMode::Shadow,
            Some(ContextPlanningPolicyNormalizationReason::PlannerRequiresPipeline),
        ),
    ];

    for (planner, shadow, pipeline, expected_mode, expected_reason) in cases {
        let resolved = ContextReductionPolicy::resolve(ContextReductionPolicyResolutionInput {
            release_default: ContextReductionPolicy {
                global_context_planner_enabled: planner,
                global_context_planner_shadow_enabled: shadow,
                composable_reduction_pipeline_enabled: pipeline,
                ..ContextReductionPolicy::default()
            },
            workspace_override: None,
        });

        assert_eq!(resolved.context_planning_mode, expected_mode);
        assert_eq!(resolved.normalization_reason, expected_reason);
        assert!(!resolved.canary_active);
        assert_eq!(
            resolved.policy.global_context_planner_enabled,
            expected_mode == ContextPlanningRuntimeMode::Planned
        );
        assert_eq!(
            resolved.policy.composable_reduction_pipeline_enabled,
            expected_mode == ContextPlanningRuntimeMode::Planned
        );
    }
}

#[test]
fn context_planning_rollout_vocabulary_has_stable_names() {
    use zen_agent_domain::{ContextPlanningPolicyNormalizationReason, ContextPlanningRuntimeMode};

    assert_eq!(
        ContextPlanningRuntimeMode::Legacy.canonical_name(),
        "legacy"
    );
    assert_eq!(
        ContextPlanningRuntimeMode::Shadow.canonical_name(),
        "shadow"
    );
    assert_eq!(
        ContextPlanningRuntimeMode::Planned.canonical_name(),
        "planned"
    );
    assert_eq!(
        ContextPlanningPolicyNormalizationReason::PipelineRequiresPlanner.canonical_name(),
        "pipeline_requires_planner"
    );
    assert_eq!(
        ContextPlanningPolicyNormalizationReason::PlannerRequiresPipeline.canonical_name(),
        "planner_requires_pipeline"
    );
}

#[test]
fn workspace_planning_override_beats_release_defaults_without_rewriting_raw_json() {
    use zen_agent_domain::{
        ContextPlanningRolloutOverride, ContextPlanningRuntimeMode, ContextReductionPolicyOverride,
        ContextReductionPolicyResolutionInput,
    };

    let raw_json =
        r#"{"planning":{"planner_enabled":false,"shadow_enabled":false,"pipeline_enabled":false}}"#;
    let original = raw_json.to_owned();
    let workspace_override: ContextReductionPolicyOverride =
        serde_json::from_str(raw_json).expect("workspace override");
    assert_eq!(
        workspace_override.planning,
        Some(ContextPlanningRolloutOverride {
            planner_enabled: Some(false),
            shadow_enabled: Some(false),
            pipeline_enabled: Some(false),
        })
    );

    let resolved = ContextReductionPolicy::resolve(ContextReductionPolicyResolutionInput {
        release_default: ContextReductionPolicy {
            global_context_planner_enabled: true,
            global_context_planner_shadow_enabled: true,
            composable_reduction_pipeline_enabled: true,
            ..ContextReductionPolicy::default()
        },
        workspace_override: Some(workspace_override),
    });

    assert_eq!(
        resolved.context_planning_mode,
        ContextPlanningRuntimeMode::Legacy
    );
    assert_eq!(resolved.normalization_reason, None);
    assert!(!resolved.canary_active);
    assert_eq!(raw_json, original);
}

#[test]
fn workspace_planning_override_resolving_planned_is_the_only_canary() {
    use zen_agent_domain::{
        ContextPlanningRolloutOverride, ContextPlanningRuntimeMode, ContextReductionPolicyOverride,
        ContextReductionPolicyResolutionInput,
    };

    let resolved = ContextReductionPolicy::resolve(ContextReductionPolicyResolutionInput {
        release_default: ContextReductionPolicy {
            global_context_planner_enabled: false,
            global_context_planner_shadow_enabled: false,
            composable_reduction_pipeline_enabled: false,
            ..ContextReductionPolicy::default()
        },
        workspace_override: Some(ContextReductionPolicyOverride {
            planning: Some(ContextPlanningRolloutOverride {
                planner_enabled: Some(true),
                shadow_enabled: Some(false),
                pipeline_enabled: Some(true),
            }),
            ..ContextReductionPolicyOverride::default()
        }),
    });

    assert_eq!(
        resolved.context_planning_mode,
        ContextPlanningRuntimeMode::Planned
    );
    assert_eq!(resolved.normalization_reason, None);
    assert!(resolved.canary_active);
}

#[test]
fn workspace_reduction_override_enables_canary_stages_only() {
    let resolved = zen_agent_domain::ContextReductionPolicy::resolve(
        zen_agent_domain::ContextReductionPolicyResolutionInput {
            release_default: zen_agent_domain::ContextReductionPolicy::default(),
            workspace_override: Some(zen_agent_domain::ContextReductionPolicyOverride {
                new_reduction_stages_enabled: Some(true),
                microcompact_enabled: Some(true),
                deterministic_autocompact_enabled: Some(true),
                compaction_trigger_percent: Some(60),
                hard_limit_percent: Some(90),
                max_consecutive_compaction_failures: Some(3),
                ..Default::default()
            }),
        },
    );

    assert_eq!(
        resolved.policy_source,
        zen_agent_domain::ContextPolicySource::WorkspaceOverride
    );
    assert!(!resolved.canary_active);
    assert!(resolved.policy.new_reduction_stages_enabled);
    assert!(resolved.policy.microcompact_enabled);
    assert!(resolved.policy.deterministic_autocompact_enabled);
    assert_eq!(resolved.policy.compaction_trigger_percent, 60);
    assert!(!resolved.policy.tool_llm_summarizer_enabled);
    assert!(!resolved.policy.transcript_llm_autocompact_enabled);
}

#[test]
fn workspace_reduction_override_cannot_enable_llm_stages() {
    let release_default = zen_agent_domain::ContextReductionPolicy {
        tool_llm_summarizer_enabled: false,
        transcript_llm_autocompact_enabled: false,
        ..zen_agent_domain::ContextReductionPolicy::default()
    };

    let resolved = zen_agent_domain::ContextReductionPolicy::resolve(
        zen_agent_domain::ContextReductionPolicyResolutionInput {
            release_default,
            workspace_override: Some(zen_agent_domain::ContextReductionPolicyOverride {
                new_reduction_stages_enabled: Some(true),
                microcompact_enabled: Some(true),
                deterministic_autocompact_enabled: Some(false),
                compaction_trigger_percent: Some(60),
                hard_limit_percent: None,
                max_consecutive_compaction_failures: None,
                ..Default::default()
            }),
        },
    );

    assert!(!resolved.canary_active);
    assert!(!resolved.policy.tool_llm_summarizer_enabled);
    assert!(!resolved.policy.transcript_llm_autocompact_enabled);
}

#[test]
fn context_reduction_policy_override_llm_child_preserves_default_parity() {
    let default_policy = zen_agent_domain::ContextReductionPolicy::default();
    let default_override = zen_agent_domain::ContextReductionPolicyOverride::default();

    assert!(!default_policy.tool_llm_summarizer_enabled);
    assert!(!default_policy.transcript_llm_autocompact_enabled);
    assert_eq!(default_override.llm, None);

    let resolved = zen_agent_domain::ContextReductionPolicy::resolve(
        zen_agent_domain::ContextReductionPolicyResolutionInput {
            release_default: default_policy,
            workspace_override: Some(zen_agent_domain::ContextReductionPolicyOverride {
                llm: Some(zen_agent_domain::ContextReductionLlmCanaryOverride::default()),
                ..Default::default()
            }),
        },
    );

    assert!(!resolved.policy.tool_llm_summarizer_enabled);
    assert!(!resolved.policy.transcript_llm_autocompact_enabled);
}

#[test]
fn context_reduction_policy_override_llm_child_explicitly_enables_llm_flags() {
    let tool_only = zen_agent_domain::ContextReductionPolicy::resolve(
        zen_agent_domain::ContextReductionPolicyResolutionInput {
            release_default: zen_agent_domain::ContextReductionPolicy::default(),
            workspace_override: Some(zen_agent_domain::ContextReductionPolicyOverride {
                new_reduction_stages_enabled: Some(true),
                llm: Some(zen_agent_domain::ContextReductionLlmCanaryOverride {
                    tool_llm_summarizer_enabled: Some(true),
                    transcript_llm_autocompact_enabled: Some(false),
                }),
                ..Default::default()
            }),
        },
    );

    assert!(tool_only.policy.tool_llm_summarizer_enabled);
    assert!(!tool_only.policy.transcript_llm_autocompact_enabled);

    let transcript_only = zen_agent_domain::ContextReductionPolicy::resolve(
        zen_agent_domain::ContextReductionPolicyResolutionInput {
            release_default: zen_agent_domain::ContextReductionPolicy::default(),
            workspace_override: Some(zen_agent_domain::ContextReductionPolicyOverride {
                llm: Some(zen_agent_domain::ContextReductionLlmCanaryOverride {
                    tool_llm_summarizer_enabled: Some(false),
                    transcript_llm_autocompact_enabled: Some(true),
                }),
                ..Default::default()
            }),
        },
    );

    assert!(!transcript_only.policy.tool_llm_summarizer_enabled);
    assert!(transcript_only.policy.transcript_llm_autocompact_enabled);
}

#[test]
fn context_reduction_policy_deterministic_override_does_not_enable_llm_flags() {
    let resolved = zen_agent_domain::ContextReductionPolicy::resolve(
        zen_agent_domain::ContextReductionPolicyResolutionInput {
            release_default: zen_agent_domain::ContextReductionPolicy::default(),
            workspace_override: Some(zen_agent_domain::ContextReductionPolicyOverride {
                new_reduction_stages_enabled: Some(true),
                microcompact_enabled: Some(true),
                deterministic_autocompact_enabled: Some(true),
                compaction_trigger_percent: Some(60),
                hard_limit_percent: Some(90),
                max_consecutive_compaction_failures: Some(3),
                ..Default::default()
            }),
        },
    );

    assert!(!resolved.canary_active);
    assert!(resolved.policy.new_reduction_stages_enabled);
    assert!(resolved.policy.microcompact_enabled);
    assert!(resolved.policy.deterministic_autocompact_enabled);
    assert!(!resolved.policy.tool_llm_summarizer_enabled);
    assert!(!resolved.policy.transcript_llm_autocompact_enabled);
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

#[test]
fn reduction_metrics_rollup_marks_insufficient_data_below_sample_size() {
    let key = zen_agent_domain::ReductionMetricsComparabilityKey {
        workspace_id: "workspace-a".to_owned(),
        policy_digest: "sha256:policy".to_owned(),
        policy_source: zen_agent_domain::ContextPolicySource::WorkspaceOverride,
        provider: "test".to_owned(),
        model: "model-a".to_owned(),
        effective_max_context_units: 8_000,
        invocation_kind: zen_agent_domain::ReductionInvocationKind::SubmitPrompt,
        sample_schema_revision: 1,
    };
    let samples = vec![zen_agent_domain::ReductionInvocationMetricSample {
        sample_id: "sample-1".to_owned(),
        task_id: Some("task-1".to_owned()),
        session_id: "session-1".to_owned(),
        comparability_key: key.clone(),
        effective_units_before: 7_200,
        effective_units_after: 4_100,
        reduction_apply_mode: zen_agent_domain::ReductionApplyMode::InPlaceMutate,
        reduction_outcome: "applied".to_owned(),
        reduction_stage: "microcompact".to_owned(),
        context_exhausted: false,
        compaction_disabled: false,
        replay_baseline_skipped: false,
        degraded_reason: None,
        recorded_at_unix_secs: 1,
    }];

    let rollup = zen_agent_domain::ReductionMetricsRollup::from_samples(
        zen_agent_domain::ReductionMetricsWindow {
            start_unix_secs: 0,
            end_unix_secs: 60,
        },
        key,
        &samples,
    );

    assert_eq!(rollup.eligible_invocation_count, 1);
    assert!(rollup.insufficient_data);
    assert_eq!(
        rollup.insufficient_data_reason.as_deref(),
        Some("eligible_count_below_50")
    );
    assert_eq!(rollup.effective_units_ratio_p95_x100, Some(51));
}

#[test]
fn reduction_metrics_rollup_computes_p95_and_rates() {
    let key = zen_agent_domain::ReductionMetricsComparabilityKey {
        workspace_id: "workspace-a".to_owned(),
        policy_digest: "sha256:policy".to_owned(),
        policy_source: zen_agent_domain::ContextPolicySource::WorkspaceOverride,
        provider: "test".to_owned(),
        model: "model-a".to_owned(),
        effective_max_context_units: 10_000,
        invocation_kind: zen_agent_domain::ReductionInvocationKind::ToolLoopRecheck,
        sample_schema_revision: 1,
    };
    let samples = (0..50)
        .map(|index| zen_agent_domain::ReductionInvocationMetricSample {
            sample_id: format!("sample-{index}"),
            task_id: Some(format!("task-{index}")),
            session_id: format!("session-{index}"),
            comparability_key: key.clone(),
            effective_units_before: 9_000,
            effective_units_after: if index == 49 { 8_000 } else { 4_000 },
            reduction_apply_mode: if index < 45 {
                zen_agent_domain::ReductionApplyMode::InPlaceMutate
            } else {
                zen_agent_domain::ReductionApplyMode::NoApply
            },
            reduction_outcome: if index < 45 { "applied" } else { "noop" }.to_owned(),
            reduction_stage: "microcompact".to_owned(),
            context_exhausted: index == 48,
            compaction_disabled: index == 47,
            replay_baseline_skipped: index == 46,
            degraded_reason: (index == 45).then(|| "guard_disabled".to_owned()),
            recorded_at_unix_secs: index,
        })
        .collect::<Vec<_>>();

    let rollup = zen_agent_domain::ReductionMetricsRollup::from_samples(
        zen_agent_domain::ReductionMetricsWindow {
            start_unix_secs: 0,
            end_unix_secs: 60,
        },
        key,
        &samples,
    );

    assert_eq!(rollup.eligible_invocation_count, 50);
    assert_eq!(rollup.apply_success_count, 45);
    assert_eq!(rollup.noop_count, 5);
    assert_eq!(rollup.context_exhausted_count, 1);
    assert_eq!(rollup.compaction_disabled_count, 1);
    assert_eq!(rollup.replay_baseline_skip_count, 1);
    assert_eq!(rollup.degraded_reason_nonzero_count, 1);
    assert_eq!(rollup.effective_units_ratio_p95_x100, Some(40));
    assert!(!rollup.insufficient_data);
}

#[allow(clippy::too_many_arguments)]
fn canary_rollup(
    policy_digest: &str,
    policy_source: zen_agent_domain::ContextPolicySource,
    eligible_invocation_count: u64,
    pressure_p95_x100: Option<u32>,
    context_exhausted_count: u64,
    compaction_disabled_count: u64,
    replay_baseline_skip_count: u64,
    degraded_reason_nonzero_count: u64,
    insufficient_data: bool,
) -> zen_agent_domain::ReductionMetricsRollup {
    zen_agent_domain::ReductionMetricsRollup {
        window: zen_agent_domain::ReductionMetricsWindow {
            start_unix_secs: 0,
            end_unix_secs: 60,
        },
        comparability_key: zen_agent_domain::ReductionMetricsComparabilityKey {
            workspace_id: "workspace-a".to_owned(),
            policy_digest: policy_digest.to_owned(),
            policy_source,
            provider: "test".to_owned(),
            model: "model-a".to_owned(),
            effective_max_context_units: 10_000,
            invocation_kind: zen_agent_domain::ReductionInvocationKind::SubmitPrompt,
            sample_schema_revision: 1,
        },
        eligible_invocation_count,
        apply_success_count: eligible_invocation_count,
        noop_count: 0,
        context_exhausted_count,
        compaction_disabled_count,
        replay_baseline_skip_count,
        degraded_reason_nonzero_count,
        llm_attempt_count: 0,
        llm_breaker_open_count: 0,
        llm_validation_failure_count: 0,
        llm_provider_timeout_count: 0,
        effective_units_ratio_p95_x100: pressure_p95_x100,
        insufficient_data,
        insufficient_data_reason: insufficient_data.then(|| "eligible_count_below_50".to_owned()),
    }
}

#[test]
fn canary_promotion_assessment_marks_insufficient_data_below_sample_size() {
    let baseline = canary_rollup(
        "sha256:baseline",
        zen_agent_domain::ContextPolicySource::ReleaseDefault,
        49,
        Some(80),
        0,
        0,
        0,
        0,
        true,
    );
    let canary = canary_rollup(
        "sha256:canary",
        zen_agent_domain::ContextPolicySource::WorkspaceOverride,
        50,
        Some(70),
        0,
        0,
        0,
        0,
        false,
    );

    let record = zen_agent_domain::CanaryPromotionRecord::assess(
        "record-1".to_owned(),
        baseline,
        canary,
        "ops@example".to_owned(),
        None,
        zen_agent_domain::CanaryPromotionAssessmentIntent::Assess,
        1_700_000_000,
    );

    assert_eq!(
        record.slo_verdict,
        zen_agent_domain::CanarySloVerdict::InsufficientData
    );
    assert_eq!(
        record.insufficient_data_reason.as_deref(),
        Some("eligible_count_below_50")
    );
}

#[test]
fn canary_promotion_assessment_passes_when_pressure_improves_and_no_stops() {
    let baseline = canary_rollup(
        "sha256:baseline",
        zen_agent_domain::ContextPolicySource::ReleaseDefault,
        50,
        Some(80),
        1,
        1,
        1,
        0,
        false,
    );
    let canary = canary_rollup(
        "sha256:canary",
        zen_agent_domain::ContextPolicySource::WorkspaceOverride,
        50,
        Some(74),
        1,
        1,
        1,
        0,
        false,
    );

    let record = zen_agent_domain::CanaryPromotionRecord::assess(
        "record-2".to_owned(),
        baseline,
        canary,
        " ops@example ".to_owned(),
        Some(" manual canary assessment ".to_owned()),
        zen_agent_domain::CanaryPromotionAssessmentIntent::Assess,
        1_700_000_001,
    );

    assert_eq!(record.slo_verdict, zen_agent_domain::CanarySloVerdict::Pass);
    assert_eq!(record.pressure_improvement_x100, Some(6));
    assert_eq!(record.rollback_owner, "ops@example");
    assert_eq!(
        record.operator_note.as_deref(),
        Some("manual canary assessment")
    );
}

#[test]
fn canary_promotion_record_includes_llm_evidence_without_auto_promotion() {
    let mut baseline = canary_rollup(
        "sha256:baseline",
        zen_agent_domain::ContextPolicySource::ReleaseDefault,
        50,
        Some(80),
        0,
        0,
        0,
        0,
        false,
    );
    baseline.llm_attempt_count = 10;

    let mut canary = canary_rollup(
        "sha256:canary",
        zen_agent_domain::ContextPolicySource::WorkspaceOverride,
        50,
        Some(74),
        0,
        0,
        0,
        0,
        false,
    );
    canary.llm_attempt_count = 12;

    let record = zen_agent_domain::CanaryPromotionRecord::assess(
        "record-llm-pass".to_owned(),
        baseline,
        canary,
        "ops@example".to_owned(),
        Some("manual read-only LLM canary assessment".to_owned()),
        zen_agent_domain::CanaryPromotionAssessmentIntent::Assess,
        1_700_000_000,
    );

    assert_eq!(record.baseline_llm_attempt_count, 10);
    assert_eq!(record.canary_llm_attempt_count, 12);
    assert_eq!(record.baseline_llm_breaker_open_count, 0);
    assert_eq!(record.canary_llm_breaker_open_count, 0);
    assert_eq!(record.baseline_llm_validation_failure_count, 0);
    assert_eq!(record.canary_llm_validation_failure_count, 0);
    assert_eq!(record.baseline_llm_provider_timeout_count, 0);
    assert_eq!(record.canary_llm_provider_timeout_count, 0);
    assert_eq!(record.slo_verdict, zen_agent_domain::CanarySloVerdict::Pass);
    assert!(!record.degraded_reason_nonzero);

    let mut failed_canary = canary_rollup(
        "sha256:canary",
        zen_agent_domain::ContextPolicySource::WorkspaceOverride,
        50,
        Some(74),
        0,
        0,
        0,
        0,
        false,
    );
    failed_canary.llm_attempt_count = 12;
    failed_canary.llm_breaker_open_count = 1;
    failed_canary.llm_validation_failure_count = 2;
    failed_canary.llm_provider_timeout_count = 1;

    let failed_record = zen_agent_domain::CanaryPromotionRecord::assess(
        "record-llm-fail".to_owned(),
        canary_rollup(
            "sha256:baseline",
            zen_agent_domain::ContextPolicySource::ReleaseDefault,
            50,
            Some(80),
            0,
            0,
            0,
            0,
            false,
        ),
        failed_canary,
        "ops@example".to_owned(),
        None,
        zen_agent_domain::CanaryPromotionAssessmentIntent::Assess,
        1_700_000_001,
    );

    assert_eq!(failed_record.canary_llm_breaker_open_count, 1);
    assert_eq!(failed_record.canary_llm_validation_failure_count, 2);
    assert_eq!(failed_record.canary_llm_provider_timeout_count, 1);
    assert_eq!(
        failed_record.slo_verdict,
        zen_agent_domain::CanarySloVerdict::Fail
    );
    assert!(failed_record.degraded_reason_nonzero);
}

#[test]
fn canary_promotion_assessment_fails_on_degraded_reason() {
    let baseline = canary_rollup(
        "sha256:baseline",
        zen_agent_domain::ContextPolicySource::ReleaseDefault,
        50,
        Some(80),
        0,
        0,
        0,
        0,
        false,
    );
    let canary = canary_rollup(
        "sha256:canary",
        zen_agent_domain::ContextPolicySource::WorkspaceOverride,
        50,
        Some(74),
        0,
        0,
        0,
        1,
        false,
    );

    let record = zen_agent_domain::CanaryPromotionRecord::assess(
        "record-3".to_owned(),
        baseline,
        canary,
        "ops@example".to_owned(),
        None,
        zen_agent_domain::CanaryPromotionAssessmentIntent::Assess,
        1_700_000_002,
    );

    assert_eq!(record.slo_verdict, zen_agent_domain::CanarySloVerdict::Fail);
    assert!(record.degraded_reason_nonzero);
}

#[test]
fn canary_promotion_assessment_stopped_is_explicit_and_non_promoting() {
    let baseline = canary_rollup(
        "sha256:baseline",
        zen_agent_domain::ContextPolicySource::ReleaseDefault,
        50,
        Some(80),
        0,
        0,
        0,
        0,
        false,
    );
    let canary = canary_rollup(
        "sha256:canary",
        zen_agent_domain::ContextPolicySource::WorkspaceOverride,
        50,
        Some(60),
        0,
        0,
        0,
        0,
        false,
    );

    let record = zen_agent_domain::CanaryPromotionRecord::assess(
        "record-4".to_owned(),
        baseline,
        canary,
        "ops@example".to_owned(),
        Some("stop canary without promotion".to_owned()),
        zen_agent_domain::CanaryPromotionAssessmentIntent::Stopped,
        1_700_000_003,
    );

    assert_eq!(
        record.slo_verdict,
        zen_agent_domain::CanarySloVerdict::Stopped
    );
    assert_eq!(record.pressure_improvement_x100, Some(20));
}

fn envelope_input(
    provider_window_units: Option<u32>,
    policy_max_context_units: Option<u32>,
) -> ContextBudgetEnvelopeInput {
    ContextBudgetEnvelopeInput {
        provider_window_units,
        policy_max_context_units,
        requested_output_units: 1_024,
        min_output_reserve_units: 512,
        tool_schema_reserve_units: 256,
        protocol_overhead_units: 128,
        safety_margin_units: 64,
        missing_provider_safety_margin_units: 800,
        compaction_trigger_percent: 70,
        hard_limit_percent: 90,
        estimator_revision: 1,
    }
}

#[test]
fn utilization_percent_is_ceil_bounded_and_zero_limit_fails_safe() {
    assert_eq!(utilization_percent(1, 3), 34);
    assert_eq!(utilization_percent(0, 3), 0);
    assert_eq!(utilization_percent(u32::MAX, 1), 100);
    assert_eq!(utilization_percent(1, 0), 100);
}

#[test]
fn budget_envelope_clamps_policy_to_provider_and_reserves_once() {
    let envelope = resolve_context_budget_envelope(envelope_input(Some(64_000), Some(128_000)))
        .expect("ordinary policy override must clamp to provider window");
    assert_eq!(envelope.provider_window_units, 64_000);
    assert_eq!(envelope.effective_window_units, 64_000);
    assert_eq!(envelope.output_reserve_units, 1_024);
    assert_eq!(envelope.provider_input_capacity_units, 62_976);
    assert_eq!(envelope.hard_input_limit_units, 56_614);
    assert_eq!(envelope.candidate_capacity_units, 56_486);
    assert_eq!(envelope.soft_trigger_units, 44_083);
    assert_eq!(envelope.tool_schema_reserve_units, 256);
    assert_eq!(envelope.protocol_overhead_units, 128);
    assert_eq!(envelope.degraded_reason, None);
}

#[test]
fn budget_envelope_uses_conservative_missing_provider_fallback() {
    let envelope = resolve_context_budget_envelope(envelope_input(None, Some(16_000)))
        .expect("missing provider metadata uses bounded legacy fallback");
    assert_eq!(envelope.provider_window_units, 8_000);
    assert_eq!(envelope.effective_window_units, 8_000);
    assert_eq!(envelope.safety_margin_units, 800);
    assert_eq!(
        envelope.degraded_reason,
        Some(ContextBudgetDegradedReason::ProviderWindowMissingFallback)
    );
}

#[test]
fn budget_envelope_rejects_invalid_capacity_and_percent_order() {
    let mut invalid_percent = envelope_input(Some(8_000), Some(8_000));
    invalid_percent.compaction_trigger_percent = 90;
    invalid_percent.hard_limit_percent = 90;
    assert_eq!(
        resolve_context_budget_envelope(invalid_percent),
        Err(ContextBudgetEnvelopeError::InvalidPercentOrder {
            compaction_trigger_percent: 90,
            hard_limit_percent: 90,
        })
    );

    let mut output_exhausted = envelope_input(Some(1_000), Some(1_000));
    output_exhausted.requested_output_units = 1_001;
    assert_eq!(
        resolve_context_budget_envelope(output_exhausted),
        Err(ContextBudgetEnvelopeError::OutputReserveExceedsWindow {
            output_reserve_units: 1_001,
            effective_window_units: 1_000,
        })
    );
}

#[test]
fn budget_envelope_properties_hold_near_u32_max() {
    let mut previous_percent = 0;
    for used_units in [0, 1, 2, 3, 1_000, u32::MAX] {
        let percent = utilization_percent(used_units, u32::MAX);
        assert!(percent >= previous_percent);
        assert!(percent <= 100);
        previous_percent = percent;
    }

    for safety_margin_units in [0, 1, 10_000, 100_000] {
        let mut input = envelope_input(Some(u32::MAX), Some(u32::MAX));
        input.requested_output_units = 1;
        input.min_output_reserve_units = 1;
        input.protocol_overhead_units = 0;
        input.safety_margin_units = safety_margin_units;
        input.missing_provider_safety_margin_units = 0;
        let envelope =
            resolve_context_budget_envelope(input).expect("large arithmetic stays valid");
        assert!(envelope.hard_input_limit_units <= envelope.provider_window_units);
        assert!(envelope.soft_trigger_units < envelope.hard_input_limit_units);
    }
}

#[test]
fn provider_usage_calibration_pairs_only_same_invocation() {
    let estimate = zen_agent_domain::ProviderUsageEstimateEvidence {
        provider_id: "p".to_owned(),
        model_id: "m".to_owned(),
        estimator_revision: 1,
        invocation_id: "call-1".to_owned(),
        estimated_input_units: 480,
    };
    let actual = zen_agent_domain::ProviderUsageActualEvidence {
        provider_id: "p".to_owned(),
        model_id: "m".to_owned(),
        invocation_id: "call-1".to_owned(),
        actual_input_tokens: 512,
    };
    let record = zen_agent_domain::ProviderUsageCalibrationRecord::pair(&estimate, &actual)
        .expect("same invocation must pair");
    assert_eq!(record.observed_ratio_millis, 1_067);

    let mismatch = zen_agent_domain::ProviderUsageActualEvidence {
        invocation_id: "call-2".to_owned(),
        ..actual.clone()
    };
    assert_eq!(
        zen_agent_domain::ProviderUsageCalibrationRecord::pair(&estimate, &mismatch),
        Err(zen_agent_domain::ProviderUsageCalibrationInvalidReason::InvocationMismatch)
    );
}

#[test]
fn provider_usage_calibration_rejects_zero_estimate() {
    let estimate = zen_agent_domain::ProviderUsageEstimateEvidence {
        provider_id: "p".to_owned(),
        model_id: "m".to_owned(),
        estimator_revision: 1,
        invocation_id: "call-1".to_owned(),
        estimated_input_units: 0,
    };
    let actual = zen_agent_domain::ProviderUsageActualEvidence {
        provider_id: "p".to_owned(),
        model_id: "m".to_owned(),
        invocation_id: "call-1".to_owned(),
        actual_input_tokens: 10,
    };
    assert_eq!(
        zen_agent_domain::ProviderUsageCalibrationRecord::pair(&estimate, &actual),
        Err(zen_agent_domain::ProviderUsageCalibrationInvalidReason::ZeroEstimate)
    );
}
