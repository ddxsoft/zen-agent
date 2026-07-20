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
use tokio::sync::Notify;
use zen_agent_acp::{
    error::BridgeError,
    methods::session_prompt::{run_prompt_turn, AcpUpdatePort, WriteToken},
    session_runtime::{AcpSessionRegistry, AcpSessionState, CancelStartOutcome, SessionHealth},
    turn::{InFlightTurn, TurnRuntimeConfig, TurnState},
    zen_client::{ValidatedResourcePath, ZenEventWatcher, ZenSessionPort, ZenTurnPort},
};
use zen_agent_client::{
    ApprovalResponseSnapshot, RuntimeEventSnapshot, SessionSnapshot, SubmitPromptSnapshot,
};

fn session() -> AcpSessionState {
    AcpSessionState {
        acp_session_id: "acp-1".into(),
        zen_session_id: "zen-1".into(),
        authorization_root: PathBuf::from("E:/workspace"),
        working_directory: PathBuf::from("E:/workspace"),
        cursor: 0,
        health: SessionHealth::Ready,
        in_flight: None,
    }
}

fn event(sequence_no: u64, event_type: &str, payload_json: &str) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "zen-1".into(),
        sequence_no,
        event_type: event_type.into(),
        payload_json: payload_json.into(),
        recorded_at: String::new(),
        requested_after_sequence_no: 0,
        latest_sequence_no: sequence_no,
        replay_kind: String::new(),
        stream_terminal: false,
    }
}

struct Watcher {
    batches: VecDeque<Vec<RuntimeEventSnapshot>>,
    turn_id: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl ZenEventWatcher for Watcher {
    async fn next_batch(&mut self) -> Result<Vec<RuntimeEventSnapshot>, BridgeError> {
        loop {
            if let Some(turn_id) = self.turn_id.lock().unwrap().clone() {
                if let Some(batch) = self.batches.pop_front() {
                    return Ok(batch
                        .into_iter()
                        .map(|mut event| {
                            event.payload_json = event.payload_json.replace("TURN", &turn_id);
                            event
                        })
                        .collect());
                }
            }
            tokio::task::yield_now().await;
        }
    }
}

#[derive(Clone)]
struct BlockingSubmit {
    turn_id: Arc<Mutex<Option<String>>>,
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl ZenSessionPort for BlockingSubmit {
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
impl ZenTurnPort for BlockingSubmit {
    async fn establish_event_watcher(
        &self,
        _: &str,
        _: u64,
    ) -> Result<Box<dyn ZenEventWatcher>, BridgeError> {
        Ok(Box::new(Watcher {
            batches: VecDeque::from([
                vec![event(
                    1,
                    "AssistantDelta",
                    r#"{"turn_id":"TURN","delta_text":"ok"}"#,
                )],
                vec![event(2, "AssistantTurnCompleted", r#"{"turn_id":"TURN"}"#)],
            ]),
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
        self.entered.notify_one();
        self.release.notified().await;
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
        _: zen_agent_acp::zen_client::ApprovalDecisionInput,
    ) -> Result<ApprovalResponseSnapshot, BridgeError> {
        unreachable!()
    }

    async fn cancel_turn(
        &self,
        _: zen_agent_acp::cancel::CancelTurnInput,
    ) -> Result<zen_agent_client::CancelTurnSnapshot, BridgeError> {
        unreachable!("cancel scaffold does not call the service yet")
    }
}

struct Updates;
#[async_trait]
impl AcpUpdatePort for Updates {
    async fn send_update_acked(
        &self,
        _: &str,
        _: SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        Ok(WriteToken::new(1))
    }
}

#[tokio::test]
async fn cancel_during_submit_preserves_the_real_completed_outcome() {
    let registry = AcpSessionRegistry::new(1);
    registry.insert(session()).await.unwrap();
    let ports = BlockingSubmit {
        turn_id: Arc::new(Mutex::new(None)),
        entered: Arc::new(Notify::new()),
        release: Arc::new(Notify::new()),
    };
    let task = tokio::spawn({
        let registry = registry.clone();
        let ports = ports.clone();
        async move {
            run_prompt_turn(
                "request-1".into(),
                PromptRequest::new(
                    SessionId::new("acp-1"),
                    vec![ContentBlock::Text(TextContent::new("hi"))],
                ),
                &registry,
                &ports,
                &ports,
                &support::permission::ScriptedPermissionPort::reject_once(),
                &Updates,
                TurnRuntimeConfig::new(Duration::from_secs(5)),
            )
            .await
        }
    });

    ports.entered.notified().await;
    assert!(matches!(
        registry.begin_cancel("acp-1").await.unwrap(),
        CancelStartOutcome::Dispatch(_)
    ));
    ports.release.notify_one();
    let response = task.await.unwrap().unwrap();
    assert_eq!(response.stop_reason, StopReason::EndTurn);
    let state = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(state.health, SessionHealth::Ready);
    assert!(state.in_flight.is_none());
}

#[tokio::test]
async fn cancel_during_denial_owns_one_identity_and_moves_to_cancel_requested() {
    let registry = AcpSessionRegistry::new(1);
    registry.insert(session()).await.unwrap();
    registry
        .begin_turn(
            "acp-1",
            InFlightTurn::new("request".into(), "turn".into(), 0, Duration::from_secs(5)),
        )
        .await
        .unwrap();
    assert!(registry.mark_submit_confirmed("acp-1").await.is_ok());
    assert!(registry
        .transition_turn("acp-1", TurnState::Streaming, TurnState::DenyingApproval)
        .await
        .unwrap());
    let identity = match registry.begin_cancel("acp-1").await.unwrap() {
        CancelStartOutcome::Dispatch(identity) => identity,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        registry.begin_cancel("acp-1").await.unwrap(),
        CancelStartOutcome::Duplicate(identity)
    );
    assert_eq!(
        registry
            .get_by_acp("acp-1")
            .await
            .unwrap()
            .in_flight
            .unwrap()
            .state,
        TurnState::CancelRequested
    );
}
mod support;
