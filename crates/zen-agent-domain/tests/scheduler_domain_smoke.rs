use zen_agent_domain::{
    BackgroundJobLifecycleState, ScheduledAutomationRunState, SchedulerClaimOutcome,
    SchedulerExecutionState, SchedulerFailureClass, SchedulerRecoveryReasonCode,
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
