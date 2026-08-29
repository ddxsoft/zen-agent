use anyhow::Result;
use zen_agent_domain::{
    resolve_frontier_runtime_policy, BoundedFrontierEvidence, FrontierCatchUpProgress,
    FrontierDevelopmentPromotionInput, FrontierDevelopmentPromotionVerdict,
    FrontierMessageSelection, FrontierProductError, FrontierRuntimeMode, FrontierRuntimePolicy,
    FrontierRuntimePolicyOverride, FrontierRuntimePolicySource, FrontierRuntimeResolutionInput,
    FrontierRuntimeResolutionReason, ReplayLoadState, ReplayLoadTarget, SourceSequenceRange,
};

#[test]
fn kill_switch_forces_legacy_without_disabling_final_guard() {
    let policy = FrontierRuntimePolicy::new(FrontierRuntimeMode::Bounded, true);

    assert_eq!(policy.effective_mode(), FrontierRuntimeMode::Legacy);
    assert!(policy.mandatory_final_guard_enabled());
    assert_eq!(FrontierRuntimeMode::Bounded.as_str(), "bounded");
}

#[test]
fn progress_requires_consistent_state_range_and_eligibility() -> Result<()> {
    let progress = FrontierCatchUpProgress::caught_up(
        Some(8),
        ReplayLoadTarget::Through(12),
        Some(SourceSequenceRange::new(9, 12)?),
        1,
        false,
        false,
    )?;

    assert!(progress.bounded_steady_state_eligible);
    progress.validate()?;

    let mut inconsistent = progress.clone();
    inconsistent.state = ReplayLoadState::Deferred;
    assert!(inconsistent.validate().is_err());

    let blocked = FrontierCatchUpProgress::caught_up(
        Some(8),
        ReplayLoadTarget::Through(12),
        Some(SourceSequenceRange::new(9, 12)?),
        1,
        true,
        true,
    )?;
    assert_eq!(blocked.state, ReplayLoadState::BlockedByProtectedFloor);
    assert!(!blocked.bounded_steady_state_eligible);
    assert!(FrontierCatchUpProgress::caught_up(
        Some(8),
        ReplayLoadTarget::Through(12),
        Some(SourceSequenceRange::new(9, 10)?),
        1,
        false,
        false,
    )
    .is_err());
    Ok(())
}

#[test]
fn canonical_selection_and_product_error_codes_are_frozen() {
    assert_eq!(
        FrontierMessageSelection::PreFrontier.as_str(),
        "pre_frontier"
    );
    assert_eq!(
        FrontierProductError::ReplayCatchUpRequired.as_str(),
        "replay_catch_up_required"
    );
    assert_eq!(
        FrontierProductError::ReplayIntegrityError.as_str(),
        "replay_integrity_error"
    );
    assert_eq!(
        FrontierProductError::ReplayProtectedFloorBlocked.as_str(),
        "replay_protected_floor_blocked"
    );
    assert_eq!(
        FrontierProductError::ContextExhausted.as_str(),
        "context_exhausted"
    );
}

#[test]
fn evidence_is_bounded_versioned_and_contains_no_raw_content() -> Result<()> {
    let progress = FrontierCatchUpProgress::caught_up(
        Some(8),
        ReplayLoadTarget::Through(12),
        Some(SourceSequenceRange::new(9, 12)?),
        1,
        false,
        false,
    )?;
    let evidence = BoundedFrontierEvidence {
        schema_revision: 1,
        mode: FrontierRuntimeMode::Bounded,
        selection: FrontierMessageSelection::Committed,
        progress,
        final_observed_frontier: Some(12),
        consumed_events: 4,
        consumed_pages: 1,
        consumed_payload_bytes: 48,
        consumed_estimated_units: 12,
        cas_attempt_count: 1,
        recompute_count: 0,
        protected_message_count: 1,
        active_chain_estimated_units: 0,
        final_guard_observed: true,
        provider_call_allowed: Some(true),
    };

    evidence.validate()?;
    let encoded = serde_json::to_string(&evidence)?;
    assert!(encoded.contains("\"schema_revision\":1"));
    assert!(!encoded.contains("secret prompt"));
    assert!(!encoded.contains("raw tool output"));

    let mut invalid = evidence;
    invalid.recompute_count = 2;
    invalid.cas_attempt_count = 1;
    assert!(invalid.validate().is_err());
    Ok(())
}

#[test]
fn explicit_workspace_override_is_required_for_canary_bounded() -> Result<()> {
    let release = resolve_frontier_runtime_policy(FrontierRuntimeResolutionInput {
        release_default: FrontierRuntimeMode::Legacy,
        workspace_override: None,
        workspace_override_malformed: false,
        workspace_override_unsupported: false,
        kill_switch: false,
    })?;
    assert_eq!(release.source, FrontierRuntimePolicySource::ReleaseDefault);
    assert_eq!(release.effective_mode, FrontierRuntimeMode::Legacy);
    assert!(!release.is_explicit_workspace_canary());

    let canary = resolve_frontier_runtime_policy(FrontierRuntimeResolutionInput {
        release_default: FrontierRuntimeMode::Legacy,
        workspace_override: Some(FrontierRuntimePolicyOverride {
            mode: FrontierRuntimeMode::Bounded,
        }),
        workspace_override_malformed: false,
        workspace_override_unsupported: false,
        kill_switch: false,
    })?;
    assert_eq!(
        canary.source,
        FrontierRuntimePolicySource::WorkspaceOverride
    );
    assert_eq!(canary.effective_mode, FrontierRuntimeMode::Bounded);
    assert!(canary.is_explicit_workspace_canary());
    canary.validate()?;
    Ok(())
}

