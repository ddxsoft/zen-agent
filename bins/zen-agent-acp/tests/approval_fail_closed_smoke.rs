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

struct ApprovalWatcher {
    batches: VecDeque<Vec<RuntimeEventSnapshot>>,
    turn_id: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl ZenEventWatcher for ApprovalWatcher {
    async fn next_batch(&mut self) -> Result<Vec<RuntimeEventSnapshot>, BridgeError> {
        while self.turn_id.lock().unwrap().is_none() {
            tokio::task::yield_now().await;
        }
        let turn_id = self.turn_id.lock().unwrap().clone().unwrap();
        let batch = self
            .batches
            .pop_front()
            .unwrap_or_else(|| panic!("unexpected watcher read"));
        Ok(batch
            .into_iter()
            .map(|mut event| {
                event.payload_json = event.payload_json.replace("TURN", &turn_id);
                event
            })
            .collect())
    }
}

#[derive(Clone)]
struct ApprovalPorts {
    turn_id: Arc<Mutex<Option<String>>>,
    deny_results: Arc<Mutex<VecDeque<Result<ApprovalResponseSnapshot, BridgeError>>>>,
    deny_calls: Arc<Mutex<usize>>,
}

#[async_trait]
impl ZenSessionPort for ApprovalPorts {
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
impl ZenTurnPort for ApprovalPorts {
    async fn establish_event_watcher(
        &self,
        _: &str,
        _: u64,
    ) -> Result<Box<dyn ZenEventWatcher>, BridgeError> {
        Ok(Box::new(ApprovalWatcher {
            batches: VecDeque::from([
                vec![event(
                    8,
                    "ToolCallRequested",
                    r#"{"turn_id":"TURN","tool_call_id":"tool-1","tool_name":"shell"}"#,
                )],
                vec![event(
                    9,
                    "ApprovalRequired",
                    r#"{"turn_id":"TURN","approval_request_id":"approval-1","tool_call_id":"tool-1"}"#,
                )],
                vec![event(
                    10,
                    "ApprovalResolved",
                    r#"{"turn_id":"TURN","approval_request_id":"approval-1","tool_call_id":"tool-1","decision":"DENIED"}"#,
                )],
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
        input: zen_agent_acp::zen_client::ApprovalDecisionInput,
    ) -> Result<ApprovalResponseSnapshot, BridgeError> {
        *self.deny_calls.lock().unwrap() += 1;
        self.deny_results
            .lock()
            .unwrap()
            .pop_front()
            .unwrap()
            .map(|mut reply| {
                if reply.request_id == "preserve-mismatch" {
                    return reply;
                }
                reply.approval_request_id = input.approval_request_id;
                reply.approval_state = if input.decision == "approve" {
                    "APPROVED"
                } else {
                    "DENIED"
                }
                .into();
                reply.session_id = input.zen_session_id;
                reply.turn_id = input.turn_id;
                reply.tool_call_id = input.tool_call_id;
                reply.request_id = input.request_id;
                reply
            })
    }

    async fn cancel_turn(
        &self,
        _: zen_agent_acp::cancel::CancelTurnInput,
    ) -> Result<zen_agent_client::CancelTurnSnapshot, BridgeError> {
        unreachable!("approval fixture does not cancel")
    }
}

struct NoopUpdates;

#[async_trait]
impl AcpUpdatePort for NoopUpdates {
    async fn send_update_acked(
        &self,
        _: &str,
        _: SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        Ok(WriteToken::new(1))
    }
}

async fn run_with_deny_results(
    results: Vec<Result<ApprovalResponseSnapshot, BridgeError>>,
) -> (
    Result<StopReason, BridgeError>,
    usize,
    SessionHealth,
    Option<zen_agent_acp::permission::PermissionLifecycle>,
) {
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
    let ports = ApprovalPorts {
        turn_id: Arc::new(Mutex::new(None)),
        deny_results: Arc::new(Mutex::new(results.into())),
        deny_calls: Arc::new(Mutex::new(0)),
    };
    let response = run_prompt_turn(
        "request-1".into(),
        PromptRequest::new(
            SessionId::new("acp-1"),
            vec![ContentBlock::Text(TextContent::new("prompt"))],
        ),
        &registry,
        &ports,
        &ports,
        &support::permission::ScriptedPermissionPort::reject_once(),
        &NoopUpdates,
        TurnRuntimeConfig::new(Duration::from_secs(2)),
    )
    .await
    .map(|response| response.stop_reason);
    let calls = *ports.deny_calls.lock().unwrap();
    let health = registry.get_by_acp("acp-1").await.unwrap().health;
    let lifecycle = registry
        .pending_permission("acp-1")
        .await
        .map(|pending| pending.lifecycle);
    (response, calls, health, lifecycle)
}

fn denied() -> ApprovalResponseSnapshot {
    ApprovalResponseSnapshot {
        approval_request_id: "approval-1".into(),
        approval_state: "DENIED".into(),
        task_id: String::new(),
        task_lifecycle_state: String::new(),
        session_id: String::new(),
        turn_id: String::new(),
        tool_call_id: String::new(),
        request_id: String::new(),
        effective_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
    }
}

#[tokio::test]
async fn approval_refusal_requires_rpc_reply_and_exact_watcher_confirmation() {
    let (reason, calls, _, _) = run_with_deny_results(vec![Ok(denied())]).await;
    assert_eq!(reason.unwrap(), StopReason::Refusal);
    assert_eq!(calls, 1);
}

#[tokio::test]
async fn approval_retries_service_unavailable_exactly_once() {
    let (reason, calls, _, _) = run_with_deny_results(vec![
        Err(BridgeError::new(
            BridgeErrorKind::ServiceUnavailable,
            "zen.service.unavailable",
        )),
        Ok(denied()),
    ])
    .await;
    assert_eq!(reason.unwrap(), StopReason::Refusal);
    assert_eq!(calls, 2);
}

#[tokio::test]
async fn failed_denial_preserves_exact_quarantine_reason() {
    let (result, calls, health, _) = run_with_deny_results(vec![
        Err(BridgeError::new(
            BridgeErrorKind::ServiceUnavailable,
            "zen.service.unavailable",
        )),
        Err(BridgeError::new(
            BridgeErrorKind::ServiceUnavailable,
            "zen.service.unavailable",
        )),
    ])
    .await;
    assert_eq!(result.unwrap_err().public_code(), "zen.service.unavailable");
    assert_eq!(calls, 2);
    assert_eq!(
        health,
        SessionHealth::Quarantined {
            reason_code: "zen.service.unavailable"
        }
    );
}

#[tokio::test]
async fn mismatched_correlated_reply_is_not_marked_deny_confirmed() {
    let mut mismatch = denied();
    mismatch.request_id = "preserve-mismatch".into();
    let (result, calls, _, lifecycle) = run_with_deny_results(vec![Ok(mismatch)]).await;
    assert_eq!(
        result.unwrap_err().public_code(),
        "acp.permission.decision_unconfirmed"
    );
    assert_eq!(calls, 1);
    assert_ne!(
        lifecycle,
        Some(zen_agent_acp::permission::PermissionLifecycle::DeniedConfirmed)
    );
}
mod support;
