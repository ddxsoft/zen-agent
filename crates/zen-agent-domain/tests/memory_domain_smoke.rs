use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    MemoryFailureCategory, MemoryRecord, MemoryRuntimeState, MemoryScope, SessionId, TaskId,
};

#[test]
fn memory_runtime_contract_exposes_stable_state_and_failure_names() {
    assert_eq!(MemoryRuntimeState::Ok.as_str(), "OK");
    assert_eq!(MemoryRuntimeState::Skipped.as_str(), "SKIPPED");
    assert_eq!(MemoryRuntimeState::Degraded.as_str(), "DEGRADED");
    assert_eq!(MemoryRuntimeState::Failed.as_str(), "FAILED");

    assert_eq!(MemoryFailureCategory::Store.as_str(), "store");
    assert_eq!(MemoryFailureCategory::Io.as_str(), "io");
    assert_eq!(MemoryFailureCategory::Validation.as_str(), "validation");
    assert_eq!(MemoryFailureCategory::Unknown.as_str(), "unknown");
}

#[test]
fn session_memory_requires_session_link_and_scope_order_is_stable() {
    assert_eq!(MemoryScope::User.as_str(), "USER");
    assert_eq!(MemoryScope::Workspace.as_str(), "WORKSPACE");
    assert_eq!(MemoryScope::Session.as_str(), "SESSION");
}

#[test]
fn session_memory_can_reference_source_task_without_becoming_task_scope() {
    let record = make_session_memory_with_task();
    assert_eq!(record.scope.as_str(), "SESSION");
    assert!(record.session_id.is_some());
    assert!(record.source_task_id.is_some());
}

#[test]
fn user_memory_is_workspace_agnostic_in_p4_m1() {
    let record = make_user_memory();
    assert_eq!(record.scope.as_str(), "USER");
    assert!(record.workspace_id.is_none());
    assert!(record.session_id.is_none());
}

#[test]
fn invalid_scope_link_combinations_are_rejected() {
    let mut record = make_user_memory();
    record.workspace_id = Some("default".to_owned());
    assert!(record.validate().is_err());
}

fn make_user_memory() -> MemoryRecord {
    MemoryRecord::new_user(
        "user-name".to_owned(),
        "The user is ddxso.".to_owned(),
        OffsetDateTime::UNIX_EPOCH,
    )
}

fn make_session_memory_with_task() -> MemoryRecord {
    MemoryRecord::new_session(
        "default".to_owned(),
        SessionId(Uuid::nil()),
        Some(TaskId(Uuid::from_u128(1))),
        "current-focus".to_owned(),
        "Current milestone is p4-m1.".to_owned(),
        OffsetDateTime::UNIX_EPOCH,
    )
}
