use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use agent_client_protocol::schema::v1::{
    CancelNotification, PermissionOption, PermissionOptionKind, PromptResponse,
    RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse, SessionId,
    SessionNotification, SessionUpdate, StopReason, ToolCallStatus, ToolCallUpdate,
    ToolCallUpdateFields,
};
use agent_client_protocol::ByteStreams;
use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};
use zen_agent_acp::{
    config::AcpBridgeConfig,
    connection::{run_connection, AcpConnectionDeps},
    error::BridgeError,
    map::tool_calls::{
        map_projection_action, ToolFailureReason, ToolProjectionStatus, TOOL_OUTPUT_MAX_BYTES,
    },
    tool_projection::ProjectionAction,
    zen_client::{ValidatedResourcePath, ZenEventWatcher, ZenSessionPort, ZenTurnPort},
};
use zen_agent_client::{
    ApprovalResponseSnapshot, RuntimeEventSnapshot, SessionSnapshot, SubmitPromptSnapshot,
};

const INITIALIZE: &str = include_str!("fixtures/grok_build_v0_10_4/initialize_string_id.jsonl");
const ESCAPED_NEW: &str = include_str!("fixtures/grok_build_v0_10_4/escaped_slash_methods.jsonl");
const GROK_TOOL_UPDATES: &str = include_str!("fixtures/grok_build_v0_10_4/tool_updates.jsonl");
const ACP_V1_TOOL_UPDATES: &str = include_str!("fixtures/acp_v1_tool_calls/tool_updates.jsonl");
const ACP_V1_NOTIFICATION_ORDER: &str =
    include_str!("fixtures/acp_v1_tool_calls/notification_before_response.jsonl");
const ACP_V1_PERMISSION_ALLOW: &str =
    include_str!("fixtures/acp_v1_permission_cancel/permission_allow.jsonl");
const ACP_V1_PERMISSION_REJECT: &str =
    include_str!("fixtures/acp_v1_permission_cancel/permission_reject.jsonl");
const ACP_V1_CANCEL: &str = include_str!("fixtures/acp_v1_permission_cancel/cancel.jsonl");

fn jsonl_values(input: &str) -> Vec<Value> {
    input
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("valid JSONL fixture"))
        .collect()
}

fn mapped_tool(action: ProjectionAction) -> SessionUpdate {
    map_projection_action(action)
        .expect("valid official mapping")
        .expect("physical update")
}

fn permission_exchange(option_id: &str) -> Vec<Value> {
    let request = RequestPermissionRequest::new(
        "session-fixture",
        ToolCallUpdate::new(
            "call-fixture",
            ToolCallUpdateFields::new().status(ToolCallStatus::Pending),
        ),
        vec![
            PermissionOption::new("allow_once", "Allow once", PermissionOptionKind::AllowOnce),
            PermissionOption::new(
                "reject_once",
                "Reject once",
                PermissionOptionKind::RejectOnce,
            ),
        ],
    );
    let response = RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
        agent_client_protocol::schema::v1::SelectedPermissionOutcome::new(option_id.to_owned()),
    ));
    vec![
        json!({"jsonrpc": "2.0", "id": "permission-fixture", "method": "session/request_permission", "params": request}),
        json!({"jsonrpc": "2.0", "id": "permission-fixture", "result": response}),
    ]
}

fn event(sequence_no: u64, event_type: &str, payload_json: String) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "zen-compat".into(),
        sequence_no,
        event_type: event_type.into(),
        payload_json,
        recorded_at: String::new(),
        requested_after_sequence_no: 1,
        latest_sequence_no: sequence_no,
        replay_kind: String::new(),
        stream_terminal: false,
    }
}

struct CompatWatcher {
    turn_id: Arc<Mutex<Option<String>>>,
    batch: usize,
}

#[async_trait]
impl ZenEventWatcher for CompatWatcher {
    async fn next_batch(&mut self) -> Result<Vec<RuntimeEventSnapshot>, BridgeError> {
        let turn_id = loop {
            if let Some(turn_id) = self.turn_id.lock().expect("turn lock").clone() {
                break turn_id;
            }
            tokio::task::yield_now().await;
        };
        self.batch += 1;
        match self.batch {
            1 => Ok(vec![event(
                2,
                "AssistantDelta",
                json!({"turn_id": turn_id, "delta_text": "fixture-ok"}).to_string(),
            )]),
            2 => Ok(vec![event(
                3,
                "AssistantTurnCompleted",
                json!({"turn_id": turn_id}).to_string(),
            )]),
            _ => std::future::pending().await,
        }
    }
}

