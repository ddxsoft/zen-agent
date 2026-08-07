use std::{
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
    error::{BridgeError, BridgeErrorKind},
    methods::session_prompt::{run_prompt_turn, AcpUpdatePort, WriteToken},
    session_runtime::{AcpSessionRegistry, AcpSessionState, SessionHealth},
    turn::TurnRuntimeConfig,
    zen_client::{ValidatedResourcePath, ZenEventWatcher, ZenSessionPort, ZenTurnPort},
};
use zen_agent_client::{
    ApprovalResponseSnapshot, RuntimeEventSnapshot, SessionSnapshot, SubmitPromptSnapshot,
};

fn delta_event(sequence: u64) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "zen-1".into(),
        sequence_no: sequence,
        event_type: "AssistantDelta".into(),
        payload_json: r#"{"turn_id":"TURN","delta_text":"x"}"#.into(),
        recorded_at: String::new(),
        requested_after_sequence_no: 0,
        latest_sequence_no: sequence,
        replay_kind: String::new(),
        stream_terminal: false,
    }
}

fn completed_event(sequence: u64) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "zen-1".into(),
        sequence_no: sequence,
        event_type: "AssistantTurnCompleted".into(),
        payload_json: r#"{"turn_id":"TURN"}"#.into(),
        recorded_at: String::new(),
        requested_after_sequence_no: 0,
        latest_sequence_no: sequence,
        replay_kind: String::new(),
        stream_terminal: false,
    }
}

async fn ready_registry() -> AcpSessionRegistry {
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
        .expect("insert session");
    registry
}

struct FakeWatcher {
    batches: Vec<Vec<RuntimeEventSnapshot>>,
    turn_id: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl ZenEventWatcher for FakeWatcher {
    async fn next_batch(&mut self) -> Result<Vec<RuntimeEventSnapshot>, BridgeError> {
        while self.turn_id.lock().unwrap().is_none() {
            tokio::task::yield_now().await;
        }
        if self.batches.is_empty() {
            std::future::pending().await
        } else {
            let turn_id = self.turn_id.lock().unwrap().clone().unwrap();
            Ok(self
                .batches
                .remove(0)
                .into_iter()
                .map(|mut event| {
                    event.payload_json = event.payload_json.replace("TURN", &turn_id);
                    event
                })
                .collect())
        }
    }
}

#[derive(Clone)]
struct FakePorts {
    turn_id: Arc<Mutex<Option<String>>>,
    batches: Arc<Mutex<Option<Vec<Vec<RuntimeEventSnapshot>>>>>,
    delay_submit: Option<Arc<Notify>>,
}

#[async_trait]
impl ZenSessionPort for FakePorts {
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
impl ZenTurnPort for FakePorts {
    async fn establish_event_watcher(
        &self,
        _: &str,
        _: u64,
    ) -> Result<Box<dyn ZenEventWatcher>, BridgeError> {
        Ok(Box::new(FakeWatcher {
            batches: self.batches.lock().unwrap().take().unwrap(),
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
        if let Some(delay) = &self.delay_submit {
            delay.notified().await;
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
            task_lifecycle_state: "PLANNED".into(),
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
        unreachable!("overflow fixture does not cancel")
    }
}

#[derive(Default)]
struct RecordingUpdates {
    updates: Mutex<Vec<SessionUpdate>>,
}

#[async_trait]
impl AcpUpdatePort for RecordingUpdates {
    async fn send_update_acked(
        &self,
        _: &str,
        update: SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        let mut updates = self.updates.lock().unwrap();
        updates.push(update);
        Ok(WriteToken::new(updates.len() as u64))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delayed_submit_overflows_default_prebuffer() {
    let config = TurnRuntimeConfig::new(Duration::from_secs(10));
    assert_eq!(config.prebuffer_max_events, 128);
    assert_eq!(config.prebuffer_max_bytes, 1024 * 1024);

    let registry = ready_registry().await;

    let flood: Vec<RuntimeEventSnapshot> = (8..8 + 129).map(delta_event).collect();
    let delay_submit = Arc::new(Notify::new());
    let ports = FakePorts {
        turn_id: Arc::new(Mutex::new(None)),
        batches: Arc::new(Mutex::new(Some(vec![flood]))),
        delay_submit: Some(Arc::clone(&delay_submit)),
    };
    let updates = RecordingUpdates::default();
    let request = PromptRequest::new(
        SessionId::new("acp-1"),
        vec![ContentBlock::Text(TextContent::new("flood before ack"))],
    );

    let error = run_prompt_turn(
        "overflow-1".into(),
        request,
        &registry,
        &ports,
        &ports,
        &support::permission::ScriptedPermissionPort::reject_once(),
        &updates,
        config,
    )
    .await
    .expect_err("delayed submit must overflow default prebuffer");

    assert_eq!(error.kind(), BridgeErrorKind::Internal);
    assert_eq!(error.public_code(), "acp.event.prebuffer_overflow");
    delay_submit.notify_waiters();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn early_ack_survives_more_than_prebuffer_events() {
    let config = TurnRuntimeConfig::new(Duration::from_secs(10));
    assert_eq!(config.prebuffer_max_events, 128);
    assert_eq!(config.prebuffer_max_bytes, 1024 * 1024);

    let registry = ready_registry().await;

    let mut deltas: Vec<RuntimeEventSnapshot> = (8..8 + 150).map(delta_event).collect();
    deltas.push(completed_event(8 + 150));
    // Deliver after early ack in multiple live batches so projection is sequential.
    let batch_a = deltas[..75].to_vec();
    let batch_b = deltas[75..].to_vec();

    let ports = FakePorts {
        turn_id: Arc::new(Mutex::new(None)),
        batches: Arc::new(Mutex::new(Some(vec![batch_a, batch_b]))),
        delay_submit: None,
    };
    let updates = RecordingUpdates::default();
    let request = PromptRequest::new(
        SessionId::new("acp-1"),
        vec![ContentBlock::Text(TextContent::new("early ack flood"))],
    );

    let response = run_prompt_turn(
        "early-ack-1".into(),
        request,
        &registry,
        &ports,
        &ports,
        &support::permission::ScriptedPermissionPort::reject_once(),
        &updates,
        config,
    )
    .await
    .expect("early-ack path must not hit prebuffer overflow");

    assert_eq!(response.stop_reason, StopReason::EndTurn);
    let recorded = updates.updates.lock().unwrap();
    assert!(
        recorded.len() >= 150,
        "expected live projection of high event volume, got {}",
        recorded.len()
    );
}

mod support;
