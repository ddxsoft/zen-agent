use zen_agent_acp::{
    map::{
        events::ToolProjectionEvent,
        tool_calls::{ToolFailureReason, ToolProjectionStatus, ToolTerminalProjection},
    },
    tool_projection::{ProjectionAction, ToolProjectionLedger, MAX_TOOL_CALLS_PER_TURN},
};

fn requested(sequence: u64, turn_id: &str, id: &str, title: &str) -> ToolProjectionEvent {
    ToolProjectionEvent::Requested {
        sequence,
        turn_id: turn_id.into(),
        tool_call_id: id.into(),
        title: title.into(),
    }
}

fn started(sequence: u64, turn_id: &str, id: &str, title: &str) -> ToolProjectionEvent {
    ToolProjectionEvent::Started {
        sequence,
        turn_id: turn_id.into(),
        tool_call_id: id.into(),
        title: title.into(),
    }
}

fn completed(
    sequence: u64,
    turn_id: &str,
    id: &str,
    title: &str,
    status: ToolProjectionStatus,
    failure_reason: Option<ToolFailureReason>,
    summary: &str,
) -> ToolProjectionEvent {
    ToolProjectionEvent::Completed {
        sequence,
        turn_id: turn_id.into(),
        tool_call_id: id.into(),
        title: title.into(),
        terminal: ToolTerminalProjection {
            status,
            failure_reason,
            output_summary: summary.into(),
            diagnostic_reason: None,
        },
    }
}

fn succeeded(sequence: u64, id: &str, summary: &str) -> ToolProjectionEvent {
    completed(
        sequence,
        "turn-1",
        id,
        "shell",
        ToolProjectionStatus::Completed,
        None,
        summary,
    )
}

#[test]
fn normal_lifecycle_emits_pending_in_progress_and_completed_once() {
    let mut ledger = ToolProjectionLedger::new("turn-1");

    assert_eq!(
        ledger
            .observe(requested(1, "turn-1", "call-1", "shell"))
            .unwrap(),
        vec![ProjectionAction::EmitInitial {
            tool_call_id: "call-1".into(),
            title: "shell".into(),
        }]
    );
    assert_eq!(
        ledger
            .observe(started(2, "turn-1", "call-1", "shell"))
            .unwrap(),
        vec![ProjectionAction::EmitStatus {
            tool_call_id: "call-1".into(),
            status: ToolProjectionStatus::InProgress,
            failure_reason: None,
            output_summary: None,
        }]
    );
    assert_eq!(
        ledger.observe(succeeded(3, "call-1", "done")).unwrap(),
        vec![ProjectionAction::EmitStatus {
            tool_call_id: "call-1".into(),
            status: ToolProjectionStatus::Completed,
            failure_reason: None,
            output_summary: Some("done".into()),
        }]
    );
    assert_eq!(
        ledger.observe(succeeded(4, "call-1", "done")).unwrap(),
        vec![ProjectionAction::IgnoreDuplicate]
    );
    assert!(ledger.all_terminal());
}

#[test]
fn first_seen_started_and_completed_synthesize_ordered_initial_action() {
    let mut started_ledger = ToolProjectionLedger::new("turn-1");
    assert_eq!(
        started_ledger
            .observe(started(5, "turn-1", "call-1", "shell"))
            .unwrap(),
        vec![
            ProjectionAction::EmitInitial {
                tool_call_id: "call-1".into(),
                title: "shell".into(),
            },
            ProjectionAction::EmitStatus {
                tool_call_id: "call-1".into(),
                status: ToolProjectionStatus::InProgress,
                failure_reason: None,
                output_summary: None,
            },
        ]
    );

    let mut completed_ledger = ToolProjectionLedger::new("turn-1");
    assert_eq!(
        completed_ledger
            .observe(succeeded(6, "call-2", "done"))
            .unwrap(),
        vec![
            ProjectionAction::EmitInitial {
                tool_call_id: "call-2".into(),
                title: "shell".into(),
            },
            ProjectionAction::EmitStatus {
                tool_call_id: "call-2".into(),
                status: ToolProjectionStatus::Completed,
                failure_reason: None,
                output_summary: Some("done".into()),
            },
        ]
    );
}

#[test]
fn later_sequence_business_duplicates_are_absorbed() {
    let mut ledger = ToolProjectionLedger::new("turn-1");
    ledger
        .observe(requested(1, "turn-1", "call-1", "shell"))
        .unwrap();
    assert_eq!(
        ledger
            .observe(requested(2, "turn-1", "call-1", "shell"))
            .unwrap(),
        vec![ProjectionAction::IgnoreDuplicate]
    );
    ledger
        .observe(started(3, "turn-1", "call-1", "shell"))
        .unwrap();
    assert_eq!(
        ledger
            .observe(started(4, "turn-1", "call-1", "shell"))
            .unwrap(),
        vec![ProjectionAction::IgnoreDuplicate]
    );
}

