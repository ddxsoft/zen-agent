use zen_agent_domain::BackgroundJobLifecycleState;

#[test]
fn background_job_lifecycle_contracts_hold() {
    assert!(BackgroundJobLifecycleState::Pending
        .can_transition_to(BackgroundJobLifecycleState::Running,));
    assert!(BackgroundJobLifecycleState::Running
        .can_transition_to(BackgroundJobLifecycleState::Succeeded,));
    assert!(BackgroundJobLifecycleState::Running
        .can_transition_to(BackgroundJobLifecycleState::Failed,));
    assert!(!BackgroundJobLifecycleState::Succeeded
        .can_transition_to(BackgroundJobLifecycleState::Pending,));
}
