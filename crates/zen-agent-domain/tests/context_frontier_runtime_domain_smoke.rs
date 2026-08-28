use anyhow::Result;
use zen_agent_domain::{
    BoundedFrontierEvidence, FrontierCatchUpProgress, FrontierMessageSelection,
    FrontierProductError, FrontierRuntimeMode, FrontierRuntimePolicy, ReplayLoadState,
    ReplayLoadTarget, SourceSequenceRange,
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
