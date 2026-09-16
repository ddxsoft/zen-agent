use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use agent_client_protocol::schema::v1::{
    ContentBlock, PromptRequest, SessionId, SessionUpdate, StopReason, TextContent,
};
use async_trait::async_trait;
use zen_agent_acp::{
    cancel::{handle_cancel_notification, CancelTurnInput},
    error::BridgeError,
    methods::session_prompt::{run_prompt_turn, AcpUpdatePort, WriteToken},
    session_runtime::{AcpSessionRegistry, AcpSessionState, SessionHealth},
    turn::{TurnRuntimeConfig, TurnState},
    zen_client::{
        ApprovalDecisionInput, ValidatedResourcePath, ZenEventWatcher, ZenSessionPort, ZenTurnPort,
    },
};
use zen_agent_client::{
    ApprovalResponseSnapshot, CancelTurnOutcomeSnapshot, CancelTurnSnapshot, RuntimeEventSnapshot,
    SessionSnapshot, SubmitPromptSnapshot,
};

#[derive(Clone, Copy)]
enum RaceCase {
    CompletionThenLateCancel,
    DeniedThenLateCancel,
    CancelThenAllowThenCancelled,
    CancelThenRejectThenCancelled,
    CompletedToolThenCancel,
    StaleCancelEventThenCompletion,
    LateCancelledEventAfterNextTurn,
}

struct RaceEvidence {
    stop_reason: StopReason,
    terminal_state: TurnState,
    health: SessionHealth,
    cancel_calls: usize,
    approval_calls: usize,
    continuation_calls: usize,
    tool_updates: Vec<serde_json::Value>,
    cursor: u64,
    pending_permission: bool,
}

fn event(sequence: u64, event_type: &str, payload: &str) -> RuntimeEventSnapshot {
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

struct RaceWatcher {
    batches: Arc<Mutex<VecDeque<Vec<RuntimeEventSnapshot>>>>,
    turn_id: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl ZenEventWatcher for RaceWatcher {
    async fn next_batch(&mut self) -> Result<Vec<RuntimeEventSnapshot>, BridgeError> {
        let turn_id = loop {
            if let Some(turn_id) = self.turn_id.lock().unwrap().clone() {
                break turn_id;
            }
            tokio::task::yield_now().await;
        };
        let Some(batch) = self.batches.lock().unwrap().pop_front() else {
            std::future::pending::<()>().await;
            unreachable!();
        };
        let cancel_request_id = zen_agent_acp::cancel::stable_cancel_request_id("acp-1", &turn_id);
        Ok(batch
            .into_iter()
            .map(|mut event| {
                event.payload_json = event
                    .payload_json
                    .replace("TURN", &turn_id)
                    .replace("__CANCEL_REQUEST_ID__", &cancel_request_id);
                event
            })
            .collect())
    }
}

#[derive(Clone)]
struct RacePorts {
    registry: AcpSessionRegistry,
    batches: Arc<Mutex<VecDeque<Vec<RuntimeEventSnapshot>>>>,
    turn_id: Arc<Mutex<Option<String>>>,
    cancel_request_id: Arc<Mutex<Option<String>>>,
    cancel_calls: Arc<Mutex<usize>>,
    approval_calls: Arc<Mutex<usize>>,
    submit_calls: Arc<Mutex<usize>>,
    cancel_on_submit: bool,
    cancel_on_approval: bool,
}

impl RacePorts {
    async fn dispatch_cancel(&self) -> Result<(), BridgeError> {
        handle_cancel_notification("acp-1", &self.registry, self, Duration::from_secs(1)).await
    }
}

#[async_trait]
impl ZenSessionPort for RacePorts {
    async fn start_session(&self, _: PathBuf) -> Result<SessionSnapshot, BridgeError> {
        unreachable!()
    }

    async fn validate_session_resource_path(
        &self,
        _: &str,
        candidate: PathBuf,
    ) -> Result<ValidatedResourcePath, BridgeError> {
        Ok(ValidatedResourcePath {
            canonical_path: candidate,
        })
    }
}

#[async_trait]
impl ZenTurnPort for RacePorts {
    async fn establish_event_watcher(
        &self,
        _: &str,
        _: u64,
    ) -> Result<Box<dyn ZenEventWatcher>, BridgeError> {
        Ok(Box::new(RaceWatcher {
            batches: Arc::clone(&self.batches),
            turn_id: Arc::clone(&self.turn_id),
        }))
    }

    async fn submit_prompt_with_turn(
        &self,
        _: &str,
        turn_id: &str,
        _: String,
    ) -> Result<SubmitPromptSnapshot, BridgeError> {
        *self.submit_calls.lock().unwrap() += 1;
        *self.turn_id.lock().unwrap() = Some(turn_id.into());
        if self.cancel_on_submit {
            self.dispatch_cancel().await?;
        }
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
        *self.approval_calls.lock().unwrap() += 1;
        if self.cancel_on_approval {
            self.dispatch_cancel().await?;
        }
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
            request_id: input.request_id,
            effective_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
        })
    }

    async fn cancel_turn(&self, input: CancelTurnInput) -> Result<CancelTurnSnapshot, BridgeError> {
        *self.cancel_calls.lock().unwrap() += 1;
        *self.cancel_request_id.lock().unwrap() = Some(input.identity.cancel_request_id.clone());
        Ok(CancelTurnSnapshot {
            session_id: input.identity.zen_session_id,
            turn_id: input.identity.turn_id,
            outcome: CancelTurnOutcomeSnapshot::Accepted,
            terminal_state: None,
            last_event_sequence: 7,
        })
    }
}