#[derive(Clone)]
struct CompatPorts {
    root: PathBuf,
    turn_id: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl ZenSessionPort for CompatPorts {
    async fn start_session(
        &self,
        working_directory: PathBuf,
    ) -> Result<SessionSnapshot, BridgeError> {
        Ok(SessionSnapshot {
            session_id: "zen-compat".into(),
            lifecycle_state: "IDLE".into(),
            workspace_id: "default".into(),
            runtime_event_count: 1,
            last_event_type: "SessionStarted".into(),
            authorization_root: self.root.clone(),
            working_directory,
        })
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
impl ZenTurnPort for CompatPorts {
    async fn establish_event_watcher(
        &self,
        _: &str,
        _: u64,
    ) -> Result<Box<dyn ZenEventWatcher>, BridgeError> {
        Ok(Box::new(CompatWatcher {
            turn_id: Arc::clone(&self.turn_id),
            batch: 0,
        }))
    }

    async fn submit_prompt_with_turn(
        &self,
        _: &str,
        turn_id: &str,
        _: String,
    ) -> Result<SubmitPromptSnapshot, BridgeError> {
        *self.turn_id.lock().expect("turn lock") = Some(turn_id.into());
        Ok(SubmitPromptSnapshot {
            session_id: "zen-compat".into(),
            turn_id: turn_id.into(),
            lifecycle_state: String::new(),
            workspace_id: String::new(),
            assistant_text: String::new(),
            runtime_event_count: 1,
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
        unreachable!("compatibility fixture does not request approval")
    }

    async fn cancel_turn(
        &self,
        _: zen_agent_acp::cancel::CancelTurnInput,
    ) -> Result<zen_agent_client::CancelTurnSnapshot, BridgeError> {
        unreachable!("compatibility fixture does not cancel")
    }
}

async fn send_raw(writer: &mut DuplexStream, line: &str) {
    writer
        .write_all(line.trim().as_bytes())
        .await
        .expect("write fixture");
    writer.write_all(b"\n").await.expect("write newline");
    writer.flush().await.expect("flush fixture");
}

async fn receive(reader: &mut BufReader<DuplexStream>) -> Value {
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line))
        .await
        .expect("response timeout")
        .expect("read response");
    serde_json::from_str(line.trim_end()).expect("stdout must contain only JSON-RPC")
}

#[test]
fn acp_v1_tool_updates_match_locked_sdk_wire_fixture() {
    let updates = vec![
        mapped_tool(ProjectionAction::EmitInitial {
            tool_call_id: "call-fixture".into(),
            title: "shell".into(),
        }),
        mapped_tool(ProjectionAction::EmitStatus {
            tool_call_id: "call-fixture".into(),
            status: ToolProjectionStatus::Pending,
            failure_reason: None,
            output_summary: None,
        }),
        mapped_tool(ProjectionAction::EmitStatus {
            tool_call_id: "call-fixture".into(),
            status: ToolProjectionStatus::InProgress,
            failure_reason: None,
            output_summary: None,
        }),
        mapped_tool(ProjectionAction::EmitStatus {
            tool_call_id: "call-fixture".into(),
            status: ToolProjectionStatus::Completed,
            failure_reason: None,
            output_summary: Some("fixture complete".into()),
        }),
        mapped_tool(ProjectionAction::EmitStatus {
            tool_call_id: "call-fixture".into(),
            status: ToolProjectionStatus::Failed,
            failure_reason: Some(ToolFailureReason::Denied),
            output_summary: Some("tool execution denied".into()),
        }),
    ];
    let actual = updates
        .into_iter()
        .map(|update| serde_json::to_value(update).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(actual, jsonl_values(ACP_V1_TOOL_UPDATES));
}

#[test]
fn acp_v1_tool_summary_limit_and_notification_order_are_stable() {
    let summary = "x".repeat(TOOL_OUTPUT_MAX_BYTES);
    let terminal = mapped_tool(ProjectionAction::EmitStatus {
        tool_call_id: "call-fixture".into(),
        status: ToolProjectionStatus::Completed,
        failure_reason: None,
        output_summary: Some(summary),
    });
    let terminal_value = serde_json::to_value(&terminal).unwrap();
    assert_eq!(
        terminal_value["content"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .len(),
        TOOL_OUTPUT_MAX_BYTES
    );
    assert!(!serde_json::to_string(&terminal_value)
        .unwrap()
        .contains("rawOutput"));

    let notification = json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": SessionNotification::new(
            SessionId::new("session-fixture"),
            mapped_tool(ProjectionAction::EmitInitial {
                tool_call_id: "call-fixture".into(),
                title: "shell".into(),
            }),
        ),
    });
    let response = json!({
        "jsonrpc": "2.0",
        "id": 9,
        "result": PromptResponse::new(StopReason::EndTurn),
    });
    assert_eq!(
        vec![notification, response],
        jsonl_values(ACP_V1_NOTIFICATION_ORDER)
    );
}

#[test]
fn acp_v1_permission_allow_and_reject_match_typed_wire() {
    assert_eq!(
        jsonl_values(ACP_V1_PERMISSION_ALLOW),
        permission_exchange("allow_once")
    );
    assert_eq!(
        jsonl_values(ACP_V1_PERMISSION_REJECT),
        permission_exchange("reject_once")
    );
}

#[test]
fn acp_v1_cancel_is_notification_before_cancelled_response() {
    let cancel = jsonl_values(ACP_V1_CANCEL);
    let expected = vec![
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": CancelNotification::new(SessionId::new("session-fixture"))}),
        json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": SessionNotification::new(
                SessionId::new("session-fixture"),
                mapped_tool(ProjectionAction::EmitStatus {
                    tool_call_id: "call-fixture".into(),
                    status: ToolProjectionStatus::Failed,
                    failure_reason: Some(ToolFailureReason::Cancelled),
                    output_summary: Some("tool execution cancelled".into()),
                }),
            ),
        }),
        json!({"jsonrpc": "2.0", "id": "prompt-fixture", "result": PromptResponse::new(StopReason::Cancelled)}),
    ];
    assert_eq!(cancel, expected);
    let serialized = serde_json::to_string(&cancel).unwrap();
    for forbidden in [
        "rawInput",
        "rawOutput",
        "credential",
        "authorizationRoot",
        "remember",
        "always",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "private field: {forbidden}"
        );
    }
}

