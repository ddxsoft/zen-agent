use zen_agent_domain::TaskLifecycleState;

#[test]
fn task_lifecycle_allows_minimal_phase3_happy_path() {
    assert!(TaskLifecycleState::Queued.can_transition_to(TaskLifecycleState::Planned));
    assert!(TaskLifecycleState::Planned.can_transition_to(TaskLifecycleState::Executing));
    assert!(TaskLifecycleState::Executing.can_transition_to(TaskLifecycleState::Completed));
    assert!(TaskLifecycleState::Executing.can_transition_to(TaskLifecycleState::WaitingTool));
    assert!(TaskLifecycleState::Executing.can_transition_to(TaskLifecycleState::WaitingApproval));
    assert!(!TaskLifecycleState::Queued.can_transition_to(TaskLifecycleState::Completed));
}
