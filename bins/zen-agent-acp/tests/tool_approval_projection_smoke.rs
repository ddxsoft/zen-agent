use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use agent_client_protocol::schema::v1::{
    ContentBlock, PromptRequest, SessionId, SessionUpdate, StopReason, TextContent, ToolCallStatus,
};
use async_trait::async_trait;
use zen_agent_acp::{
    approval_projection::{ApprovalCorrelation, ApprovalResolutionCoordinator, ResolutionAction},
    error::BridgeError,
    map::{
        events::ToolProjectionEvent,
        tool_calls::{ToolFailureReason, ToolProjectionStatus, APPROVAL_DENIED_SUMMARY},
    },
    methods::session_prompt::{run_prompt_turn, AcpUpdatePort, WriteToken},
    permission::{ApprovalResolution, PermissionDecision},
    session_runtime::{AcpSessionRegistry, AcpSessionState, SessionHealth},
    tool_projection::{ProjectionAction, ToolProjectionLedger},
    turn::TurnRuntimeConfig,
    zen_client::{ValidatedResourcePath, ZenEventWatcher, ZenSessionPort, ZenTurnPort},
};
use zen_agent_client::{
    ApprovalResponseSnapshot, RuntimeEventSnapshot, SessionSnapshot, SubmitPromptSnapshot,
};

fn correlation() -> ApprovalCorrelation {
    ApprovalCorrelation {
        approval_request_id: "approval-1".into(),
        turn_id: "turn-1".into(),
        tool_call_id: "tool-1".into(),
    }
}

fn requested(sequence: u64) -> ToolProjectionEvent {
    ToolProjectionEvent::Requested {
        sequence,
        turn_id: "turn-1".into(),
        tool_call_id: "tool-1".into(),
        title: "shell".into(),
    }
}

