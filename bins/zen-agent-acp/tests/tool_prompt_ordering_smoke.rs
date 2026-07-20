include!("prompt_stream_smoke.rs");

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
