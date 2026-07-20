use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use agent_client_protocol::schema::v1::{
    RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse,
    SelectedPermissionOutcome,
};
use async_trait::async_trait;
use tokio::time::Instant;
use zen_agent_acp::{
    error::BridgeError,
    permission::{
        build_permission_request, decode_permission_response, AcpPermissionPort,
        PendingPermissionSnapshot, PermissionDecision, PermissionIdentity, PermissionLifecycle,
        PermissionResponseWaiter, PermissionSelection,
    },
    session_runtime::{AcpSessionRegistry, AcpSessionState, SessionHealth},
    turn::{InFlightTurn, TurnState},
};

async fn ready_registry() -> AcpSessionRegistry {
    let registry = AcpSessionRegistry::new(1);
    registry
        .insert(AcpSessionState {
            acp_session_id: "acp-1".into(),
            zen_session_id: "zen-1".into(),
            authorization_root: PathBuf::from("E:/workspace"),
            working_directory: PathBuf::from("E:/workspace/project"),
            cursor: 7,
            health: SessionHealth::Ready,
            in_flight: None,
        })
        .await
        .unwrap();
    registry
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

fn identity() -> PermissionIdentity {
    pending_permission().identity
}

struct ReceiptOrderedPermissionPort {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl ReceiptOrderedPermissionPort {
    fn new(trace: Arc<Mutex<Vec<&'static str>>>) -> Self {
        Self { trace }
    }
}

#[async_trait]
impl AcpPermissionPort for ReceiptOrderedPermissionPort {
    async fn send_permission_request(
        &self,
        _: RequestPermissionRequest,
    ) -> Result<PermissionResponseWaiter, BridgeError> {
        self.trace.lock().unwrap().push("request_enqueued");
        self.trace.lock().unwrap().push("request_written");
        let trace = self.trace.clone();
        Ok(PermissionResponseWaiter::new(async move {
            trace.lock().unwrap().push("response_polled");
            Ok(RequestPermissionResponse::new(
                RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new("allow_once")),
            ))
        }))
    }
}

#[tokio::test]
async fn permission_response_is_not_polled_before_physical_receipt() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let port = ReceiptOrderedPermissionPort::new(trace.clone());
    let waiter = port
        .send_permission_request(build_permission_request(&identity()).unwrap())
        .await
        .unwrap();
    assert_eq!(
        *trace.lock().unwrap(),
        vec!["request_enqueued", "request_written"]
    );
    let response = waiter
        .wait(Instant::now() + Duration::from_secs(1))
        .await
        .unwrap();
    assert_eq!(
        decode_permission_response(response).unwrap(),
        PermissionDecision::ApproveOnce
    );
    assert_eq!(
        *trace.lock().unwrap(),
        vec!["request_enqueued", "request_written", "response_polled"]
    );
}

#[tokio::test]
async fn registry_bounds_one_permission_and_preserves_full_shutdown_identity() {
    let registry = ready_registry().await;
    let pending = pending_permission();
    registry
        .register_pending_permission(pending.clone())
        .await
        .unwrap();
    assert_eq!(
        registry
            .register_pending_permission(pending.clone())
            .await
            .unwrap_err()
            .public_code(),
        "acp.permission.already_pending"
    );
    let snapshot = registry.shutdown_snapshot().await;
    assert_eq!(snapshot.pending_permissions, vec![pending]);
}

#[tokio::test]
async fn same_selection_is_idempotent_and_conflicting_selection_has_no_winner_change() {
    let registry = ready_registry().await;
    registry
        .register_pending_permission(pending_permission())
        .await
        .unwrap();
    registry
        .mark_permission_request_written("acp-1")
        .await
        .unwrap();
    assert_eq!(
        registry
            .select_permission_decision("acp-1", PermissionDecision::ApproveOnce)
            .await
            .unwrap(),
        PermissionSelection::Won
    );
    assert_eq!(
        registry
            .select_permission_decision("acp-1", PermissionDecision::ApproveOnce)
            .await
            .unwrap(),
        PermissionSelection::Duplicate
    );
    assert_eq!(
        registry
            .select_permission_decision("acp-1", PermissionDecision::RejectOnce)
            .await
            .unwrap(),
        PermissionSelection::Conflict
    );
    assert_eq!(
        registry.pending_permission("acp-1").await.unwrap().selected,
        Some(PermissionDecision::ApproveOnce)
    );
}

