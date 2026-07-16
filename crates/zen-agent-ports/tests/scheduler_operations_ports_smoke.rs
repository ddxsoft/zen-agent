use time::OffsetDateTime;
use zen_agent_domain::{SchedulerExecutionState, SchedulerWorkKind, SchedulerWorkRef};
use zen_agent_ports::{
    validate_scheduler_operator_reason, validate_scheduler_queue_limit, SchedulerMutationRequest,
    SchedulerOperationsStorePort,
};

#[test]
fn scheduler_work_ref_requires_non_empty_bounded_id() {
    assert!(SchedulerWorkRef::new(SchedulerWorkKind::BackgroundJob, "job-1").is_ok());
    assert!(SchedulerWorkRef::new(SchedulerWorkKind::BackgroundJob, " ").is_err());
    assert!(SchedulerWorkRef::new(SchedulerWorkKind::BackgroundJob, "x".repeat(513),).is_err());
}

#[test]
fn operator_reason_is_trimmed_and_bounded() {
    assert_eq!(
        validate_scheduler_operator_reason(" incident 42 ").unwrap(),
        "incident 42"
    );
    assert!(validate_scheduler_operator_reason("").is_err());
    assert!(validate_scheduler_operator_reason(&"x".repeat(501)).is_err());
}

#[test]
fn queue_limit_is_bounded_for_diagnostic_reads() {
    assert_eq!(validate_scheduler_queue_limit(1).unwrap(), 1);
    assert_eq!(validate_scheduler_queue_limit(100).unwrap(), 100);
    assert!(validate_scheduler_queue_limit(0).is_err());
    assert!(validate_scheduler_queue_limit(101).is_err());
}

#[test]
fn mutation_contract_requires_expectation_without_lease_authority() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let request = SchedulerMutationRequest {
        work: SchedulerWorkRef::new(SchedulerWorkKind::ScheduledAutomation, "run-1").unwrap(),
        expected_state: SchedulerExecutionState::RetryScheduled,
        expected_updated_at: now,
        operator_reason: "incident recovery".to_owned(),
        now,
    };

    assert_eq!(
        request.expected_state,
        SchedulerExecutionState::RetryScheduled
    );
    assert_eq!(request.expected_updated_at, now);
}

#[allow(dead_code)]
fn scheduler_operations_port_is_object_safe(
    value: Option<Box<dyn SchedulerOperationsStorePort>>,
) -> Option<Box<dyn SchedulerOperationsStorePort>> {
    value
}
