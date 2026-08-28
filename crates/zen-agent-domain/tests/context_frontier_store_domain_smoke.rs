use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    FrontierStoreAttemptId, FrontierStoreBreakerPolicy, FrontierStoreBreakerRecord,
    FrontierStoreBreakerState, FrontierStoreFailureEvidence, FrontierStoreFailureKind,
    FrontierStoreOperation, ProjectionRepairEvidenceId, ProjectionRepairEvidenceRecord,
    ProjectionRepairReason, SessionContextProjectionId, SessionId,
};

#[test]
fn frontier_store_policy_and_reason_codes_are_frozen() -> Result<()> {
    let policy = FrontierStoreBreakerPolicy::default();
    assert_eq!(policy.failure_threshold, 3);
    assert_eq!(policy.open_cooldown_seconds, 60);
    policy.validate()?;
    assert!(FrontierStoreBreakerPolicy {
        failure_threshold: 0,
        open_cooldown_seconds: 60,
    }
    .validate()
    .is_err());
    assert_eq!(
        ProjectionRepairReason::MalformedDeterministicPayload.as_str(),
        "malformed_deterministic_payload"
    );
    assert_eq!(
        FrontierStoreFailureKind::TransactionFailed.as_str(),
        "transaction_failed"
    );
    Ok(())
}

#[test]
fn breaker_timestamps_must_follow_open_then_probe_then_update_order() {
    let invalid = FrontierStoreBreakerRecord {
        session_id: SessionId(Uuid::from_u128(9)),
        state: FrontierStoreBreakerState::HalfOpen,
        reason: Some(FrontierStoreFailureKind::CommitFailed),
        consecutive_failures: 3,
        opened_at: Some(OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(2)),
        half_open_probe_started_at: Some(OffsetDateTime::UNIX_EPOCH),
        updated_at: OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(1),
    };
    assert!(invalid.validate().is_err());
}

#[test]
fn repair_and_failure_evidence_validate_without_free_form_payloads() -> Result<()> {
    let session_id = SessionId(Uuid::from_u128(1));
    let projection_id = SessionContextProjectionId(Uuid::from_u128(2));
    let repair = ProjectionRepairEvidenceRecord {
        repair_id: ProjectionRepairEvidenceId(Uuid::from_u128(3)),
        session_id: session_id.clone(),
        workspace_id: "workspace-m3".to_owned(),
        projection_id: projection_id.clone(),
        through_sequence_no: 8,
        source_first_sequence_no: 1,
        source_last_sequence_no: 8,
        source_event_count: 8,
        reason: ProjectionRepairReason::InvalidPayloadSchema,
        created_at: OffsetDateTime::UNIX_EPOCH,
    };
    repair.validate()?;

    let failure = FrontierStoreFailureEvidence {
        attempt_id: FrontierStoreAttemptId(Uuid::from_u128(4)),
        session_id,
        projection_id: Some(projection_id),
        operation: FrontierStoreOperation::CompareAndAdvance,
        failure_kind: FrontierStoreFailureKind::CommitFailed,
        expected_frontier: Some(4),
        candidate_frontier: Some(8),
        created_at: OffsetDateTime::UNIX_EPOCH,
    };
    failure.validate()?;
    let json = serde_json::to_value(failure)?;
    for forbidden in ["payload", "summary", "message", "sql_error", "detail"] {
        assert!(json.get(forbidden).is_none());
    }
    Ok(())
}
