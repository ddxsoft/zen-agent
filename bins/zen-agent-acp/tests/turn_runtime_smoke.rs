use std::{path::PathBuf, sync::Arc, time::Duration};

use tokio::sync::Barrier;
use zen_agent_acp::{
    error::BridgeErrorKind,
    session_runtime::{
        AcpSessionRegistry, AcpSessionState, CancelStartOutcome, PendingApprovalShutdown,
        SessionHealth, TerminalClaim, TerminalClaimOutcome,
    },
    turn::{InFlightTurn, TurnRuntimeConfig, TurnState},
};

fn session(acp: &str, zen: &str) -> AcpSessionState {
    AcpSessionState {
        acp_session_id: acp.into(),
        zen_session_id: zen.into(),
        authorization_root: PathBuf::from("E:/workspace"),
        working_directory: PathBuf::from("E:/workspace/project"),
        cursor: 7,
        health: SessionHealth::Ready,
        in_flight: None,
    }
}

fn turn(id: &str) -> InFlightTurn {
    InFlightTurn::new(
        format!("request-{id}"),
        format!("turn-{id}"),
        7,
        Duration::from_secs(60),
    )
}

#[test]
fn runtime_config_uses_m5_fixed_bounds() {
    let config = TurnRuntimeConfig::new(Duration::from_secs(600));
    assert_eq!(config.prompt_timeout, Duration::from_secs(600));
    assert_eq!(config.cancel_rpc_timeout, Duration::from_secs(2));
    assert_eq!(config.approval_rpc_timeout, Duration::from_secs(2));
    assert_eq!(config.approval_confirm_timeout, Duration::from_secs(10));
    assert_eq!(
        config.permission_response_timeout,
        Duration::from_secs(5 * 60)
    );
    assert_eq!(config.prebuffer_max_events, 128);
    assert_eq!(config.prebuffer_max_bytes, 1024 * 1024);
}

#[tokio::test]
async fn begin_is_atomic_per_session_but_independent_between_sessions() {
    let registry = AcpSessionRegistry::new(2);
    registry.insert(session("acp-1", "zen-1")).await.unwrap();
    registry.insert(session("acp-2", "zen-2")).await.unwrap();
    let registry = Arc::new(registry);
    let barrier = Arc::new(Barrier::new(3));
    let mut tasks = Vec::new();
    for id in ["a", "b"] {
        let registry = Arc::clone(&registry);
        let barrier = Arc::clone(&barrier);
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            registry.begin_turn("acp-1", turn(id)).await
        }));
    }
    barrier.wait().await;
    let outcomes = futures(&mut tasks).await;
    assert_eq!(outcomes.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        outcomes
            .iter()
            .filter(|result| matches!(result, Err(error) if error.kind() == BridgeErrorKind::SessionConflict))
            .count(),
        1
    );
    registry.begin_turn("acp-2", turn("c")).await.unwrap();
}

async fn futures(
    tasks: &mut Vec<tokio::task::JoinHandle<Result<(), zen_agent_acp::error::BridgeError>>>,
) -> Vec<Result<(), zen_agent_acp::error::BridgeError>> {
    let mut results = Vec::new();
    for task in tasks.drain(..) {
        results.push(task.await.unwrap());
    }
    results
}

#[tokio::test]
async fn transitions_cursor_cancel_and_terminal_are_compare_and_swap() {
    let registry = AcpSessionRegistry::new(1);
    registry.insert(session("acp-1", "zen-1")).await.unwrap();
    registry.begin_turn("acp-1", turn("a")).await.unwrap();

    assert!(!registry
        .transition_turn("acp-1", TurnState::Streaming, TurnState::DenyingApproval)
        .await
        .unwrap());
    assert!(registry
        .transition_turn("acp-1", TurnState::Submitting, TurnState::Streaming)
        .await
        .unwrap());
    assert!(registry.advance_cursor("acp-1", 8).await.unwrap());
    assert!(!registry.advance_cursor("acp-1", 8).await.unwrap());
    assert!(matches!(
        registry.begin_cancel("acp-1").await.unwrap(),
        CancelStartOutcome::Dispatch(_)
    ));
    assert_eq!(
        registry
            .claim_terminal("acp-1", TerminalClaim::Completed)
            .await
            .unwrap(),
        TerminalClaimOutcome::Won
    );
    registry
        .finalize_terminal_delivery("acp-1", TurnState::Completed)
        .await
        .unwrap();
    let state = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(state.health, SessionHealth::Ready);
    assert!(state.in_flight.is_none());
    assert_eq!(state.cursor, 8);
}

#[tokio::test]
async fn unknown_and_quarantined_sessions_fail_closed() {
    let registry = AcpSessionRegistry::new(1);
    let missing = registry.begin_turn("missing", turn("a")).await.unwrap_err();
    assert_eq!(missing.kind(), BridgeErrorKind::SessionNotFound);

    registry.insert(session("acp-1", "zen-1")).await.unwrap();
    registry
        .quarantine_session("acp-1", "acp.turn.failed")
        .await
        .unwrap();
    let rejected = registry.begin_turn("acp-1", turn("b")).await.unwrap_err();
    assert_eq!(rejected.kind(), BridgeErrorKind::Quarantined);
    assert_eq!(
        registry.get_by_acp("acp-1").await.unwrap().health,
        SessionHealth::Quarantined {
            reason_code: "acp.turn.failed"
        }
    );
}

#[tokio::test]
async fn confirmed_denial_atomically_clears_pending_approval_and_turn() {
    let registry = AcpSessionRegistry::new(1);
    registry.insert(session("acp-1", "zen-1")).await.unwrap();
    registry.begin_turn("acp-1", turn("deny")).await.unwrap();
    registry
        .transition_turn("acp-1", TurnState::Submitting, TurnState::DenyingApproval)
        .await
        .unwrap();
    registry
        .register_pending_approval(PendingApprovalShutdown {
            acp_session_id: "acp-1".into(),
            approval_request_id: "approval-1".into(),
            turn_id: "turn-deny".into(),
            tool_call_id: "tool-1".into(),
        })
        .await
        .unwrap();
    let unconfirmed = registry.finish_confirmed_denial("acp-1").await.unwrap_err();
    assert_eq!(unconfirmed.public_code(), "acp.approval.deny_unconfirmed");
    assert!(registry.claim_pending_approval_deny("acp-1").await.unwrap());
    registry
        .complete_pending_approval_deny("acp-1")
        .await
        .unwrap();
    assert!(registry.finish_confirmed_denial("acp-1").await.unwrap());
    let state = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(state.health, SessionHealth::Ready);
    assert!(state.in_flight.is_none());
    assert!(registry
        .shutdown_snapshot()
        .await
        .pending_approvals
        .is_empty());
}