#[derive(Default)]
struct RaceUpdates {
    updates: Mutex<Vec<serde_json::Value>>,
}

#[async_trait]
impl AcpUpdatePort for RaceUpdates {
    async fn send_update_acked(
        &self,
        _: &str,
        update: SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        let mut updates = self.updates.lock().unwrap();
        updates.push(serde_json::to_value(update).unwrap());
        Ok(WriteToken::new(updates.len() as u64))
    }
}

async fn execute_race(case: RaceCase) -> RaceEvidence {
    let registry = AcpSessionRegistry::new(1);
    registry
        .insert(AcpSessionState {
            acp_session_id: "acp-1".into(),
            zen_session_id: "zen-1".into(),
            authorization_root: PathBuf::from("E:/workspace"),
            working_directory: PathBuf::from("E:/workspace"),
            cursor: 7,
            health: SessionHealth::Ready,
            in_flight: None,
        })
        .await
        .unwrap();
    let (events, allow, cancel_on_submit, cancel_on_approval) = scenario(case);
    let ports = RacePorts {
        registry: registry.clone(),
        batches: Arc::new(Mutex::new(VecDeque::from([events]))),
        turn_id: Arc::new(Mutex::new(None)),
        cancel_request_id: Arc::new(Mutex::new(None)),
        cancel_calls: Arc::new(Mutex::new(0)),
        approval_calls: Arc::new(Mutex::new(0)),
        submit_calls: Arc::new(Mutex::new(0)),
        cancel_on_submit,
        cancel_on_approval,
    };
    let permission = if allow {
        support::permission::ScriptedPermissionPort::approve_once()
    } else {
        support::permission::ScriptedPermissionPort::reject_once()
    };
    let updates = RaceUpdates::default();
    let response = run_prompt_turn(
        "race-request".into(),
        PromptRequest::new(
            SessionId::new("acp-1"),
            vec![ContentBlock::Text(TextContent::new("prompt"))],
        ),
        &registry,
        &ports,
        &ports,
        &permission,
        &updates,
        TurnRuntimeConfig::new(Duration::from_secs(2)),
    )
    .await
    .unwrap();
    if matches!(
        case,
        RaceCase::CompletionThenLateCancel | RaceCase::DeniedThenLateCancel
    ) {
        ports.dispatch_cancel().await.unwrap();
    }
    let state = registry.get_by_acp("acp-1").await.unwrap();
    let terminal_state = match response.stop_reason {
        StopReason::EndTurn => TurnState::Completed,
        StopReason::Refusal => TurnState::Refused,
        StopReason::Cancelled => TurnState::Cancelled,
        ref other => panic!("unexpected stop reason {other:?}"),
    };
    let cancel_calls = *ports.cancel_calls.lock().unwrap();
    let approval_calls = *ports.approval_calls.lock().unwrap();
    let continuation_calls = ports.submit_calls.lock().unwrap().saturating_sub(1);
    let tool_updates = updates.updates.lock().unwrap().clone();
    let pending_permission = registry.pending_permission("acp-1").await.is_some();
    RaceEvidence {
        stop_reason: response.stop_reason,
        terminal_state,
        health: state.health,
        cancel_calls,
        approval_calls,
        continuation_calls,
        tool_updates,
        cursor: state.cursor,
        pending_permission,
    }
}

