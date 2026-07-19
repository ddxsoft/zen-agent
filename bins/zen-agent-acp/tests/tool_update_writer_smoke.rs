use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex,
};

use agent_client_protocol::schema::v1::{
    ContentBlock, ContentChunk, SessionId, SessionNotification, SessionUpdate, TextContent,
    ToolCall, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields,
};
use async_trait::async_trait;
use zen_agent_acp::{
    config::MAX_JSON_MESSAGE_BYTES,
    connection::normalize_session_update,
    error::BridgeError,
    methods::session_prompt::{AcpUpdatePort, WriteToken},
};

#[derive(Default)]
struct RecordingTypedUpdates {
    updates: Mutex<Vec<SessionUpdate>>,
    next: AtomicU64,
}

#[async_trait]
impl AcpUpdatePort for RecordingTypedUpdates {
    async fn send_update_acked(
        &self,
        _: &str,
        update: SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        self.updates.lock().unwrap().push(update);
        Ok(WriteToken::new(self.next.fetch_add(1, Ordering::SeqCst)))
    }
}

fn agent_text(text: impl Into<String>) -> SessionUpdate {
    SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(TextContent::new(
        text,
    ))))
}

fn update_frame_len(session: &str, update: SessionUpdate) -> usize {
    serde_json::to_vec(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": SessionNotification::new(SessionId::new(session), update),
    }))
    .unwrap()
    .len()
}

#[tokio::test]
async fn generic_port_accepts_text_tool_call_and_tool_update() {
    let port = RecordingTypedUpdates::default();
    let updates = [
        agent_text("hello"),
        SessionUpdate::ToolCall(ToolCall::new("call-1", "shell")),
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            "call-1",
            ToolCallUpdateFields::new().status(ToolCallStatus::Completed),
        )),
    ];

    for (expected_token, update) in updates.into_iter().enumerate() {
        let token = port.send_update_acked("session-a", update).await.unwrap();
        assert_eq!(token.value(), expected_token as u64);
    }

    let recorded = port.updates.lock().unwrap();
    assert!(matches!(recorded[0], SessionUpdate::AgentMessageChunk(_)));
    assert!(matches!(recorded[1], SessionUpdate::ToolCall(_)));
    assert!(matches!(recorded[2], SessionUpdate::ToolCallUpdate(_)));
}

#[test]
fn oversized_multibyte_text_normalizes_to_fitting_utf8_chunks() {
    let text = "汉🙂".repeat(MAX_JSON_MESSAGE_BYTES / 3);
    let physical = normalize_session_update(
        "session-a",
        agent_text(text.clone()),
        MAX_JSON_MESSAGE_BYTES,
    )
    .unwrap();
    assert!(physical.len() > 1);

    let mut round_trip = String::new();
    for update in physical {
        assert!(update_frame_len("session-a", update.clone()) <= MAX_JSON_MESSAGE_BYTES);
        let SessionUpdate::AgentMessageChunk(chunk) = update else {
            panic!("expected agent message chunk");
        };
        let ContentBlock::Text(content) = chunk.content else {
            panic!("expected text content");
        };
        round_trip.push_str(&content.text);
    }
    assert_eq!(round_trip, text);
}

#[test]
fn bounded_tool_updates_remain_single_physical_frames() {
    let updates = [
        SessionUpdate::ToolCall(ToolCall::new("call-1", "shell")),
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            "call-1",
            ToolCallUpdateFields::new().status(ToolCallStatus::Completed),
        )),
    ];

    for update in updates {
        let physical =
            normalize_session_update("session-a", update.clone(), MAX_JSON_MESSAGE_BYTES).unwrap();
        assert_eq!(physical, vec![update]);
    }
}

#[test]
fn oversized_non_text_update_fails_before_producing_a_frame() {
    let error = normalize_session_update(
        "session-a",
        SessionUpdate::ToolCall(ToolCall::new("call-1", "x".repeat(MAX_JSON_MESSAGE_BYTES))),
        MAX_JSON_MESSAGE_BYTES,
    )
    .unwrap_err();

    assert_eq!(error.public_code(), "acp.output.frame_too_large");
}
