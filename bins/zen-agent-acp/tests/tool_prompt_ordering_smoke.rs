include!("prompt_stream_smoke.rs");

use zen_agent_acp::turn::TurnState;

#[derive(Default)]
struct ToolRecordingUpdates {
    updates: Mutex<Vec<agent_client_protocol::schema::v1::SessionUpdate>>,
    next: std::sync::atomic::AtomicU64,
}

#[async_trait]
impl AcpUpdatePort for ToolRecordingUpdates {
    async fn send_update_acked(
        &self,
        _: &str,
        update: agent_client_protocol::schema::v1::SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        self.updates.lock().unwrap().push(update);
        Ok(WriteToken::new(
            self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst),
        ))
    }
}

async fn run_tool_batches(
    batches: Vec<Vec<RuntimeEventSnapshot>>,
) -> (
    Result<agent_client_protocol::schema::v1::PromptResponse, BridgeError>,
    Vec<agent_client_protocol::schema::v1::SessionUpdate>,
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
    let ports = FakePorts {
        order: Arc::new(Mutex::new(Vec::new())),
        turn_id: Arc::new(Mutex::new(None)),
        batches: Arc::new(Mutex::new(Some(batches))),
    };
    let updates = ToolRecordingUpdates::default();
    let result = run_prompt_turn(
        "request-tool".into(),
        PromptRequest::new(
            SessionId::new("acp-1"),
            vec![ContentBlock::Text(TextContent::new("prompt"))],
        ),
        &registry,
        &ports,
        &ports,
        &support::permission::ScriptedPermissionPort::reject_once(),
        &updates,
        TurnRuntimeConfig::new(Duration::from_secs(5)),
    )
    .await;
    let recorded = updates.updates.lock().unwrap().clone();
    (result, recorded, registry)
}