#[test]
fn name_drift_and_state_regression_fail_closed() {
    let mut ledger = ToolProjectionLedger::new("turn-1");
    ledger
        .observe(requested(1, "turn-1", "call-1", "shell"))
        .unwrap();
    let drift = ledger
        .observe(started(2, "turn-1", "call-1", "other"))
        .unwrap_err();
    assert_eq!(
        drift.public_code(),
        "acp.tool_projection.invalid_transition"
    );

    ledger
        .observe(started(3, "turn-1", "call-1", "shell"))
        .unwrap();
    let regression = ledger
        .observe(requested(4, "turn-1", "call-1", "shell"))
        .unwrap_err();
    assert_eq!(
        regression.public_code(),
        "acp.tool_projection.invalid_transition"
    );

    assert_eq!(
        ledger.observe(succeeded(5, "call-1", "done")).unwrap(),
        vec![ProjectionAction::EmitStatus {
            tool_call_id: "call-1".into(),
            status: ToolProjectionStatus::Completed,
            failure_reason: None,
            output_summary: Some("done".into()),
        }]
    );
}

#[test]
fn conflicting_terminal_fingerprint_fails_closed() {
    let mut ledger = ToolProjectionLedger::new("turn-1");
    ledger.observe(succeeded(1, "call-1", "done")).unwrap();

    for conflict in [
        succeeded(2, "call-1", "different"),
        completed(
            3,
            "turn-1",
            "call-1",
            "shell",
            ToolProjectionStatus::Failed,
            Some(ToolFailureReason::Failed),
            "done",
        ),
    ] {
        let error = ledger.observe(conflict).unwrap_err();
        assert_eq!(
            error.public_code(),
            "acp.tool_projection.invalid_transition"
        );
    }
    assert_eq!(
        ledger.observe(succeeded(4, "call-1", "done")).unwrap(),
        vec![ProjectionAction::IgnoreDuplicate]
    );
}

#[test]
fn accepts_128_distinct_ids_and_rejects_the_129th_without_growth() {
    let mut ledger = ToolProjectionLedger::new("turn-1");
    for index in 0..MAX_TOOL_CALLS_PER_TURN {
        let id = format!("call-{index:03}");
        ledger
            .observe(requested(index as u64, "turn-1", &id, "shell"))
            .unwrap();
    }
    assert_eq!(ledger.len(), MAX_TOOL_CALLS_PER_TURN);

    let error = ledger
        .observe(requested(129, "turn-1", "call-128", "shell"))
        .unwrap_err();
    assert_eq!(error.public_code(), "acp.tool_projection.limit_exceeded");
    assert_eq!(ledger.len(), MAX_TOOL_CALLS_PER_TURN);
}

#[test]
fn wrong_turn_is_rejected_without_ledger_mutation() {
    let mut ledger = ToolProjectionLedger::new("turn-1");
    let error = ledger
        .observe(requested(1, "other-turn", "call-1", "shell"))
        .unwrap_err();
    assert_eq!(
        error.public_code(),
        "acp.tool_projection.invalid_transition"
    );
    assert!(ledger.is_empty());
}

#[test]
fn all_terminal_reflects_observed_nonterminal_entries() {
    let mut ledger = ToolProjectionLedger::new("turn-1");
    assert!(ledger.all_terminal());

    ledger.observe(succeeded(1, "call-1", "done")).unwrap();
    assert!(ledger.all_terminal());

    ledger
        .observe(requested(2, "turn-1", "call-2", "shell"))
        .unwrap();
    assert!(!ledger.all_terminal());

    ledger.observe(succeeded(3, "call-2", "done")).unwrap();
    assert!(ledger.all_terminal());
}

#[test]
fn approved_gate_stops_blocking_only_until_the_same_tool_resumes() {
    let mut ledger = ToolProjectionLedger::new("turn-1");
    ledger
        .observe(requested(1, "turn-1", "approval-gate", "approval"))
        .unwrap();
    ledger.mark_approved_gate_nonblocking("approval-gate");
    assert!(ledger.all_terminal());

    ledger
        .observe(started(2, "turn-1", "approval-gate", "approval"))
        .unwrap();
    assert!(!ledger.all_terminal());
}

#[test]
fn terminalize_cancelled_fails_only_nonterminal_tools_in_id_order() {
    let mut ledger = ToolProjectionLedger::new("turn-1");
    ledger
        .observe(requested(1, "turn-1", "call-b", "shell"))
        .unwrap();
    ledger
        .observe(started(2, "turn-1", "call-a", "shell"))
        .unwrap();
    ledger.observe(succeeded(3, "call-c", "done")).unwrap();

    assert_eq!(
        ledger.terminalize_cancelled(12),
        vec![
            ProjectionAction::EmitStatus {
                tool_call_id: "call-a".into(),
                status: ToolProjectionStatus::Failed,
                failure_reason: Some(ToolFailureReason::Cancelled),
                output_summary: Some("Tool call cancelled".into()),
            },
            ProjectionAction::EmitStatus {
                tool_call_id: "call-b".into(),
                status: ToolProjectionStatus::Failed,
                failure_reason: Some(ToolFailureReason::Cancelled),
                output_summary: Some("Tool call cancelled".into()),
            },
        ]
    );
    assert!(ledger.all_terminal());
    assert_eq!(ledger.terminalize_cancelled(13), Vec::new());
}
