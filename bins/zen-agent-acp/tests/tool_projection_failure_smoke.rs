use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use agent_client_protocol::schema::v1::{
    ContentBlock, PromptRequest, PromptResponse, SessionId, SessionUpdate, StopReason, TextContent,
};
use async_trait::async_trait;
use zen_agent_acp::{
    error::{BridgeError, BridgeErrorKind},
    map::{
        events::map_zen_event,
        tool_calls::{
            map_terminal_projection_value, ToolFailureReason, ToolProjectionStatus,
            INVALID_OUTPUT_SUMMARY, OUTPUT_INVALID_CODE, TOOL_FAILURE_REASON_META_KEY,
        },
    },
    methods::session_prompt::{run_prompt_turn, AcpUpdatePort, WriteToken},
    session_runtime::{AcpSessionRegistry, AcpSessionState, SessionHealth},
    turn::TurnRuntimeConfig,
    zen_client::{ValidatedResourcePath, ZenEventWatcher, ZenSessionPort, ZenTurnPort},
};
use zen_agent_client::{
    ApprovalResponseSnapshot, RuntimeEventSnapshot, SessionSnapshot, SubmitPromptSnapshot,
};

static TRACE_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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

struct FailureWatcher {
    batches: Arc<Mutex<VecDeque<Vec<RuntimeEventSnapshot>>>>,
    turn_id: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl ZenEventWatcher for FailureWatcher {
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
struct FailurePorts {
    batches: Arc<Mutex<VecDeque<Vec<RuntimeEventSnapshot>>>>,
    turn_id: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl ZenSessionPort for FailurePorts {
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
impl ZenTurnPort for FailurePorts {
    async fn establish_event_watcher(
        &self,
        _: &str,
        _: u64,
    ) -> Result<Box<dyn ZenEventWatcher>, BridgeError> {
        Ok(Box::new(FailureWatcher {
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
        _: zen_agent_acp::zen_client::ApprovalDecisionInput,
    ) -> Result<ApprovalResponseSnapshot, BridgeError> {
        unreachable!()
    }

    async fn cancel_turn(
        &self,
        _: zen_agent_acp::cancel::CancelTurnInput,
    ) -> Result<zen_agent_client::CancelTurnSnapshot, BridgeError> {
        unreachable!("projection fixture does not cancel")
    }
}

#[derive(Default)]
struct PromptUpdates {
    updates: Mutex<Vec<SessionUpdate>>,
}

#[async_trait]
impl AcpUpdatePort for PromptUpdates {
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

async fn run_failure_batches(
    batches: Vec<Vec<RuntimeEventSnapshot>>,
    updates: &dyn AcpUpdatePort,
) -> (Result<PromptResponse, BridgeError>, AcpSessionRegistry) {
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
    let ports = FailurePorts {
        batches: Arc::new(Mutex::new(batches.into_iter().collect())),
        turn_id: Arc::new(Mutex::new(None)),
    };
    let result = run_prompt_turn(
        "projection-failure".into(),
        PromptRequest::new(
            SessionId::new("acp-1"),
            vec![ContentBlock::Text(TextContent::new("prompt"))],
        ),
        &registry,
        &ports,
        &ports,
        &support::permission::ScriptedPermissionPort::reject_once(),
        updates,
        TurnRuntimeConfig::new(Duration::from_secs(2)),
    )
    .await;
    (result, registry)
}

#[test]
fn malformed_tool_payload_uses_projection_invalid_event_code() {
    let error = map_zen_event(
        &runtime_event(8, "ToolCallStarted", "not-json-secret"),
        "turn-1",
    )
    .unwrap_err();
    assert_eq!(error.public_code(), "acp.tool_projection.invalid_event");
}

#[test]
fn invalid_projection_becomes_fixed_failed_summary_without_raw_value() {
    let terminal = map_terminal_projection_value(
        "SUCCEEDED",
        Some(&serde_json::json!({"secret": "SECRET_OUTPUT_BAIT"})),
    );
    assert_eq!(terminal.status, ToolProjectionStatus::Failed);
    assert_eq!(terminal.failure_reason, Some(ToolFailureReason::Failed));
    assert_eq!(terminal.output_summary, INVALID_OUTPUT_SUMMARY);
    assert_eq!(terminal.diagnostic_reason, Some(OUTPUT_INVALID_CODE));
    assert!(!terminal.output_summary.contains("SECRET_OUTPUT_BAIT"));
}

#[test]
fn missing_or_null_projection_keeps_legacy_unavailable_behavior() {
    let missing = map_terminal_projection_value("SUCCEEDED", None);
    let null = map_terminal_projection_value("SUCCEEDED", Some(&serde_json::Value::Null));
    assert_eq!(missing.status, ToolProjectionStatus::Completed);
    assert_eq!(null.status, ToolProjectionStatus::Completed);
    assert_eq!(missing.output_summary, null.output_summary);
    assert_eq!(missing.diagnostic_reason, None);
}

#[test]
fn diagnostic_formatter_accepts_only_bounded_fields() {
    let line = zen_agent_acp::session_runtime::format_tool_projection_diagnostic(
        "acp.tool_projection.invalid_transition",
        8,
        "ToolCallStarted",
        42,
        false,
    );
    assert!(line.contains("acp.tool_projection.invalid_transition"));
    assert!(line.contains("sequence=8"));
    assert!(!line.contains("SECRET_COMMAND"));
    assert!(!line.contains("SECRET_PATH"));
    assert!(!line.contains("SECRET_OUTPUT"));
}

#[tokio::test]
async fn quarantine_preserves_specific_projection_reason_and_blocks_new_turn() {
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
    registry
        .quarantine_session("acp-1", "acp.tool_projection.invalid_transition")
        .await
        .unwrap();
    let state = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(
        state.health,
        SessionHealth::Quarantined {
            reason_code: "acp.tool_projection.invalid_transition"
        }
    );
    let error = registry
        .begin_turn(
            "acp-1",
            zen_agent_acp::turn::InFlightTurn::new(
                "request-1".into(),
                "turn-1".into(),
                7,
                std::time::Duration::from_secs(1),
            ),
        )
        .await
        .unwrap_err();
    assert_eq!(error.kind(), BridgeErrorKind::Quarantined);
}

async fn assert_fatal_case(
    events: Vec<RuntimeEventSnapshot>,
    expected_code: &'static str,
    expected_updates: usize,
    expected_sequence: u64,
    expected_event_kind: &'static str,
) {
    let updates = PromptUpdates::default();
    let (result, registry) = run_failure_batches(vec![events], &updates).await;
    assert_eq!(result.unwrap_err().public_code(), expected_code);
    let state = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(
        state.health,
        SessionHealth::Quarantined {
            reason_code: expected_code,
        }
    );
    assert_eq!(updates.updates.lock().unwrap().len(), expected_updates);
    let diagnostic = registry.tool_projection_diagnostics().await;
    assert_eq!(diagnostic.failure_count, 1);
    assert_eq!(diagnostic.last_reason_code, Some(expected_code));
    assert_eq!(diagnostic.last_sequence, Some(expected_sequence));
    assert_eq!(diagnostic.last_event_kind, Some(expected_event_kind));
    assert!(diagnostic.last_projection_bytes > 0);
    assert!(!diagnostic.last_truncated);
}

#[tokio::test(flavor = "current_thread")]
async fn prompt_level_fatal_projection_matrix_preserves_exact_codes() {
    let _trace_guard = TRACE_TEST_LOCK.lock().await;
    let invalid = [
        r#"{"turn_id":"","tool_call_id":"call-1","tool_name":"shell"}"#,
        r#"{"turn_id":"TURN","tool_call_id":"","tool_name":"shell"}"#,
        r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":""}"#,
    ];
    for payload in invalid {
        assert_fatal_case(
            vec![runtime_event(8, "ToolCallRequested", payload)],
            "acp.tool_projection.invalid_event",
            0,
            8,
            "ToolCallRequested",
        )
        .await;
    }

    assert_fatal_case(
        vec![
            runtime_event(
                8,
                "ToolCallRequested",
                r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell"}"#,
            ),
            runtime_event(
                9,
                "ToolCallStarted",
                r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"other"}"#,
            ),
        ],
        "acp.tool_projection.invalid_transition",
        1,
        9,
        "ToolCallStarted",
    )
    .await;

    for second in [
        r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell"}"#,
        r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell","outcome":"FAILED","output_projection_json":"failed"}"#,
    ] {
        let second_kind = if second.contains("outcome") {
            "ToolCallCompleted"
        } else {
            "ToolCallStarted"
        };
        assert_fatal_case(
            vec![
                runtime_event(
                    8,
                    "ToolCallCompleted",
                    r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell","outcome":"SUCCEEDED","output_projection_json":"done"}"#,
                ),
                runtime_event(9, second_kind, second),
            ],
            "acp.tool_projection.invalid_transition",
            2,
            9,
            second_kind,
        )
        .await;
    }

    let over_limit = (0..129)
        .map(|index| {
            runtime_event(
                8 + index,
                "ToolCallRequested",
                &format!(
                    r#"{{"turn_id":"TURN","tool_call_id":"call-{index}","tool_name":"shell"}}"#
                ),
            )
        })
        .collect::<Vec<_>>();
    let last_sequence = over_limit.last().unwrap().sequence_no;
    assert_fatal_case(
        over_limit,
        "acp.tool_projection.limit_exceeded",
        128,
        last_sequence,
        "ToolCallRequested",
    )
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn wrong_turn_is_counted_but_does_not_enter_ledger_or_quarantine() {
    let updates = PromptUpdates::default();
    let (result, registry) = run_failure_batches(
        vec![vec![
            runtime_event(
                8,
                "ToolCallCompleted",
                r#"{"turn_id":"OTHER","tool_call_id":"SECRET_ID","tool_name":"SECRET_COMMAND","outcome":"SUCCEEDED","output_projection_json":"SECRET_OUTPUT"}"#,
            ),
            runtime_event(9, "AssistantTurnCompleted", r#"{"turn_id":"TURN"}"#),
        ]],
        &updates,
    )
    .await;
    assert_eq!(result.unwrap().stop_reason, StopReason::EndTurn);
    assert!(updates.updates.lock().unwrap().is_empty());
    let state = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(state.health, SessionHealth::Ready);
    assert_eq!(state.in_flight, None);
    let diagnostic = registry.tool_projection_diagnostics().await;
    assert_eq!(diagnostic.wrong_turn_count, 1);
    assert_eq!(diagnostic.failure_count, 0);
}

#[derive(Clone, Default)]
struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for SharedBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test(flavor = "current_thread")]
async fn prompt_failure_stderr_contains_only_bounded_fields() {
    let _trace_guard = TRACE_TEST_LOCK.lock().await;
    let buffer = SharedBuffer::default();
    let make_writer = {
        let buffer = buffer.clone();
        move || buffer.clone()
    };
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(make_writer)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let updates = PromptUpdates::default();
    let (result, _) = run_failure_batches(
        vec![vec![
            runtime_event(
                8,
                "ToolCallRequested",
                r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell"}"#,
            ),
            runtime_event(
                9,
                "ToolCallStarted",
                r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"SECRET_COMMAND Remove-Item C:\token.txt SECRET_OUTPUT"}"#,
            ),
        ]],
        &updates,
    )
    .await;
    assert_eq!(
        result.unwrap_err().public_code(),
        "acp.tool_projection.invalid_transition"
    );
    drop(_guard);
    let captured = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    assert!(captured.contains("acp.tool_projection.invalid_transition"));
    assert!(captured.contains("sequence=9"));
    assert!(captured.contains("event_kind=\"ToolCallStarted\""));
    for bait in [
        "SECRET_COMMAND",
        "Remove-Item",
        "token.txt",
        "SECRET_OUTPUT",
        "payload_json",
    ] {
        assert!(!captured.contains(bait), "stderr leaked {bait}: {captured}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn invalid_output_emits_fixed_failed_update_and_safe_diagnostic() {
    let _trace_guard = TRACE_TEST_LOCK.lock().await;
    let buffer = SharedBuffer::default();
    let make_writer = {
        let buffer = buffer.clone();
        move || buffer.clone()
    };
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(make_writer)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let updates = PromptUpdates::default();
    let (result, registry) = run_failure_batches(
        vec![vec![
            runtime_event(
                8,
                "ToolCallCompleted",
                r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell","outcome":"SUCCEEDED","output_projection_json":{"secret":"SECRET_OUTPUT_BAIT"}}"#,
            ),
            runtime_event(9, "AssistantTurnCompleted", r#"{"turn_id":"TURN"}"#),
        ]],
        &updates,
    )
    .await;
    assert_eq!(result.unwrap().stop_reason, StopReason::EndTurn);

    let values = updates
        .updates
        .lock()
        .unwrap()
        .iter()
        .map(|update| serde_json::to_value(update).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(values.len(), 2);
    assert_eq!(values[0]["sessionUpdate"], "tool_call");
    assert_eq!(values[1]["sessionUpdate"], "tool_call_update");
    assert_eq!(values[1]["status"], "failed");
    assert_eq!(
        values[1]["_meta"][TOOL_FAILURE_REASON_META_KEY],
        serde_json::json!("failed")
    );
    assert_eq!(
        values[1]["content"][0]["content"]["text"],
        serde_json::json!(INVALID_OUTPUT_SUMMARY)
    );
    assert!(!serde_json::to_string(&values)
        .unwrap()
        .contains("SECRET_OUTPUT_BAIT"));

    let state = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(state.health, SessionHealth::Ready);
    assert_eq!(state.in_flight, None);
    let diagnostic = registry.tool_projection_diagnostics().await;
    assert_eq!(diagnostic.failure_count, 1);
    assert_eq!(diagnostic.last_reason_code, Some(OUTPUT_INVALID_CODE));
    assert_eq!(diagnostic.last_sequence, Some(8));
    assert_eq!(diagnostic.last_event_kind, Some("ToolCallCompleted"));

    drop(_guard);
    let captured = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    assert!(captured.contains(OUTPUT_INVALID_CODE));
    assert!(captured.contains("sequence=8"));
    assert!(!captured.contains("SECRET_OUTPUT_BAIT"));
}

#[derive(Default)]
struct FailingUpdates {
    attempts: AtomicUsize,
}

#[async_trait]
impl AcpUpdatePort for FailingUpdates {
    async fn send_update_acked(
        &self,
        _: &str,
        _: SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        Err(BridgeError::new(
            BridgeErrorKind::TransportClosed,
            "acp.writer.failed",
        ))
    }
}

#[tokio::test(flavor = "current_thread")]
async fn writer_failure_preserves_exact_quarantine_and_does_not_retry() {
    let updates = FailingUpdates::default();
    let (result, registry) = run_failure_batches(
        vec![vec![runtime_event(
            8,
            "ToolCallRequested",
            r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell"}"#,
        )]],
        &updates,
    )
    .await;
    assert_eq!(result.unwrap_err().public_code(), "acp.writer.failed");
    assert_eq!(updates.attempts.load(Ordering::SeqCst), 1);
    let state = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(
        state.health,
        SessionHealth::Quarantined {
            reason_code: "acp.writer.failed",
        }
    );
    assert_eq!(
        registry.tool_projection_diagnostics().await.failure_count,
        0
    );
}
mod support;