fn wire_shapes(
    updates: Vec<agent_client_protocol::schema::v1::SessionUpdate>,
) -> Vec<(String, Option<String>)> {
    updates
        .into_iter()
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

#[tokio::test]
async fn normal_tool_lifecycle_streams_pending_progress_terminal_before_end_turn() {
    let (result, updates, _) = run_tool_batches(vec![vec![
        event(
            8,
            "ToolCallRequested",
            r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell"}"#,
        ),
        event(
            9,
            "ToolCallStarted",
            r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell"}"#,
        ),
        event(
            10,
            "ToolCallCompleted",
            r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell","outcome":"SUCCEEDED","output_projection_json":"done"}"#,
        ),
        event(11, "AssistantTurnCompleted", r#"{"turn_id":"TURN"}"#),
    ]])
    .await;

    assert_eq!(result.unwrap().stop_reason, StopReason::EndTurn);
    assert_eq!(
        wire_shapes(updates),
        vec![
            ("tool_call".into(), None),
            ("tool_call_update".into(), Some("in_progress".into())),
            ("tool_call_update".into(), Some("completed".into())),
        ]
    );
}

#[tokio::test]
async fn first_seen_completion_is_pending_first_and_duplicates_are_silent() {
    let completed = r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell","outcome":"SUCCEEDED","output_projection_json":"done"}"#;
    let (result, updates, _) = run_tool_batches(vec![vec![
        event(8, "ToolCallCompleted", completed),
        event(9, "ToolCallCompleted", completed),
        event(10, "AssistantTurnCompleted", r#"{"turn_id":"TURN"}"#),
    ]])
    .await;

    assert_eq!(result.unwrap().stop_reason, StopReason::EndTurn);
    assert_eq!(
        wire_shapes(updates),
        vec![
            ("tool_call".into(), None),
            ("tool_call_update".into(), Some("completed".into())),
        ]
    );
}

#[tokio::test]
async fn nonterminal_ledger_rejects_completion_and_quarantines_session() {
    let (result, updates, registry) = run_tool_batches(vec![vec![
        event(
            8,
            "ToolCallRequested",
            r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell"}"#,
        ),
        event(9, "AssistantTurnCompleted", r#"{"turn_id":"TURN"}"#),
    ]])
    .await;

    assert_eq!(
        result.unwrap_err().public_code(),
        "acp.tool_projection.invalid_transition"
    );
    assert_eq!(wire_shapes(updates), vec![("tool_call".into(), None)]);
    assert_eq!(
        registry.get_by_acp("acp-1").await.unwrap().health,
        SessionHealth::Quarantined {
            reason_code: "acp.tool_projection.invalid_transition"
        }
    );
}

struct TerminalBlockingUpdates {
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl AcpUpdatePort for TerminalBlockingUpdates {
    async fn send_update_acked(
        &self,
        _: &str,
        update: agent_client_protocol::schema::v1::SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        if let agent_client_protocol::schema::v1::SessionUpdate::ToolCallUpdate(item) = update {
            if matches!(
                item.fields.status,
                Some(agent_client_protocol::schema::v1::ToolCallStatus::Completed)
            ) {
                self.entered.notify_one();
                self.release.notified().await;
            }
        }
        Ok(WriteToken::new(1))
    }
}

#[tokio::test]
async fn terminal_tool_ack_blocks_prompt_response() {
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
        batches: Arc::new(Mutex::new(Some(vec![vec![
            event(
                8,
                "ToolCallCompleted",
                r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell","outcome":"SUCCEEDED","output_projection_json":"done"}"#,
            ),
            event(9, "AssistantTurnCompleted", r#"{"turn_id":"TURN"}"#),
        ]]))),
    };
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let updates = Arc::new(TerminalBlockingUpdates {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let task = tokio::spawn({
        let registry = registry.clone();
        let ports = ports.clone();
        let updates = Arc::clone(&updates);
        async move {
            run_prompt_turn(
                "request-tool".into(),
                PromptRequest::new(
                    SessionId::new("acp-1"),
                    vec![ContentBlock::Text(TextContent::new("prompt"))],
                ),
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

    tokio::time::timeout(Duration::from_secs(1), entered.notified())
        .await
        .expect("terminal update was not observed");
    assert!(!task.is_finished());
    release.notify_one();
    assert_eq!(
        task.await.unwrap().unwrap().stop_reason,
        StopReason::EndTurn
    );
}

struct CancelFlowWatcher {
    identity: Arc<Mutex<Option<(String, String)>>>,
    batches: Vec<Vec<RuntimeEventSnapshot>>,
}

#[async_trait]
impl ZenEventWatcher for CancelFlowWatcher {
    async fn next_batch(&mut self) -> Result<Vec<RuntimeEventSnapshot>, BridgeError> {
        let (turn_id, cancel_request_id) = loop {
            if let Some(identity) = self.identity.lock().unwrap().clone() {
                break identity;
            }
            tokio::task::yield_now().await;
        };
        if self.batches.is_empty() {
            std::future::pending().await
        } else {
            Ok(self
                .batches
                .remove(0)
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
}

#[derive(Clone)]
struct CancelFlowPorts {
    registry: AcpSessionRegistry,
    identity: Arc<Mutex<Option<(String, String)>>>,
    batches: Arc<Mutex<Option<Vec<Vec<RuntimeEventSnapshot>>>>>,
}

#[async_trait]
impl ZenSessionPort for CancelFlowPorts {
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
impl ZenTurnPort for CancelFlowPorts {
    async fn establish_event_watcher(
        &self,
        _: &str,
        _: u64,
    ) -> Result<Box<dyn ZenEventWatcher>, BridgeError> {
        Ok(Box::new(CancelFlowWatcher {
            identity: Arc::clone(&self.identity),
            batches: self.batches.lock().unwrap().take().unwrap(),
        }))
    }

    async fn submit_prompt_with_turn(
        &self,
        _: &str,
        turn_id: &str,
        _: String,
    ) -> Result<SubmitPromptSnapshot, BridgeError> {
        let identity = match self.registry.begin_cancel("acp-1").await.unwrap() {
            zen_agent_acp::session_runtime::CancelStartOutcome::Dispatch(identity) => identity,
            other => panic!("{other:?}"),
        };
        self.registry
            .mark_cancel_rpc_disposition(
                "acp-1",
                &identity,
                zen_agent_acp::cancel::CancelRpcDisposition::AwaitTerminal,
            )
            .await
            .unwrap();
        *self.identity.lock().unwrap() =
            Some((turn_id.to_owned(), identity.cancel_request_id.clone()));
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
        unreachable!()
    }
}

struct CancelTerminalBlockingUpdates {
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl AcpUpdatePort for CancelTerminalBlockingUpdates {
    async fn send_update_acked(
        &self,
        _: &str,
        update: agent_client_protocol::schema::v1::SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        if let agent_client_protocol::schema::v1::SessionUpdate::ToolCallUpdate(item) = update {
            if matches!(
                item.fields.status,
                Some(agent_client_protocol::schema::v1::ToolCallStatus::Failed)
            ) {
                self.entered.notify_one();
                self.release.notified().await;
            }
        }
        Ok(WriteToken::new(1))
    }
}

#[tokio::test]
async fn cancelled_tool_receipt_precedes_cancelled_prompt_and_ready_state() {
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
    let ports = CancelFlowPorts {
        registry: registry.clone(),
        identity: Arc::new(Mutex::new(None)),
        batches: Arc::new(Mutex::new(Some(vec![vec![
            event(
                8,
                "ToolCallRequested",
                r#"{"turn_id":"TURN","tool_call_id":"call-1","tool_name":"shell"}"#,
            ),
            event(
                9,
                "TurnCancelled",
                r#"{"session_id":"zen-1","turn_id":"TURN","cancel_request_id":"__CANCEL_REQUEST_ID__","terminal_outcome":"CANCELLED"}"#,
            ),
        ]]))),
    };
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let updates = Arc::new(CancelTerminalBlockingUpdates {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let task = tokio::spawn({
        let registry = registry.clone();
        let ports = ports.clone();
        let updates = Arc::clone(&updates);
        async move {
            run_prompt_turn(
                "request-cancel".into(),
                PromptRequest::new(
                    SessionId::new("acp-1"),
                    vec![ContentBlock::Text(TextContent::new("prompt"))],
                ),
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

    tokio::time::timeout(Duration::from_secs(1), entered.notified())
        .await
        .expect("cancelled terminal update was not observed");
    assert!(!task.is_finished());
    let claimed = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(claimed.health, SessionHealth::Busy);
    assert_eq!(claimed.in_flight.unwrap().state, TurnState::Cancelled);

    release.notify_one();
    assert_eq!(
        task.await.unwrap().unwrap().stop_reason,
        StopReason::Cancelled
    );
    let finalized = registry.get_by_acp("acp-1").await.unwrap();
    assert_eq!(finalized.health, SessionHealth::Ready);
    assert!(finalized.in_flight.is_none());
}
