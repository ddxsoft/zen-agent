use zen_agent_domain::{
    MaintenanceClaim, MaintenanceFailure, MaintenanceFailureCode,
    MaintenanceJobLifecycleState as State, MaintenanceJobRecord,
};

#[test]
fn v024_t51_lifecycle_and_claim_wire_round_trip() -> anyhow::Result<()> {
    assert!(State::Running.can_transition_to(State::RecoveryRequired));
    assert!(State::Running.can_transition_to(State::Continued));
    assert!(!State::RecoveryRequired.can_transition_to(State::Pending));
    assert!(!State::Continued.can_transition_to(State::Succeeded));
    assert_eq!(State::RecoveryRequired.as_str(), "RECOVERY_REQUIRED");
    assert_eq!(State::Continued.as_str(), "CONTINUED");
    assert_eq!(
        serde_json::to_string(&State::RecoveryRequired)?,
        "\"RecoveryRequired\""
    );
    let now = time::OffsetDateTime::UNIX_EPOCH;
    let claim = MaintenanceClaim {
        job: MaintenanceJobRecord::pending("memory_fts.backfill".into(), "{}".into(), now),
        holder_id: "worker".into(),
        fencing_token: 3,
        lease_expires_at: now + time::Duration::seconds(30),
    };
    assert_eq!(
        serde_json::from_str::<MaintenanceClaim>(&serde_json::to_string(&claim)?)?,
        claim
    );
    let failure = MaintenanceFailure {
        code: MaintenanceFailureCode::OutcomeUnknown,
        message: "unproven".into(),
    };
    assert_eq!(
        serde_json::from_str::<MaintenanceFailure>(&serde_json::to_string(&failure)?)?,
        failure
    );
    Ok(())
}
