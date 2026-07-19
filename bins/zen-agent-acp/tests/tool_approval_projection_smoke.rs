use zen_agent_acp::{
    approval_projection::{
        ApprovalCorrelation, ApprovalTerminalCoordinator, DeniedTerminalDecision,
    },
    map::{
        events::ToolProjectionEvent,
        tool_calls::{ToolFailureReason, ToolProjectionStatus, APPROVAL_DENIED_SUMMARY},
    },
    tool_projection::{ProjectionAction, ToolProjectionLedger},
};

fn correlation() -> ApprovalCorrelation {
    ApprovalCorrelation {
        approval_request_id: "approval-1".into(),
        turn_id: "turn-1".into(),
        tool_call_id: "tool-1".into(),
    }
}

fn requested(sequence: u64) -> ToolProjectionEvent {
    ToolProjectionEvent::Requested {
        sequence,
        turn_id: "turn-1".into(),
        tool_call_id: "tool-1".into(),
        title: "shell".into(),
    }
}

#[test]
fn resolved_requires_exact_correlation_and_terminal_ack_before_refusal() {
    let mut gate = ApprovalTerminalCoordinator::new_confirmed(
        correlation(),
        tokio::time::Instant::now() + std::time::Duration::from_secs(1),
    );
    assert_eq!(
        gate.observe_resolved("approval-1", "turn-1", "tool-1")
            .unwrap(),
        DeniedTerminalDecision::EmitDenied {
            tool_call_id: "tool-1".into()
        }
    );
    assert!(!gate.ready_to_refuse());
    gate.mark_synthetic_terminal_acked("tool-1").unwrap();
    assert!(gate.ready_to_refuse());
}

#[test]
fn completion_ack_and_deadline_each_open_the_same_single_terminal_gate() {
    let mut completion = ApprovalTerminalCoordinator::new_confirmed(
        correlation(),
        tokio::time::Instant::now() + std::time::Duration::from_secs(1),
    );
    completion
        .observe_completion_acked("turn-1", "tool-1", true)
        .unwrap();
    assert!(completion.ready_to_refuse());

    let deadline =
        ApprovalTerminalCoordinator::new_confirmed(correlation(), tokio::time::Instant::now());
    assert_eq!(
        deadline.on_deadline(),
        DeniedTerminalDecision::EmitDenied {
            tool_call_id: "tool-1".into()
        }
    );
}

#[test]
fn mismatched_resolved_or_non_denied_completion_fails_closed() {
    let mut gate = ApprovalTerminalCoordinator::new_confirmed(
        correlation(),
        tokio::time::Instant::now() + std::time::Duration::from_secs(1),
    );
    let resolved = gate
        .observe_resolved("other", "turn-1", "tool-1")
        .unwrap_err();
    assert_eq!(resolved.public_code(), "acp.approval.deny_unconfirmed");
    let completion = gate
        .observe_completion_acked("turn-1", "tool-1", false)
        .unwrap_err();
    assert_eq!(completion.public_code(), "acp.approval.deny_unconfirmed");
}

#[test]
fn ledger_can_synthesize_one_denied_terminal_for_an_existing_tool() {
    let mut ledger = ToolProjectionLedger::new("turn-1");
    ledger.observe(requested(8)).unwrap();
    let actions = ledger.terminalize_denied(9, "tool-1").unwrap();
    assert!(ledger.is_denied_terminal("tool-1"));
    assert_eq!(actions.len(), 1);
    assert!(matches!(
        &actions[0],
        ProjectionAction::EmitStatus {
            status: ToolProjectionStatus::Failed,
            failure_reason: Some(ToolFailureReason::Denied),
            output_summary: Some(summary),
            ..
        } if summary == APPROVAL_DENIED_SUMMARY
    ));
    let duplicate = ledger.terminalize_denied(10, "tool-1").unwrap();
    assert!(matches!(
        duplicate.as_slice(),
        [ProjectionAction::IgnoreDuplicate]
    ));
}

#[test]
fn ledger_rejects_synthetic_denied_for_missing_or_completed_tools() {
    let mut ledger = ToolProjectionLedger::new("turn-1");
    assert_eq!(
        ledger
            .terminalize_denied(1, "missing")
            .unwrap_err()
            .public_code(),
        "acp.tool_projection.invalid_transition"
    );
    ledger.observe(requested(8)).unwrap();
    ledger
        .observe(ToolProjectionEvent::Completed {
            sequence: 9,
            turn_id: "turn-1".into(),
            tool_call_id: "tool-1".into(),
            title: "shell".into(),
            terminal: zen_agent_acp::map::tool_calls::ToolTerminalProjection {
                status: ToolProjectionStatus::Completed,
                failure_reason: None,
                output_summary: "done".into(),
                diagnostic_reason: None,
            },
        })
        .unwrap();
    assert_eq!(
        ledger
            .terminalize_denied(10, "tool-1")
            .unwrap_err()
            .public_code(),
        "acp.tool_projection.invalid_transition"
    );
}
