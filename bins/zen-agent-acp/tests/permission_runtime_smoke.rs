mod support;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use agent_client_protocol::schema::v1::{
    ContentBlock, PromptRequest, RequestPermissionOutcome, RequestPermissionRequest,
    RequestPermissionResponse, SelectedPermissionOutcome, SessionId, SessionUpdate, StopReason,
    TextContent,
};
use async_trait::async_trait;
use tokio::time::Instant;
use zen_agent_acp::{
    error::{BridgeError, BridgeErrorKind},
    methods::session_prompt::{run_prompt_turn, AcpUpdatePort, WriteToken},
    permission::{
        build_permission_request, decode_permission_response, AcpPermissionPort,
        PendingPermissionSnapshot, PermissionDecision, PermissionIdentity, PermissionLifecycle,
        PermissionResponseWaiter, PermissionSelection,
    },
    session_runtime::{AcpSessionRegistry, AcpSessionState, SessionHealth},
    turn::{InFlightTurn, TurnRuntimeConfig, TurnState},
    zen_client::{
        ApprovalDecisionInput, ValidatedResourcePath, ZenEventWatcher, ZenSessionPort, ZenTurnPort,
    },
};
use zen_agent_client::{
    ApprovalResponseSnapshot, RuntimeEventSnapshot, SessionSnapshot, SubmitPromptSnapshot,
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
async fn accepted_cancel_prevents_approved_resolution_from_restoring_streaming() {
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
    registry
        .mark_permission_decision_submitted("acp-1")
        .await
        .unwrap();
    registry
        .transition_turn(
            "acp-1",
            TurnState::Streaming,
            TurnState::SubmittingPermissionDecision,
        )
        .await
        .unwrap();
    assert!(matches!(
        registry.begin_cancel("acp-1").await.unwrap(),
        zen_agent_acp::session_runtime::CancelStartOutcome::Dispatch(_)
    ));
    let error = registry
        .mark_permission_resolution_confirmed("acp-1")
        .await
        .unwrap_err();
    assert_eq!(error.public_code(), "acp.permission.state_conflict");

    let state = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(state.in_flight.unwrap().state, TurnState::CancelRequested);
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

fn interactive_event(sequence: u64, event_type: &str, payload: &str) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "zen-1".into(),
        sequence_no: sequence,
        event_type: event_type.into(),
        payload_json: payload.into(),
        recorded_at: String::new(),
        requested_after_sequence_no: 0,
        latest_sequence_no: sequence,
        replay_kind: String::new(),
        stream_terminal: false,
    }
}

struct InteractiveWatcher {
    events: Option<Vec<RuntimeEventSnapshot>>,
    turn_id: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl ZenEventWatcher for InteractiveWatcher {
    async fn next_batch(&mut self) -> Result<Vec<RuntimeEventSnapshot>, BridgeError> {
        while self.turn_id.lock().unwrap().is_none() {
            tokio::task::yield_now().await;
        }
        let turn_id = self.turn_id.lock().unwrap().clone().unwrap();
        let events = self
            .events
            .take()
            .unwrap_or_else(|| panic!("interactive watcher requested an unexpected second batch"));
        Ok(events
            .into_iter()
            .map(|mut event| {
                event.payload_json = event.payload_json.replace("TURN", &turn_id);
                event
            })
            .collect())
    }
}

#[derive(Clone)]
struct InteractivePorts {
    events: Arc<Mutex<Option<Vec<RuntimeEventSnapshot>>>>,
    turn_id: Arc<Mutex<Option<String>>>,
    decisions: Arc<Mutex<Vec<ApprovalDecisionInput>>>,
    trace: Arc<Mutex<Vec<&'static str>>>,
    reply_mismatch: bool,
}

#[async_trait]
impl ZenSessionPort for InteractivePorts {
    async fn start_session(&self, _: PathBuf) -> Result<SessionSnapshot, BridgeError> {
        unreachable!()
    }

    async fn validate_session_resource_path(
        &self,
        _: &str,
        path: PathBuf,
    ) -> Result<ValidatedResourcePath, BridgeError> {
        Ok(ValidatedResourcePath {
            canonical_path: path,
        })
    }
}

#[async_trait]
impl ZenTurnPort for InteractivePorts {
    async fn establish_event_watcher(
        &self,
        _: &str,
        _: u64,
    ) -> Result<Box<dyn ZenEventWatcher>, BridgeError> {
        Ok(Box::new(InteractiveWatcher {
            events: self.events.lock().unwrap().take(),
            turn_id: Arc::clone(&self.turn_id),
        }))
    }