fn runtime_event(sequence: u64, event_type: &str, payload: &str) -> RuntimeEventSnapshot {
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

struct ScenarioWatcher {
    batches: Arc<Mutex<VecDeque<Vec<RuntimeEventSnapshot>>>>,
    turn_id: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl ZenEventWatcher for ScenarioWatcher {
    async fn next_batch(&mut self) -> Result<Vec<RuntimeEventSnapshot>, BridgeError> {
        while self.turn_id.lock().unwrap().is_none() {
            tokio::task::yield_now().await;
        }
        let turn_id = self.turn_id.lock().unwrap().clone().unwrap();
        let batch = self.batches.lock().unwrap().pop_front();
        let Some(batch) = batch else {
            std::future::pending::<()>().await;
            unreachable!();
        };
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
struct ScenarioPorts {
    batches: Arc<Mutex<VecDeque<Vec<RuntimeEventSnapshot>>>>,
    turn_id: Arc<Mutex<Option<String>>>,
    deny_calls: Arc<Mutex<usize>>,
}

#[async_trait]
impl ZenSessionPort for ScenarioPorts {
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
impl ZenTurnPort for ScenarioPorts {
    async fn establish_event_watcher(
        &self,
        _: &str,
        _: u64,
    ) -> Result<Box<dyn ZenEventWatcher>, BridgeError> {
        Ok(Box::new(ScenarioWatcher {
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

    async fn cancel_turn(
        &self,
        _: zen_agent_acp::cancel::CancelTurnInput,
    ) -> Result<zen_agent_client::CancelTurnSnapshot, BridgeError> {
        unreachable!("tool approval fixture does not cancel")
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
        self.updates.lock().unwrap().push(update);
        Ok(WriteToken::new(self.updates.lock().unwrap().len() as u64))
    }
}

fn approval_event_batch(extra: &[RuntimeEventSnapshot]) -> Vec<RuntimeEventSnapshot> {
    let mut events = vec![
        runtime_event(
            8,
            "ToolCallRequested",
            r#"{"turn_id":"TURN","tool_call_id":"tool-1","tool_name":"shell"}"#,
        ),
        runtime_event(
            9,
            "ApprovalRequired",
            r#"{"turn_id":"TURN","approval_request_id":"approval-1","tool_call_id":"tool-1"}"#,
        ),
    ];
    events.extend_from_slice(extra);
    events
}

fn approval_resolved(sequence: u64) -> RuntimeEventSnapshot {
    runtime_event(
        sequence,
        "ApprovalResolved",
        r#"{"turn_id":"TURN","approval_request_id":"approval-1","tool_call_id":"tool-1","decision":"DENIED"}"#,
    )
}

fn denied_completion(sequence: u64) -> RuntimeEventSnapshot {
    runtime_event(
        sequence,
        "ToolCallCompleted",
        r#"{"turn_id":"TURN","tool_call_id":"tool-1","tool_name":"shell","outcome":"DENIED","output_projection_json":"denied"}"#,
    )
}

async fn run_approval_scenario(
    batches: Vec<Vec<RuntimeEventSnapshot>>,
    config: TurnRuntimeConfig,
    updates: &RecordingUpdates,
) -> (
    Result<agent_client_protocol::schema::v1::PromptResponse, BridgeError>,
    AcpSessionRegistry,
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
    let ports = ScenarioPorts {
        batches: Arc::new(Mutex::new(batches.into_iter().collect())),
        turn_id: Arc::new(Mutex::new(None)),
        deny_calls: Arc::new(Mutex::new(0)),
    };
    let result = run_prompt_turn(
        "approval-request".into(),
        PromptRequest::new(
            SessionId::new("acp-1"),
            vec![ContentBlock::Text(TextContent::new("prompt"))],
        ),
        &registry,
        &ports,
        &ports,
        &support::permission::ScriptedPermissionPort::reject_once(),
        updates,
        config,
    )
    .await;
    (result, registry)
}

fn status_shapes(updates: &RecordingUpdates) -> Vec<(String, Option<String>)> {
    updates
        .updates
        .lock()
        .unwrap()
        .iter()
        .map(|update| {
            let value = serde_json::to_value(update).unwrap();
            (
                value["sessionUpdate"].as_str().unwrap().to_owned(),
                value
                    .get("status")
                    .and_then(|status| status.as_str())
                    .map(str::to_owned),
            )
        })
        .collect()
}

#[test]
fn resolved_requires_exact_correlation_and_terminal_ack_before_refusal() {
    let mut gate = ApprovalResolutionCoordinator::new_confirmed(
        correlation(),
        PermissionDecision::RejectOnce,
        tokio::time::Instant::now() + std::time::Duration::from_secs(1),
    );
    assert_eq!(
        gate.observe_resolved(
            "approval-1",
            "turn-1",
            "tool-1",
            ApprovalResolution::Denied,
            9,
        )
        .unwrap(),
        ResolutionAction::EmitDenied { sequence: 9 }
    );
    assert!(!gate.ready_to_refuse());
    gate.mark_synthetic_terminal_acked("tool-1").unwrap();
    assert!(gate.ready_to_refuse());
}

#[test]
fn completion_ack_and_deadline_each_open_the_same_single_terminal_gate() {
    let mut completion = ApprovalResolutionCoordinator::new_confirmed(
        correlation(),
        PermissionDecision::RejectOnce,
        tokio::time::Instant::now() + std::time::Duration::from_secs(1),
    );
    completion
        .observe_completion_acked("turn-1", "tool-1", true)
        .unwrap();
    assert!(completion.ready_to_refuse());

    let deadline = ApprovalResolutionCoordinator::new_confirmed(
        correlation(),
        PermissionDecision::RejectOnce,
        tokio::time::Instant::now(),
    );
    assert_eq!(
        deadline.on_deadline(10).unwrap(),
        ResolutionAction::EmitDenied { sequence: 10 }
    );
}

#[test]
fn mismatched_resolved_or_non_denied_completion_fails_closed() {
    let mut gate = ApprovalResolutionCoordinator::new_confirmed(
        correlation(),
        PermissionDecision::RejectOnce,
        tokio::time::Instant::now() + std::time::Duration::from_secs(1),
    );
    let resolved = gate
        .observe_resolved("other", "turn-1", "tool-1", ApprovalResolution::Denied, 9)
        .unwrap_err();
    assert_eq!(resolved.public_code(), "acp.permission.resolution_mismatch");
    let completion = gate
        .observe_completion_acked("turn-1", "tool-1", false)
        .unwrap_err();
    assert_eq!(
        completion.public_code(),
        "acp.permission.resolution_mismatch"
    );
}

#[test]
fn approved_resolution_resumes_only_for_an_approve_decision() {
    let gate = ApprovalResolutionCoordinator::new_confirmed(
        correlation(),
        PermissionDecision::ApproveOnce,
        tokio::time::Instant::now() + std::time::Duration::from_secs(1),
    );
    assert_eq!(
        gate.observe_resolved(
            "approval-1",
            "turn-1",
            "tool-1",
            ApprovalResolution::Approved,
            9,
        )
        .unwrap(),
        ResolutionAction::Resume,
    );
}

#[test]
fn ledger_can_synthesize_one_denied_terminal_for_an_existing_tool() {
    let mut ledger = ToolProjectionLedger::new("turn-1");
    ledger.observe(requested(8)).unwrap();
    let actions = ledger.terminalize_denied(9, "tool-1").unwrap();
    assert!(ledger.is_denied_terminal("tool-1"));
    assert_eq!(actions.len(), 1);
    assert!(matches!(
        &actions[0],
        ProjectionAction::EmitStatus {
            status: ToolProjectionStatus::Failed,
            failure_reason: Some(ToolFailureReason::Denied),
            output_summary: Some(summary),
            ..
        } if summary == APPROVAL_DENIED_SUMMARY
    ));
    let duplicate = ledger.terminalize_denied(10, "tool-1").unwrap();
    assert!(matches!(
        duplicate.as_slice(),
        [ProjectionAction::IgnoreDuplicate]
    ));
}

#[test]
fn ledger_rejects_synthetic_denied_for_missing_or_completed_tools() {
    let mut ledger = ToolProjectionLedger::new("turn-1");
    assert_eq!(
        ledger
            .terminalize_denied(1, "missing")
            .unwrap_err()
            .public_code(),
        "acp.tool_projection.invalid_transition"
    );
    ledger.observe(requested(8)).unwrap();
    ledger
        .observe(ToolProjectionEvent::Completed {
            sequence: 9,
            turn_id: "turn-1".into(),
            tool_call_id: "tool-1".into(),
            title: "shell".into(),
            terminal: zen_agent_acp::map::tool_calls::ToolTerminalProjection {
                status: ToolProjectionStatus::Completed,
                failure_reason: None,
                output_summary: "done".into(),
                diagnostic_reason: None,
            },
        })
        .unwrap();
    assert_eq!(
        ledger
            .terminalize_denied(10, "tool-1")
            .unwrap_err()
            .public_code(),
        "acp.tool_projection.invalid_transition"
    );
}

#[tokio::test]
async fn resolved_first_emits_one_failed_update_before_refusal() {
    let updates = RecordingUpdates::default();
    let (result, registry) = run_approval_scenario(
        vec![vec![
            runtime_event(
                8,
                "ToolCallRequested",
                r#"{"turn_id":"TURN","tool_call_id":"tool-1","tool_name":"shell"}"#,
            ),
            runtime_event(
                9,
                "ApprovalRequired",
                r#"{"turn_id":"TURN","approval_request_id":"approval-1","tool_call_id":"tool-1"}"#,
            ),
            approval_resolved(10),
            denied_completion(11),
        ]],
        TurnRuntimeConfig::new(Duration::from_secs(2)),
        &updates,
    )
    .await;

    assert_eq!(result.unwrap().stop_reason, StopReason::Refusal);
    assert_eq!(
        status_shapes(&updates),
        vec![
            ("tool_call".into(), None),
            ("tool_call_update".into(), Some("failed".into())),
        ]
    );
    assert_eq!(
        registry.shutdown_snapshot().await.pending_approvals.len(),
        0
    );
}

#[tokio::test]
async fn completion_first_reuses_service_denied_update_and_refuses_once() {
    let updates = RecordingUpdates::default();
    let (result, _) = run_approval_scenario(
        vec![vec![
            runtime_event(
                8,
                "ToolCallRequested",
                r#"{"turn_id":"TURN","tool_call_id":"tool-1","tool_name":"shell"}"#,
            ),
            runtime_event(
                9,
                "ApprovalRequired",
                r#"{"turn_id":"TURN","approval_request_id":"approval-1","tool_call_id":"tool-1"}"#,
            ),
            denied_completion(10),
            approval_resolved(11),
        ]],
        TurnRuntimeConfig::new(Duration::from_secs(2)),
        &updates,
    )
    .await;

    assert_eq!(result.unwrap().stop_reason, StopReason::Refusal);
    assert_eq!(
        status_shapes(&updates)
            .into_iter()
            .filter(|(_, status)| status.as_deref() == Some("failed"))
            .count(),
        1
    );
}

#[tokio::test]
async fn confirmed_deny_timeout_quarantines_without_a_fabricated_refusal() {
    let updates = RecordingUpdates::default();
    let config = TurnRuntimeConfig {
        approval_confirm_timeout: Duration::from_millis(25),
        ..TurnRuntimeConfig::new(Duration::from_secs(2))
    };
    let (result, registry) =
        run_approval_scenario(vec![approval_event_batch(&[]), vec![]], config, &updates).await;

    assert_eq!(
        result.unwrap_err().public_code(),
        "acp.permission.deny_event_timeout"
    );
    assert_eq!(
        registry.get_by_acp("acp-1").await.unwrap().health,
        SessionHealth::Quarantined {
            reason_code: "acp.permission.deny_event_timeout"
        }
    );
    assert_eq!(
        status_shapes(&updates)
            .into_iter()
            .filter(|(_, status)| status.as_deref() == Some("failed"))
            .count(),
        0
    );
}

struct BlockingDeniedUpdates {
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
}

#[async_trait]
impl AcpUpdatePort for BlockingDeniedUpdates {
    async fn send_update_acked(
        &self,
        _: &str,
        update: SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        if matches!(
            update,
            SessionUpdate::ToolCallUpdate(ref patch)
                if patch.fields.status == Some(ToolCallStatus::Failed)
        ) {
            self.entered.notify_one();
            self.release.notified().await;
        }
        Ok(WriteToken::new(1))
    }
}

#[tokio::test]
async fn denied_terminal_receipt_blocks_refusal_response() {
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
    let ports = ScenarioPorts {
        batches: Arc::new(Mutex::new(
            vec![approval_event_batch(&[approval_resolved(10)])]
                .into_iter()
                .collect(),
        )),
        turn_id: Arc::new(Mutex::new(None)),
        deny_calls: Arc::new(Mutex::new(0)),
    };
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let updates = Arc::new(BlockingDeniedUpdates {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let task = tokio::spawn({
        let registry = registry.clone();
        let ports = ports.clone();
        let updates = Arc::clone(&updates);
        async move {
            run_prompt_turn(
                "approval-request".into(),
                PromptRequest::new(
                    SessionId::new("acp-1"),
                    vec![ContentBlock::Text(TextContent::new("prompt"))],
                ),
                &registry,
                &ports,
                &ports,
                &support::permission::ScriptedPermissionPort::reject_once(),
                updates.as_ref(),
                TurnRuntimeConfig::new(Duration::from_secs(2)),
            )
            .await
        }
    });
    tokio::time::timeout(Duration::from_secs(1), entered.notified())
        .await
        .expect("denied terminal receipt was not entered");
    assert!(!task.is_finished());
    release.notify_one();
    assert_eq!(
        task.await.unwrap().unwrap().stop_reason,
        StopReason::Refusal
    );
}
mod support;