#[tokio::test]
async fn cleanup_has_one_owner_and_late_response_cannot_replace_it() {
    let registry = ready_registry().await;
    registry
        .register_pending_permission(pending_permission())
        .await
        .unwrap();
    assert!(registry.claim_permission_cleanup("acp-1").await.unwrap());
    assert!(!registry.claim_permission_cleanup("acp-1").await.unwrap());
    assert_eq!(
        registry
            .select_permission_decision("acp-1", PermissionDecision::ApproveOnce)
            .await
            .unwrap(),
        PermissionSelection::Conflict
    );
}

#[tokio::test]
async fn approved_resolution_restores_the_recorded_cancel_scaffold_state() {
    let registry = ready_registry().await;
    registry
        .begin_turn(
            "acp-1",
            InFlightTurn::new(
                "request-1".into(),
                "turn-1".into(),
                7,
                Duration::from_secs(60),
            ),
        )
        .await
        .unwrap();
    registry
        .transition_turn("acp-1", TurnState::Submitting, TurnState::Streaming)
        .await
        .unwrap();
    assert!(registry.mark_cancel_unsupported("acp-1").await.unwrap());
    let mut pending = pending_permission();
    pending.resume_state = TurnState::CancellingUnsupported;
    registry.register_pending_permission(pending).await.unwrap();
    registry
        .mark_permission_request_written("acp-1")
        .await
        .unwrap();
    assert_eq!(
        registry
            .select_permission_decision("acp-1", PermissionDecision::ApproveOnce)
            .await
            .unwrap(),
        PermissionSelection::Won
    );
    registry
        .mark_permission_decision_submitted("acp-1")
        .await
        .unwrap();
    registry
        .transition_turn(
            "acp-1",
            TurnState::CancellingUnsupported,
            TurnState::SubmittingPermissionDecision,
        )
        .await
        .unwrap();
    registry
        .mark_permission_resolution_confirmed("acp-1")
        .await
        .unwrap();

    let state = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(
        state.in_flight.unwrap().state,
        TurnState::CancellingUnsupported
    );
    assert_eq!(
        registry
            .pending_permission("acp-1")
            .await
            .unwrap()
            .lifecycle,
        PermissionLifecycle::ResolutionConfirmed
    );
}

#[tokio::test]
async fn failed_approved_resolution_does_not_partially_confirm_lifecycle() {
    let registry = ready_registry().await;
    registry
        .register_pending_permission(pending_permission())
        .await
        .unwrap();
    registry
        .mark_permission_request_written("acp-1")
        .await
        .unwrap();
    registry
        .select_permission_decision("acp-1", PermissionDecision::ApproveOnce)
        .await
        .unwrap();
    registry
        .mark_permission_decision_submitted("acp-1")
        .await
        .unwrap();

    assert_eq!(
        registry
            .mark_permission_resolution_confirmed("acp-1")
            .await
            .unwrap_err()
            .public_code(),
        "acp.permission.state_conflict"
    );
    assert_eq!(
        registry
            .pending_permission("acp-1")
            .await
            .unwrap()
            .lifecycle,
        PermissionLifecycle::DecisionSubmitted
    );
}

#[tokio::test]
async fn pending_permission_cannot_be_cleared_before_a_confirmed_terminal() {
    let registry = ready_registry().await;
    registry
        .register_pending_permission(pending_permission())
        .await
        .unwrap();
    assert_eq!(
        registry
            .clear_pending_permission("acp-1")
            .await
            .unwrap_err()
            .public_code(),
        "acp.permission.state_conflict"
    );
    assert!(registry.pending_permission("acp-1").await.is_some());
}

#[tokio::test]
async fn selected_reject_requires_submitted_decision_before_deny_confirmation() {
    let registry = ready_registry().await;
    registry
        .register_pending_permission(pending_permission())
        .await
        .unwrap();
    registry
        .mark_permission_request_written("acp-1")
        .await
        .unwrap();
    registry
        .select_permission_decision("acp-1", PermissionDecision::RejectOnce)
        .await
        .unwrap();
    assert_eq!(
        registry
            .mark_permission_deny_confirmed("acp-1")
            .await
            .unwrap_err()
            .public_code(),
        "acp.permission.state_conflict"
    );
    registry
        .mark_permission_decision_submitted("acp-1")
        .await
        .unwrap();
    registry
        .mark_permission_deny_confirmed("acp-1")
        .await
        .unwrap();
    assert_eq!(
        registry
            .pending_permission("acp-1")
            .await
            .unwrap()
            .lifecycle,
        PermissionLifecycle::DeniedConfirmed
    );
    registry.clear_pending_permission("acp-1").await.unwrap();
}
