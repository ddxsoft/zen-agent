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
use uuid::{Uuid, Version};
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
    order: Arc<Mutex<Vec<&'static str>>>,
    turn_id: Arc<Mutex<Option<String>>>,
    batches: Arc<Mutex<Option<Vec<Vec<RuntimeEventSnapshot>>>>>,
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
        self.order.lock().unwrap().push("establish");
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
        self.order.lock().unwrap().push("submit");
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
        _: zen_agent_acp::zen_client::ApprovalDecisionInput,
    ) -> Result<ApprovalResponseSnapshot, BridgeError> {
        unreachable!()
    }

    async fn cancel_turn(
        &self,
        _: zen_agent_acp::cancel::CancelTurnInput,
    ) -> Result<zen_agent_client::CancelTurnSnapshot, BridgeError> {
        unreachable!("prompt fixture does not cancel")
    }
}

struct BlockingUpdates {
    updates: Arc<Mutex<Vec<SessionUpdate>>>,
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl AcpUpdatePort for BlockingUpdates {
    async fn send_update_acked(
        &self,
        _: &str,
        update: SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        self.updates.lock().unwrap().push(update);
        self.entered.notify_one();
        self.release.notified().await;
        Ok(WriteToken::new(1))
    }
}

#[tokio::test]
async fn prompt_establishes_before_submit_and_waits_for_update_ack_before_terminal() {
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
    let ports = FakePorts {
        order: Arc::new(Mutex::new(Vec::new())),
        turn_id: Arc::new(Mutex::new(None)),
        batches: Arc::new(Mutex::new(Some(vec![
            vec![event(
                8,
                "AssistantDelta",
                r#"{"turn_id":"TURN","delta_text":"hello"}"#,
            )],
            vec![event(9, "AssistantTurnCompleted", r#"{"turn_id":"TURN"}"#)],
        ]))),
    };
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let updates = Arc::new(BlockingUpdates {
        updates: Arc::new(Mutex::new(Vec::new())),
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let request = PromptRequest::new(
        SessionId::new("acp-1"),
        vec![ContentBlock::Text(TextContent::new("prompt"))],
    );

    let task = tokio::spawn({
        let registry = registry.clone();
        let ports = ports.clone();
        let updates = Arc::clone(&updates);
        async move {
            run_prompt_turn(
                "request-1".into(),
                request,
                &registry,
                &ports,
                &ports,
                &support::permission::ScriptedPermissionPort::reject_once(),
                updates.as_ref(),
                TurnRuntimeConfig::new(Duration::from_secs(5)),
            )
            .await
        }
    });
    entered.notified().await;
    assert!(
        !task.is_finished(),
        "terminal crossed the writer receipt barrier"
    );
    release.notify_one();
    let response = task.await.unwrap().unwrap();

    assert_eq!(response.stop_reason, StopReason::EndTurn);
    assert_eq!(&*ports.order.lock().unwrap(), &["establish", "submit"]);
    let recorded = updates.updates.lock().unwrap();
    let SessionUpdate::AgentMessageChunk(chunk) = &recorded[0] else {
        panic!("expected agent message chunk");
    };
    let ContentBlock::Text(text) = &chunk.content else {
        panic!("expected text content");
    };
    assert_eq!(text.text, "hello");
    assert_eq!(
        Uuid::parse_str(ports.turn_id.lock().unwrap().as_deref().unwrap())
            .unwrap()
            .get_version(),
        Some(Version::Random)
    );
}

#[tokio::test]
async fn prompt_unknown_session_fails_without_external_calls() {
    let registry = AcpSessionRegistry::new(1);
    let ports = FakePorts {
        order: Arc::new(Mutex::new(Vec::new())),
        turn_id: Arc::new(Mutex::new(None)),
        batches: Arc::new(Mutex::new(Some(Vec::new()))),
    };
    let updates = BlockingUpdates {
        updates: Arc::new(Mutex::new(Vec::new())),
        entered: Arc::new(Notify::new()),
        release: Arc::new(Notify::new()),
    };
    let error = run_prompt_turn(
        "request-1".into(),
        PromptRequest::new(
            SessionId::new("missing"),
            vec![ContentBlock::Text(TextContent::new("secret"))],
        ),
        &registry,
        &ports,
        &ports,
        &support::permission::ScriptedPermissionPort::reject_once(),
        &updates,
        TurnRuntimeConfig::new(Duration::from_millis(20)),
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind(), BridgeErrorKind::SessionNotFound);
    assert!(ports.order.lock().unwrap().is_empty());
}
mod support;