    async fn submit_prompt_with_turn(
        &self,
        _: &str,
        turn_id: &str,
        _: String,
    ) -> Result<SubmitPromptSnapshot, BridgeError> {
        *self.turn_id.lock().unwrap() = Some(turn_id.into());
        Ok(SubmitPromptSnapshot {
            session_id: "zen-1".into(),
            turn_id: turn_id.into(),
            lifecycle_state: String::new(),
            workspace_id: String::new(),
            assistant_text: String::new(),
            runtime_event_count: 0,
            last_event_type: String::new(),
            task_id: String::new(),
            task_lifecycle_state: String::new(),
            approval_request_id: String::new(),
            approval_request_state: String::new(),
            background_job_id: String::new(),
            background_job_state: String::new(),
            applied_skills: Vec::new(),
        })
    }

    async fn respond_approval(
        &self,
        input: ApprovalDecisionInput,
    ) -> Result<ApprovalResponseSnapshot, BridgeError> {
        self.trace
            .lock()
            .unwrap()
            .push(if input.decision == "approve" {
                "approve_rpc_confirmed"
            } else {
                "deny_rpc_confirmed"
            });
        self.decisions.lock().unwrap().push(input.clone());
        Ok(ApprovalResponseSnapshot {
            approval_request_id: input.approval_request_id,
            approval_state: if input.decision == "approve" {
                "APPROVED"
            } else {
                "DENIED"
            }
            .into(),
            task_id: String::new(),
            task_lifecycle_state: String::new(),
            session_id: input.zen_session_id,
            turn_id: input.turn_id,
            tool_call_id: input.tool_call_id,
            request_id: if self.reply_mismatch {
                "mismatch".into()
            } else {
                input.request_id
            },
        })
    }

