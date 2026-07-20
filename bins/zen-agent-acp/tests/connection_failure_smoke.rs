use std::{path::PathBuf, time::Duration};

use tokio::time::Instant;
use zen_agent_acp::{
    error::BridgeErrorKind,
    permission::{PendingPermissionSnapshot, PermissionIdentity, PermissionLifecycle},
    session_runtime::{
        AcpSessionRegistry, AcpSessionState, PendingApprovalShutdown, SessionHealth,
    },
    turn::{InFlightTurn, TurnState},
};

fn session() -> AcpSessionState {
    AcpSessionState {
        acp_session_id: "acp-1".into(),
        zen_session_id: "zen-1".into(),
        authorization_root: PathBuf::from("E:/workspace"),
        working_directory: PathBuf::from("E:/workspace"),
        cursor: 7,
        health: SessionHealth::Ready,
        in_flight: None,
    }
}

fn pending_permission() -> PendingPermissionSnapshot {
    PendingPermissionSnapshot {
        identity: PermissionIdentity {
            acp_session_id: "acp-1".into(),
            zen_session_id: "zen-1".into(),
            turn_id: "turn-1".into(),
            tool_call_id: "tool-1".into(),
            approval_request_id: "approval-1".into(),
            decision_request_id: "decision-1".into(),
            cleanup_request_id: "cleanup-1".into(),
        },
        deadline: Instant::now() + Duration::from_secs(60),
        resume_state: TurnState::Streaming,
        lifecycle: PermissionLifecycle::Registered,
        selected: None,
    }
}

#[tokio::test]
async fn closing_is_idempotent_and_snapshots_bounded_in_flight_state() {
    let registry = AcpSessionRegistry::new(64);
    registry.insert(session()).await.unwrap();
    registry
        .begin_turn(
            "acp-1",
            InFlightTurn::new(
                "request-1".into(),
                "turn-1".into(),
                7,
                Duration::from_secs(5),
            ),
        )
        .await
        .unwrap();
    let pending = pending_permission();
    registry
        .register_pending_permission(pending.clone())
        .await
        .unwrap();

    assert!(registry.begin_closing().await);
    assert!(!registry.begin_closing().await);
    let rejected = registry.ensure_accepting().await.unwrap_err();
    assert_eq!(rejected.kind(), BridgeErrorKind::TransportClosed);
    let snapshot = registry.shutdown_snapshot().await;
    assert_eq!(snapshot.in_flight.len(), 1);
    assert_eq!(snapshot.pending_permissions, vec![pending]);
}

#[tokio::test]
async fn finish_turn_cannot_return_ready_while_permission_is_pending() {
    let registry = AcpSessionRegistry::new(1);
    registry.insert(session()).await.unwrap();
    registry
        .begin_turn(
            "acp-1",
            InFlightTurn::new(
                "request-1".into(),
                "turn-1".into(),
                7,
                Duration::from_secs(5),
            ),
        )
        .await
        .unwrap();
    registry
        .transition_turn("acp-1", TurnState::Submitting, TurnState::Streaming)
        .await
        .unwrap();
    registry
        .register_pending_permission(pending_permission())
        .await
        .unwrap();

    let error = registry
        .finish_turn("acp-1", TurnState::Streaming, TurnState::Completed)
        .await
        .unwrap_err();
    assert_eq!(error.public_code(), "acp.permission.still_pending");
    let state = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(state.health, SessionHealth::Busy);
    assert!(state.in_flight.is_some());
}

#[tokio::test]
async fn pending_approval_has_one_deny_owner_and_can_be_cleared_after_terminal() {
    let registry = AcpSessionRegistry::new(1);
    registry.insert(session()).await.unwrap();
    registry
        .register_pending_approval(PendingApprovalShutdown {
            acp_session_id: "acp-1".into(),
            approval_request_id: "approval-1".into(),
            turn_id: "turn-1".into(),
            tool_call_id: "tool-1".into(),
        })
        .await
        .unwrap();
    assert!(registry.claim_pending_approval_deny("acp-1").await.unwrap());
    assert!(!registry.claim_pending_approval_deny("acp-1").await.unwrap());
    registry
        .complete_pending_approval_deny("acp-1")
        .await
        .unwrap();
    registry.clear_pending_approval("acp-1").await.unwrap();
    assert!(registry
        .shutdown_snapshot()
        .await
        .pending_approvals
        .is_empty());
}

#[tokio::test]
async fn quarantine_all_keeps_correlation_ids_but_blocks_future_work() {
    let registry = AcpSessionRegistry::new(1);
    registry.insert(session()).await.unwrap();
    registry
        .begin_turn(
            "acp-1",
            InFlightTurn::new(
                "request-1".into(),
                "turn-1".into(),
                7,
                Duration::from_secs(5),
            ),
        )
        .await
        .unwrap();
    registry
        .quarantine_all_in_flight("acp.transport.failed")
        .await;
    let state = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(state.zen_session_id, "zen-1");
    assert_eq!(state.in_flight.unwrap().turn_id, "turn-1");
    assert_eq!(
        state.health,
        SessionHealth::Quarantined {
            reason_code: "acp.transport.failed"
        }
    );
}