#[test]
fn grok_tool_updates_are_standard_and_notification_first() {
    let messages = jsonl_values(GROK_TOOL_UPDATES);
    assert_eq!(messages.len(), 4);
    for message in &messages[..3] {
        assert_eq!(message["jsonrpc"], "2.0");
        assert_eq!(message["method"], "session/update");
        assert_eq!(message["params"]["sessionId"], "grok-session");
        assert_eq!(message["params"]["update"]["toolCallId"], "grok-call-1");
    }
    assert_eq!(
        messages[0]["params"]["update"]["sessionUpdate"],
        "tool_call"
    );
    assert_eq!(messages[1]["params"]["update"]["status"], "in_progress");
    assert_eq!(messages[2]["params"]["update"]["status"], "completed");
    assert_eq!(messages[3]["id"], 2);
    assert_eq!(messages[3]["result"]["stopReason"], "end_turn");

    let serialized = serde_json::to_string(&messages).unwrap();
    for forbidden in [
        "x.ai/",
        "xai.api_key",
        "AllowOnce",
        "request_permission",
        "rawInput",
        "rawOutput",
        "terminal",
        "locations",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "private field: {forbidden}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn production_connection_accepts_neutral_grok_build_wire_fixtures() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let root = std::env::current_dir().expect("absolute cwd");
            let ports = CompatPorts {
                root: root.clone(),
                turn_id: Arc::new(Mutex::new(None)),
            };
            let (mut input, server_reader) = tokio::io::duplex(64 * 1024);
            let (server_writer, output) = tokio::io::duplex(64 * 1024);
            let transport =
                ByteStreams::new(server_writer.compat_write(), server_reader.compat());
            let server_ports = ports.clone();
            let server = tokio::task::spawn_local(async move {
                run_connection(
                    transport,
                    AcpBridgeConfig {
                        endpoint: "http://127.0.0.1:1".into(),
                        prompt_timeout: Duration::from_secs(2),
                        writer_enqueue_timeout: Duration::from_secs(1),
                        shutdown_grace: Duration::from_secs(1),
                        max_sessions: 1,
                        max_in_flight_turns: 8,
                    },
                    AcpConnectionDeps {
                        sessions: Arc::new(server_ports.clone()),
                        turns: Arc::new(server_ports),
                    },
                )
                .await
                .expect("production connection")
            });
            let mut output = BufReader::new(output);

            send_raw(&mut input, INITIALIZE).await;
            let initialized = receive(&mut output).await;
            assert_eq!(
                initialized["id"],
                "7d8949d8-31c9-4d5d-80b6-c9c29b6771ac"
            );
            assert_eq!(initialized["result"]["protocolVersion"], 1);
            assert_eq!(
                initialized["result"]["agentInfo"]["name"],
                "zen-agent-acp"
            );

            let escaped_new = ESCAPED_NEW.replace(
                "__CWD__",
                &root.to_string_lossy().replace('\\', "\\\\"),
            );
            assert!(escaped_new.contains("session\\/new"));
            send_raw(&mut input, &escaped_new).await;
            let created = receive(&mut output).await;
            assert_eq!(created["id"], 1);
            let session_id = created["result"]["sessionId"]
                .as_str()
                .expect("session id");

            send_raw(
                &mut input,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "session/prompt",
                    "params": {
                        "sessionId": session_id,
                        "prompt": [{"type": "text", "text": "hello"}]
                    }
                })
                .to_string(),
            )
            .await;
            let mut saw_notification = false;
            loop {
                let message = receive(&mut output).await;
                if message["method"] == "session/update" {
                    saw_notification = true;
                    continue;
                }
                if message["id"] == 2 {
                    assert_eq!(message["result"]["stopReason"], "end_turn");
                    break;
                }
            }
            assert!(
                saw_notification,
                "notification must be allowed before final response"
            );

            send_raw(
                &mut input,
                r#"{"jsonrpc":"2.0","id":"4ebdf530-0b64-4b76-9be8-e77ad100c62a","method":"client/unsupported","params":{}}"#,
            )
            .await;
            let unsupported = receive(&mut output).await;
            assert_eq!(
                unsupported["id"],
                "4ebdf530-0b64-4b76-9be8-e77ad100c62a"
            );
            assert_eq!(unsupported["error"]["code"], -32601);

            server.abort();
        })
        .await;
}