fn scenario(case: RaceCase) -> (Vec<RuntimeEventSnapshot>, bool, bool, bool) {
    let requested = event(
        8,
        "ToolCallRequested",
        r#"{"turn_id":"TURN","tool_call_id":"tool-1","tool_name":"shell"}"#,
    );
    let approval = event(
        9,
        "ApprovalRequired",
        r#"{"turn_id":"TURN","approval_request_id":"approval-1","tool_call_id":"tool-1"}"#,
    );
    let cancelled = |sequence| {
        event(
            sequence,
            "TurnCancelled",
            r#"{"session_id":"zen-1","turn_id":"TURN","cancel_request_id":"__CANCEL_REQUEST_ID__","terminal_outcome":"CANCELLED"}"#,
        )
    };
    match case {
        RaceCase::CompletionThenLateCancel => (
            vec![event(8, "AssistantTurnCompleted", r#"{"turn_id":"TURN"}"#)],
            false,
            false,
            false,
        ),
        RaceCase::DeniedThenLateCancel => (
            vec![
                requested,
                approval,
                event(
                    10,
                    "ApprovalResolved",
                    r#"{"turn_id":"TURN","approval_request_id":"approval-1","tool_call_id":"tool-1","decision":"DENIED"}"#,
                ),
            ],
            false,
            false,
            false,
        ),
        RaceCase::CancelThenAllowThenCancelled => (
            vec![
                requested,
                approval,
                event(
                    10,
                    "ApprovalResolved",
                    r#"{"turn_id":"TURN","approval_request_id":"approval-1","tool_call_id":"tool-1","decision":"APPROVED"}"#,
                ),
                cancelled(11),
            ],
            true,
            false,
            true,
        ),
        RaceCase::CancelThenRejectThenCancelled => (
            vec![
                requested,
                approval,
                event(
                    10,
                    "ApprovalResolved",
                    r#"{"turn_id":"TURN","approval_request_id":"approval-1","tool_call_id":"tool-1","decision":"DENIED"}"#,
                ),
                cancelled(11),
            ],
            false,
            false,
            true,
        ),
        RaceCase::CompletedToolThenCancel => (
            vec![
                event(
                    8,
                    "ToolCallCompleted",
                    r#"{"turn_id":"TURN","tool_call_id":"tool-1","tool_name":"shell","outcome":"SUCCEEDED","output_projection_json":"done"}"#,
                ),
                event(
                    9,
                    "ToolCallRequested",
                    r#"{"turn_id":"TURN","tool_call_id":"tool-2","tool_name":"shell"}"#,
                ),
                cancelled(10),
            ],
            false,
            true,
            false,
        ),
        RaceCase::StaleCancelEventThenCompletion => (
            vec![
                event(8, "SessionInfo", "{}"),
                event(9, "SessionInfo", "{}"),
                event(10, "SessionInfo", "{}"),
                event(
                    11,
                    "TurnCancelled",
                    r#"{"session_id":"zen-1","turn_id":"stale-turn","cancel_request_id":"stale-cancel","terminal_outcome":"CANCELLED"}"#,
                ),
                event(12, "AssistantTurnCompleted", r#"{"turn_id":"TURN"}"#),
            ],
            false,
            false,
            false,
        ),
        RaceCase::LateCancelledEventAfterNextTurn => (
            vec![
                event(
                    7,
                    "TurnCancelled",
                    r#"{"session_id":"zen-1","turn_id":"old-turn","cancel_request_id":"old-cancel","terminal_outcome":"CANCELLED"}"#,
                ),
                event(8, "AssistantTurnCompleted", r#"{"turn_id":"TURN"}"#),
            ],
            false,
            false,
            false,
        ),
    }
}

fn has_tool_update(evidence: &RaceEvidence, id: &str, status: &str) -> bool {
    evidence.tool_updates.iter().any(|update| {
        update["sessionUpdate"] == "tool_call_update"
            && update["toolCallId"] == id
            && update["status"] == status
    })
}

#[tokio::test]
async fn completion_first_keeps_end_turn_and_late_cancel_is_noop() {
    let evidence = execute_race(RaceCase::CompletionThenLateCancel).await;
    assert_eq!(evidence.stop_reason, StopReason::EndTurn);
    assert_eq!(evidence.terminal_state, TurnState::Completed);
    assert_eq!(evidence.health, SessionHealth::Ready);
    assert_eq!(evidence.cancel_calls, 0);
    assert_eq!(evidence.continuation_calls, 0);
}

#[tokio::test]
async fn deny_first_keeps_refusal_and_late_cancel_is_noop() {
    let evidence = execute_race(RaceCase::DeniedThenLateCancel).await;
    assert_eq!(evidence.stop_reason, StopReason::Refusal);
    assert_eq!(evidence.terminal_state, TurnState::Refused);
    assert_eq!(evidence.health, SessionHealth::Ready);
    assert_eq!(evidence.cancel_calls, 0);
    assert!(has_tool_update(&evidence, "tool-1", "failed"));
}

#[tokio::test]
async fn cancel_first_blocks_permission_allow_continuation() {
    let evidence = execute_race(RaceCase::CancelThenAllowThenCancelled).await;
    assert_eq!(evidence.stop_reason, StopReason::Cancelled);
    assert_eq!(evidence.terminal_state, TurnState::Cancelled);
    assert_eq!(evidence.health, SessionHealth::Ready);
    assert_eq!(evidence.cancel_calls, 1);
    assert_eq!(evidence.approval_calls, 1);
    assert_eq!(evidence.continuation_calls, 0);
    assert!(!evidence.pending_permission);
}

#[tokio::test]
async fn cancel_first_with_permission_reject_uses_service_terminal_winner() {
    let evidence = execute_race(RaceCase::CancelThenRejectThenCancelled).await;
    assert_eq!(evidence.stop_reason, StopReason::Cancelled);
    assert_eq!(evidence.terminal_state, TurnState::Cancelled);
    assert_eq!(evidence.health, SessionHealth::Ready);
    assert_eq!(evidence.cancel_calls, 1);
    assert_eq!(evidence.approval_calls, 1);
    assert!(!evidence.pending_permission);
}

#[tokio::test]
async fn completed_tool_is_preserved_when_cancel_wins_remaining_turn() {
    let evidence = execute_race(RaceCase::CompletedToolThenCancel).await;
    assert_eq!(evidence.stop_reason, StopReason::Cancelled);
    assert!(has_tool_update(&evidence, "tool-1", "completed"));
    assert!(!has_tool_update(&evidence, "tool-1", "failed"));
    assert!(has_tool_update(&evidence, "tool-2", "failed"));
}

#[tokio::test]
async fn stale_cancel_event_does_not_poison_current_turn() {
    let evidence = execute_race(RaceCase::StaleCancelEventThenCompletion).await;
    assert_eq!(evidence.stop_reason, StopReason::EndTurn);
    assert_eq!(evidence.terminal_state, TurnState::Completed);
    assert_eq!(evidence.cursor, 12);
    assert_eq!(evidence.health, SessionHealth::Ready);
}

#[tokio::test]
async fn late_cancelled_event_after_next_turn_is_duplicate_and_isolated() {
    let evidence = execute_race(RaceCase::LateCancelledEventAfterNextTurn).await;
    assert_eq!(evidence.stop_reason, StopReason::EndTurn);
    assert_eq!(evidence.cursor, 8);
    assert!(evidence.tool_updates.is_empty());
    assert_eq!(evidence.health, SessionHealth::Ready);
}

mod support;