#[test]
fn kill_switch_wins_without_disabling_mandatory_final_guard() -> Result<()> {
    let resolved = resolve_frontier_runtime_policy(FrontierRuntimeResolutionInput {
        release_default: FrontierRuntimeMode::Legacy,
        workspace_override: Some(FrontierRuntimePolicyOverride {
            mode: FrontierRuntimeMode::Bounded,
        }),
        workspace_override_malformed: false,
        workspace_override_unsupported: false,
        kill_switch: true,
    })?;

    assert_eq!(resolved.configured_mode, FrontierRuntimeMode::Bounded);
    assert_eq!(resolved.effective_mode, FrontierRuntimeMode::Legacy);
    assert_eq!(resolved.source, FrontierRuntimePolicySource::KillSwitch);
    assert_eq!(
        resolved.reason,
        FrontierRuntimeResolutionReason::KillSwitchEnabled
    );
    assert!(resolved.mandatory_final_guard_enabled);
    resolved.validate()
}

#[test]
fn malformed_override_fails_closed_to_legacy() -> Result<()> {
    let resolved = resolve_frontier_runtime_policy(FrontierRuntimeResolutionInput {
        release_default: FrontierRuntimeMode::Bounded,
        workspace_override: None,
        workspace_override_malformed: true,
        workspace_override_unsupported: false,
        kill_switch: false,
    })?;

    assert_eq!(resolved.configured_mode, FrontierRuntimeMode::Legacy);
    assert_eq!(resolved.effective_mode, FrontierRuntimeMode::Legacy);
    assert_eq!(resolved.source, FrontierRuntimePolicySource::FailClosed);
    assert_eq!(
        resolved.reason,
        FrontierRuntimeResolutionReason::MalformedWorkspaceOverride
    );
    assert!(!resolved.is_explicit_workspace_canary());
    resolved.validate()?;

    let unsupported = resolve_frontier_runtime_policy(FrontierRuntimeResolutionInput {
        release_default: FrontierRuntimeMode::Bounded,
        workspace_override: None,
        workspace_override_malformed: false,
        workspace_override_unsupported: true,
        kill_switch: false,
    })?;
    assert_eq!(unsupported.source, FrontierRuntimePolicySource::FailClosed);
    assert_eq!(
        unsupported.reason,
        FrontierRuntimeResolutionReason::UnsupportedWorkspaceOverride
    );
    assert_eq!(unsupported.effective_mode, FrontierRuntimeMode::Legacy);
    unsupported.validate()
}

#[test]
fn development_default_promotion_requires_every_m5_gate() {
    let all_green = FrontierDevelopmentPromotionInput {
        focused_scoped_pass: true,
        endurance_pass: true,
        resilience_pass: true,
        rollback_pass: true,
        docs_current: true,
        owner_boundary_visible: true,
    };
    assert_eq!(
        all_green.assess(),
        FrontierDevelopmentPromotionVerdict::Promote
    );

    for blocked in [
        FrontierDevelopmentPromotionInput {
            focused_scoped_pass: false,
            ..all_green
        },
        FrontierDevelopmentPromotionInput {
            endurance_pass: false,
            ..all_green
        },
        FrontierDevelopmentPromotionInput {
            resilience_pass: false,
            ..all_green
        },
        FrontierDevelopmentPromotionInput {
            rollback_pass: false,
            ..all_green
        },
        FrontierDevelopmentPromotionInput {
            docs_current: false,
            ..all_green
        },
        FrontierDevelopmentPromotionInput {
            owner_boundary_visible: false,
            ..all_green
        },
    ] {
        assert!(matches!(
            blocked.assess(),
            FrontierDevelopmentPromotionVerdict::Hold { .. }
        ));
    }
}

#[test]
fn rollout_evidence_rejects_inconsistent_source_and_mode() {
    let mut resolved = resolve_frontier_runtime_policy(FrontierRuntimeResolutionInput {
        release_default: FrontierRuntimeMode::Legacy,
        workspace_override: None,
        workspace_override_malformed: false,
        workspace_override_unsupported: false,
        kill_switch: false,
    })
    .expect("release default");
    resolved.source = FrontierRuntimePolicySource::WorkspaceOverride;
    assert!(resolved.validate().is_err());

    let encoded = serde_json::to_string(&resolved).expect("sanitized evidence");
    assert!(!encoded.contains("prompt"));
    assert!(!encoded.contains("tool_output"));
    assert!(!encoded.contains("payload"));
}
