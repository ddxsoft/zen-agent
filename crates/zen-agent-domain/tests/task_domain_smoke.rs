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

#[test]
fn task_graph_vocabulary_string_values_are_stable() {
    use zen_agent_domain::{
        TaskGraphPropagationPolicy, TaskGraphReasonCode, TaskRelationshipKind,
    };

    assert_eq!(TaskRelationshipKind::Root.as_str(), "root");
    assert_eq!(TaskRelationshipKind::DelegatedSubtask.as_str(), "delegated_subtask");
    assert_eq!(TaskRelationshipKind::FollowUp.as_str(), "follow_up");
    assert_eq!(TaskRelationshipKind::Recovery.as_str(), "recovery");
    assert_eq!(
        TaskRelationshipKind::parse("delegated_subtask").unwrap(),
        TaskRelationshipKind::DelegatedSubtask
    );
    assert!(TaskRelationshipKind::parse("free_subagent").is_err());

    assert_eq!(TaskGraphPropagationPolicy::NoAutoCancel.as_str(), "no_auto_cancel");
    assert_eq!(
        TaskGraphPropagationPolicy::CancelChildrenOnParentCancel.as_str(),
        "cancel_children_on_parent_cancel"
    );
    assert_eq!(
        TaskGraphPropagationPolicy::BlockParentOnRequiredChildFailure.as_str(),
        "block_parent_on_required_child_failure"
    );
    assert_eq!(
        TaskGraphPropagationPolicy::ContinueParentWithChildFailureEvidence.as_str(),
        "continue_parent_with_child_failure_evidence"
    );
    assert_eq!(
        TaskGraphPropagationPolicy::parse("no_auto_cancel").unwrap(),
        TaskGraphPropagationPolicy::NoAutoCancel
    );

    assert_eq!(
        TaskGraphReasonCode::DelegationCreated.as_str(),
        "task_graph.delegation.created"
    );
    assert_eq!(
        TaskGraphReasonCode::DelegationBlocked.as_str(),
        "task_graph.delegation.blocked"
    );
    assert_eq!(
        TaskGraphReasonCode::ChildCompleted.as_str(),
        "task_graph.child.completed"
    );
    assert_eq!(
        TaskGraphReasonCode::ChildFailed.as_str(),
        "task_graph.child.failed"
    );
    assert_eq!(
        TaskGraphReasonCode::ChildCanceled.as_str(),
        "task_graph.child.canceled"
    );
    assert_eq!(
        TaskGraphReasonCode::ParentBlocked.as_str(),
        "task_graph.parent.blocked"
    );
    assert_eq!(
        TaskGraphReasonCode::ParentResumed.as_str(),
        "task_graph.parent.resumed"
    );
}

#[test]
fn task_graph_edge_validates_parent_child_and_static_scope() -> anyhow::Result<()> {
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        DelegatedTaskScope, SessionId, TaskGraphEdge, TaskGraphEdgeId,
        TaskGraphPropagationPolicy, TaskId, TaskRelationshipKind,
    };

    let parent_task_id = TaskId(Uuid::from_u128(1));
    let child_task_id = TaskId(Uuid::from_u128(2));
    let session_id = SessionId(Uuid::from_u128(3));
    let now = OffsetDateTime::UNIX_EPOCH;

    let scope = DelegatedTaskScope {
        workspace_id: "default".to_owned(),
        session_id: session_id.clone(),
        goal: "Summarize focused task output".to_owned(),
        input_summary: "bounded input summary".to_owned(),
        allowed_toolsets: vec!["core".to_owned()],
        denied_toolsets: vec!["shell".to_owned()],
        allowed_tools: vec!["native.echo".to_owned()],
        sandbox_capabilities: vec!["workspace_read".to_owned()],
        budget_cap_units: 10,
        approval_posture: "parent_or_stricter".to_owned(),
        skill_attachment_policy: "inherit_bounded".to_owned(),
        memory_context_policy: "projected_only".to_owned(),
        operator_reason: "operator requested bounded subtask".to_owned(),
        redaction_marker: "names_only".to_owned(),
    };

    let edge = TaskGraphEdge::new(
        TaskGraphEdgeId(Uuid::from_u128(4)),
        parent_task_id.clone(),
        child_task_id.clone(),
        TaskRelationshipKind::DelegatedSubtask,
        TaskGraphPropagationPolicy::NoAutoCancel,
        scope,
        now,
    )?;

    assert_eq!(edge.parent_task_id, parent_task_id);
    assert_eq!(edge.child_task_id, child_task_id);
    assert_eq!(edge.relationship_kind, TaskRelationshipKind::DelegatedSubtask);
    assert_eq!(edge.propagation_policy, TaskGraphPropagationPolicy::NoAutoCancel);
    assert_eq!(edge.scope.workspace_id, "default");
    Ok(())
}

#[test]
fn task_graph_edge_rejects_invalid_static_scope() {
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        DelegatedTaskScope, SessionId, TaskGraphEdge, TaskGraphEdgeId,
        TaskGraphPropagationPolicy, TaskId, TaskRelationshipKind,
    };

    let task_id = TaskId(Uuid::from_u128(1));
    let now = OffsetDateTime::UNIX_EPOCH;

    let invalid_scope = DelegatedTaskScope {
        workspace_id: String::new(),
        session_id: SessionId(Uuid::from_u128(3)),
        goal: String::new(),
        input_summary: "summary".to_owned(),
        allowed_toolsets: vec![],
        denied_toolsets: vec![],
        allowed_tools: vec![],
        sandbox_capabilities: vec![],
        budget_cap_units: 0,
        approval_posture: String::new(),
        skill_attachment_policy: "inherit_bounded".to_owned(),
        memory_context_policy: "projected_only".to_owned(),
        operator_reason: String::new(),
        redaction_marker: String::new(),
    };

    let err = TaskGraphEdge::new(
        TaskGraphEdgeId(Uuid::from_u128(4)),
        task_id.clone(),
        task_id,
        TaskRelationshipKind::DelegatedSubtask,
        TaskGraphPropagationPolicy::NoAutoCancel,
        invalid_scope,
        now,
    )
    .unwrap_err();

    assert!(err.to_string().contains("child task must differ from parent task"));
}