    async fn cancel_turn(
        &self,
        _: zen_agent_acp::cancel::CancelTurnInput,
    ) -> Result<zen_agent_client::CancelTurnSnapshot, BridgeError> {
        unreachable!("permission fixture does not cancel")
    }
}

struct InteractiveUpdates {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

#[async_trait]
impl AcpUpdatePort for InteractiveUpdates {
    async fn send_update_acked(
        &self,
        _: &str,
        update: SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        let value = serde_json::to_value(&update).unwrap();
        if value.get("status").and_then(|status| status.as_str()) == Some("failed") {
            self.trace.lock().unwrap().push("tool_failed_written");
        }
        Ok(WriteToken::new(1))
    }
}

async fn run_interactive_scenario(
    permissions: &support::permission::ScriptedPermissionPort,
    events: Vec<RuntimeEventSnapshot>,
    reply_mismatch: bool,
) -> (
    Result<agent_client_protocol::schema::v1::PromptResponse, BridgeError>,
    Vec<ApprovalDecisionInput>,
    Vec<&'static str>,
    AcpSessionState,
) {
    let registry = ready_registry().await;
    let decisions = Arc::new(Mutex::new(Vec::new()));
    let trace = Arc::new(Mutex::new(Vec::new()));
    let ports = InteractivePorts {
        events: Arc::new(Mutex::new(Some(events))),
        turn_id: Arc::new(Mutex::new(None)),
        decisions: Arc::clone(&decisions),
        trace: Arc::clone(&trace),
        reply_mismatch,
    };
    let updates = InteractiveUpdates {
        trace: Arc::clone(&trace),
    };
    let response = run_prompt_turn(
        "interactive-permission".into(),
        PromptRequest::new(
            SessionId::new("acp-1"),
            vec![ContentBlock::Text(TextContent::new("prompt"))],
        ),
        &registry,
        &ports,
        &ports,
        permissions,
        &updates,
        TurnRuntimeConfig::new(Duration::from_secs(2)),
    )
    .await;
    if matches!(&response, Ok(response) if response.stop_reason == StopReason::Refusal) {
        trace.lock().unwrap().push("prompt_refusal");
    }
    let captured_decisions = decisions.lock().unwrap().clone();
    let captured_trace = trace.lock().unwrap().clone();
    let session = registry.get_by_acp("acp-1").await.unwrap();
    (response, captured_decisions, captured_trace, session)
}

fn interactive_tool_requested(sequence: u64) -> RuntimeEventSnapshot {
    interactive_event(
        sequence,
        "ToolCallRequested",
        r#"{"turn_id":"TURN","tool_call_id":"tool-1","tool_name":"shell"}"#,
    )
}

fn interactive_approval_required(sequence: u64) -> RuntimeEventSnapshot {
    interactive_event(
        sequence,
        "ApprovalRequired",
        r#"{"turn_id":"TURN","approval_request_id":"approval-1","tool_call_id":"tool-1"}"#,
    )
}

fn interactive_approval_required_with_expiry(sequence: u64) -> RuntimeEventSnapshot {
    interactive_event(
        sequence,
        "ApprovalRequired",
        r#"{"turn_id":"TURN","approval_request_id":"approval-1","tool_call_id":"tool-1","expires_at":"2099-07-20T00:05:00Z"}"#,
    )
}

fn interactive_approval_resolved(sequence: u64, decision: &str) -> RuntimeEventSnapshot {
    interactive_event(
        sequence,
        "ApprovalResolved",
        &format!(
            r#"{{"turn_id":"TURN","approval_request_id":"approval-1","tool_call_id":"tool-1","decision":"{decision}"}}"#
        ),
    )
}

#[tokio::test]
async fn allow_waits_for_matching_approved_event_then_continues_same_turn() {
    let permissions = support::permission::ScriptedPermissionPort::approve_once();
    let (response, decisions, _, session) = run_interactive_scenario(
        &permissions,
        vec![
            interactive_tool_requested(8),
            interactive_approval_required_with_expiry(9),
            interactive_approval_resolved(10, "APPROVED"),
            interactive_event(
                11,
                "ToolCallStarted",
                r#"{"turn_id":"TURN","tool_call_id":"tool-1","tool_name":"shell"}"#,
            ),
            interactive_event(
                12,
                "ToolCallCompleted",
                r#"{"turn_id":"TURN","tool_call_id":"tool-1","tool_name":"shell","outcome":"SUCCEEDED","output_projection_json":"ok"}"#,
            ),
            interactive_event(13, "AssistantTurnCompleted", r#"{"turn_id":"TURN"}"#),
        ],
        false,
    )
    .await;
    assert_eq!(response.unwrap().stop_reason, StopReason::EndTurn);
    assert_eq!(decisions[0].decision, "approve");
    assert_eq!(decisions[0].note, "acp_allow_once");
    assert_eq!(permissions.requests().len(), 1);
    assert_eq!(session.health, SessionHealth::Ready);
}

#[tokio::test]
async fn reject_confirms_service_and_terminal_receipt_before_refusal() {
    let permissions = support::permission::ScriptedPermissionPort::reject_once();
    let (response, decisions, trace, session) = run_interactive_scenario(
        &permissions,
        vec![
            interactive_tool_requested(8),
            interactive_approval_required(9),
            interactive_approval_resolved(10, "DENIED"),
        ],
        false,
    )
    .await;
    assert_eq!(response.unwrap().stop_reason, StopReason::Refusal);
    assert_eq!(decisions[0].decision, "deny");
    assert_eq!(
        trace,
        vec![
            "deny_rpc_confirmed",
            "tool_failed_written",
            "prompt_refusal"
        ]
    );
    assert_eq!(permissions.requests().len(), 1);
    assert_eq!(session.health, SessionHealth::Ready);
}

#[tokio::test]
async fn writer_failure_claims_one_cleanup_deny_and_quarantines_without_refusal() {
    let permissions = support::permission::ScriptedPermissionPort::new([Err(BridgeError::new(
        BridgeErrorKind::TransportClosed,
        "acp.writer.failed",
    ))]);
    let (response, decisions, trace, session) = run_interactive_scenario(
        &permissions,
        vec![
            interactive_tool_requested(8),
            interactive_approval_required(9),
        ],
        false,
    )
    .await;
    assert_eq!(response.unwrap_err().public_code(), "acp.writer.failed");
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].decision, "deny");
    assert_eq!(decisions[0].note, "acp_permission_fail_closed");
    assert_eq!(trace, vec!["deny_rpc_confirmed"]);
    assert_eq!(
        session.health,
        SessionHealth::Quarantined {
            reason_code: "acp.writer.failed"
        }
    );
}

#[tokio::test]
async fn unconfirmed_cleanup_deny_quarantines_without_refusal() {
    let permissions = support::permission::ScriptedPermissionPort::new([Err(BridgeError::new(
        BridgeErrorKind::TransportClosed,
        "acp.writer.failed",
    ))]);
    let (response, decisions, trace, session) = run_interactive_scenario(
        &permissions,
        vec![
            interactive_tool_requested(8),
            interactive_approval_required(9),
        ],
        true,
    )
    .await;
    assert_eq!(
        response.unwrap_err().public_code(),
        "acp.permission.deny_unconfirmed"
    );
    assert_eq!(decisions.len(), 1);
    assert_eq!(trace, vec!["deny_rpc_confirmed"]);
    assert_eq!(
        session.health,
        SessionHealth::Quarantined {
            reason_code: "acp.permission.deny_unconfirmed"
        }
    );
}
