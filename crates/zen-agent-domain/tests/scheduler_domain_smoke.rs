use time::macros::datetime;
use uuid::Uuid;
use zen_agent_domain::{
    scheduled_action_identity, scheduled_action_uuid, BackgroundJobExecutionRecord,
    BackgroundJobId, BackgroundJobLifecycleState, ScheduledActionState,
    ScheduledAutomationExecutionRecord, ScheduledAutomationRunId, ScheduledAutomationRunKind,
    ScheduledAutomationRunState, SchedulerClaim, SchedulerClaimOutcome, SchedulerExecutionState,
    SchedulerFailureClass, SchedulerMutationOutcome, SchedulerRecoveryReasonCode,
    SchedulerRetryDisposition, SchedulerWorkKind,
};

#[test]
fn scheduler_contract_codes_are_stable() {
    assert_eq!(SchedulerWorkKind::BackgroundJob.as_str(), "BACKGROUND_JOB");
    assert_eq!(
        SchedulerWorkKind::RecurringTrigger.as_str(),
        "RECURRING_TRIGGER"
    );
    assert_eq!(
        SchedulerWorkKind::ScheduledAutomation.as_str(),
        "SCHEDULED_AUTOMATION"
    );
    assert_eq!(
        SchedulerClaimOutcome::RecoveryRequired.as_str(),
        "RECOVERY_REQUIRED"
    );
    assert_eq!(
        SchedulerExecutionState::RetryScheduled.as_str(),
        "RETRY_SCHEDULED"
    );
    assert_eq!(
        SchedulerFailureClass::OutcomeUnknown.as_str(),
        "OUTCOME_UNKNOWN"
    );
    assert_eq!(
        SchedulerRetryDisposition::DeadLettered.as_str(),
        "DEAD_LETTERED"
    );
    assert_eq!(
        SchedulerRecoveryReasonCode::LegacyRunningWithoutLease.as_str(),
        "scheduler.recovery.legacy_running_without_lease"
    );
}

#[test]
fn scheduler_execution_transitions_are_explicit() {
    use SchedulerExecutionState::*;
    let allowed = [
        (Ready, Claimed),
        (Ready, Canceled),
        (Claimed, Executing),
        (Claimed, RetryScheduled),
        (Claimed, RecoveryRequired),
        (Executing, Succeeded),
        (Executing, RetryScheduled),
        (Executing, DeadLettered),
        (Executing, RecoveryRequired),
        (RetryScheduled, Claimed),
        (RetryScheduled, Canceled),
    ];
    for (from, to) in allowed {
        assert!(from.can_transition_to(to), "{from:?} -> {to:?}");
    }
    assert!(!Succeeded.can_transition_to(Claimed));
    assert!(!DeadLettered.can_transition_to(Ready));
    assert!(!RecoveryRequired.can_transition_to(Claimed));
}

#[test]
fn execution_state_is_orthogonal_to_existing_business_states() {
    assert_eq!(BackgroundJobLifecycleState::Pending.as_str(), "PENDING");
    assert_eq!(BackgroundJobLifecycleState::Running.as_str(), "RUNNING");
    assert_eq!(ScheduledAutomationRunState::Observed.as_str(), "OBSERVED");
    assert_eq!(
        ScheduledAutomationRunState::DeliveryQueued.as_str(),
        "DELIVERY_QUEUED"
    );
}

#[test]
fn scheduler_mutation_outcome_codes_are_stable() {
    assert_eq!(SchedulerMutationOutcome::Applied.as_str(), "APPLIED");
    assert_eq!(SchedulerMutationOutcome::StaleFence.as_str(), "STALE_FENCE");
    assert_eq!(SchedulerMutationOutcome::NotFound.as_str(), "NOT_FOUND");
    assert_eq!(
        SchedulerMutationOutcome::InvalidState.as_str(),
        "INVALID_STATE"
    );
}

#[test]
fn scheduler_claim_and_background_execution_are_orthogonal_to_business_state() {
    let work_id = Uuid::from_u128(42).to_string();
    let claim = SchedulerClaim {
        work_kind: SchedulerWorkKind::BackgroundJob,
        work_id: work_id.clone(),
        holder_id: "worker-a".to_owned(),
        attempt_no: 2,
        lease_expires_at: datetime!(2026-07-15 00:00:30 UTC),
        fencing_token: 7,
    };
    let execution = BackgroundJobExecutionRecord {
        background_job_id: BackgroundJobId(Uuid::from_u128(42)),
        execution_state: SchedulerExecutionState::Claimed,
        attempt_count: 2,
        max_attempts: 3,
        next_attempt_at: None,
        claimed_by: Some("worker-a".to_owned()),
        lease_expires_at: Some(datetime!(2026-07-15 00:00:30 UTC)),
        last_heartbeat_at: Some(datetime!(2026-07-15 00:00:00 UTC)),
        fencing_token: 7,
        execution_timeout_at: Some(datetime!(2026-07-15 00:05:00 UTC)),
        last_error_code: None,
        failure_class: None,
        dead_lettered_at: None,
        recovery_note: None,
    };
    assert_eq!(claim.work_id, execution.background_job_id.0.to_string());
    assert_eq!(claim.fencing_token, execution.fencing_token);
    assert_eq!(execution.execution_state, SchedulerExecutionState::Claimed);
}
#[test]
fn scheduled_action_identity_is_stable_and_namespaced() {
    let run_id = ScheduledAutomationRunId(Uuid::from_u128(7));
    let draft = scheduled_action_identity(&run_id, &ScheduledAutomationRunKind::DraftOnly);
    assert_eq!(
        draft,
        scheduled_action_identity(&run_id, &ScheduledAutomationRunKind::DraftOnly)
    );
    assert_ne!(
        draft,
        scheduled_action_identity(&run_id, &ScheduledAutomationRunKind::ApprovalRequired)
    );
    assert_eq!(
        scheduled_action_uuid(&draft, "draft-task"),
        scheduled_action_uuid(&draft, "draft-task")
    );
    assert_ne!(
        scheduled_action_uuid(&draft, "draft-task"),
        scheduled_action_uuid(&draft, "approval-task")
    );
}

#[test]
fn scheduled_automation_execution_validates_independently_from_business_state() {
    let execution = ScheduledAutomationExecutionRecord {
        scheduled_automation_run_id: ScheduledAutomationRunId(Uuid::from_u128(8)),
        execution_state: SchedulerExecutionState::Ready,
        action_state: ScheduledActionState::Reserved,
        action_identity: "scheduled-action:8:OBSERVE_ONLY".to_owned(),
        attempt_count: 0,
        max_attempts: 3,
        next_attempt_at: None,
        claimed_by: None,
        lease_expires_at: None,
        last_heartbeat_at: None,
        fencing_token: 0,
        execution_timeout_at: None,
        last_error_code: None,
        failure_class: None,
        dead_lettered_at: None,
        recovery_note: None,
    };
    execution.validate().unwrap();

    let mut invalid = execution;
    invalid.action_state = ScheduledActionState::Completed;
    assert!(invalid.validate().is_err());
}
