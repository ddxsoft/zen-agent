use std::time::Duration;

use agent_client_protocol::schema::v1::{
    ContentBlock, ContentChunk, SessionId, SessionNotification, SessionUpdate, TextContent,
    ToolCall, ToolCallContent, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields,
};
use futures::SinkExt;
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};
use zen_agent_acp::{
    config::{TransportLimits, DEFAULT_OUTBOUND_QUEUE_CAPACITY, MAX_JSON_MESSAGE_BYTES},
    connection::{chunk_agent_message_text, UpdateReceiptCoordinator},
    transport::{classify_receipt_frame, BoundedLineTransport, ReceiptFrameKind},
};

fn limits() -> TransportLimits {
    TransportLimits {
        max_json_message_bytes: MAX_JSON_MESSAGE_BYTES,
        outbound_queue_capacity: DEFAULT_OUTBOUND_QUEUE_CAPACITY,
        writer_enqueue_timeout: Duration::from_secs(1),
        shutdown_grace: Duration::from_secs(1),
    }
}

fn update_line(session: &str, text: &str) -> String {
    typed_update_line(
        session,
        SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(TextContent::new(
            text,
        )))),
    )
}

fn typed_update_line(session: &str, update: SessionUpdate) -> String {
    serde_json::json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": SessionNotification::new(SessionId::new(session), update),
    })
    .to_string()
}

#[test]
fn receipt_classifier_distinguishes_update_and_permission_request() {
    assert_eq!(
        classify_receipt_frame(r#"{"jsonrpc":"2.0","method":"session/update","params":{}}"#),
        Some(ReceiptFrameKind::SessionUpdate),
    );
    assert_eq!(
        classify_receipt_frame(
            r#"{"jsonrpc":"2.0","id":"p-1","method":"session/request_permission","params":{}}"#,
        ),
        Some(ReceiptFrameKind::PermissionRequest),
    );
    assert_eq!(
        classify_receipt_frame(r#"{"jsonrpc":"2.0","id":"p-1","result":{}}"#),
        None,
    );
}

#[tokio::test]
async fn permission_receipt_resolves_only_after_writer_flush() {
    let (reader, mut peer_writer) = duplex(4096);
    let (mut peer_reader, writer) = duplex(4096);
    let transport = BoundedLineTransport::new(reader, writer, limits());
    let control = transport.control();
    let mut outgoing = transport.into_outgoing();
    let (token, receipt) = control
        .register_receipt(ReceiptFrameKind::PermissionRequest)
        .await
        .unwrap();
    let line = r#"{"jsonrpc":"2.0","id":"p-1","method":"session/request_permission","params":{}}"#
        .to_owned();
    futures::SinkExt::send(&mut outgoing, line).await.unwrap();
    let mut bytes = vec![0_u8; 256];
    let read = tokio::io::AsyncReadExt::read(&mut peer_reader, &mut bytes)
        .await
        .unwrap();
    assert!(std::str::from_utf8(&bytes[..read])
        .unwrap()
        .contains("session/request_permission"));
    assert_eq!(receipt.await.unwrap(), token);
    peer_writer.shutdown().await.unwrap();
}

#[tokio::test]
async fn receipt_waits_for_the_matching_physical_flush() {
    let (_input_tx, input_rx) = duplex(64);
    let (output_tx, mut output_rx) = duplex(1);
    let transport = BoundedLineTransport::new(input_rx, output_tx, limits());
    let coordinator = UpdateReceiptCoordinator::new(transport.control(), Duration::from_secs(1));
    let mut outgoing = transport.into_outgoing();

    let pending = coordinator.enqueue(|| Ok(())).await.unwrap();
    let line = update_line("session-a", "hello");
    outgoing.send(line.clone()).await.unwrap();
    let mut wait = Box::pin(pending.wait());
    assert!(tokio::time::timeout(Duration::from_millis(20), &mut wait)
        .await
        .is_err());

    let mut bytes = vec![0; line.len() + 1];
    output_rx.read_exact(&mut bytes).await.unwrap();
    let token = wait.await.unwrap();
    assert_eq!(token.value(), 0);
}

#[tokio::test]
async fn tokens_are_connection_wide_across_sessions() {
    let (_input_tx, input_rx) = duplex(64);
    let (output_tx, mut output_rx) = duplex(4096);
    let transport = BoundedLineTransport::new(input_rx, output_tx, limits());
    let coordinator = UpdateReceiptCoordinator::new(transport.control(), Duration::from_secs(1));
    let mut outgoing = transport.into_outgoing();

    let first = coordinator.enqueue(|| Ok(())).await.unwrap();
    let second = coordinator.enqueue(|| Ok(())).await.unwrap();
    let a = update_line("session-a", "a");
    let b = update_line("session-b", "b");
    outgoing.send(a.clone()).await.unwrap();
    outgoing.send(b.clone()).await.unwrap();
    let mut bytes = vec![0; a.len() + b.len() + 2];
    output_rx.read_exact(&mut bytes).await.unwrap();
    assert!(first.wait().await.unwrap().value() < second.wait().await.unwrap().value());
}

#[test]
fn utf8_chunks_round_trip_and_each_serialized_update_fits_the_frame_limit() {
    let text = "汉🙂".repeat(MAX_JSON_MESSAGE_BYTES / 3);
    let chunks = chunk_agent_message_text("session-a", &text, MAX_JSON_MESSAGE_BYTES).unwrap();
    assert!(chunks.len() > 1);
    assert_eq!(chunks.concat(), text);
    for chunk in chunks {
        assert!(update_line("session-a", &chunk).len() <= MAX_JSON_MESSAGE_BYTES);
    }
}

#[tokio::test]
async fn typed_tool_updates_keep_fifo_receipts_through_physical_flush() {
    let (_input_tx, input_rx) = duplex(64);
    let (output_tx, mut output_rx) = duplex(1);
    let transport = BoundedLineTransport::new(input_rx, output_tx, limits());
    let coordinator = UpdateReceiptCoordinator::new(transport.control(), Duration::from_secs(1));
    let mut outgoing = transport.into_outgoing();

    let pending = SessionUpdate::ToolCall(ToolCall::new("call-1", "shell"));
    let summary = "x".repeat(16_384);
    let terminal = SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
        "call-1",
        ToolCallUpdateFields::new()
            .status(ToolCallStatus::Completed)
            .content(vec![ToolCallContent::from(ContentBlock::Text(
                TextContent::new(summary),
            ))]),
    ));
    let pending_line = typed_update_line("session-a", pending);
    let terminal_line = typed_update_line("session-a", terminal);
    assert!(pending_line.len() <= MAX_JSON_MESSAGE_BYTES);
    assert!(terminal_line.len() <= MAX_JSON_MESSAGE_BYTES);

    let pending_receipt = coordinator.enqueue(|| Ok(())).await.unwrap();
    outgoing.send(pending_line.clone()).await.unwrap();
    let terminal_receipt = coordinator.enqueue(|| Ok(())).await.unwrap();
    outgoing.send(terminal_line.clone()).await.unwrap();

    let mut pending_wait = Box::pin(pending_receipt.wait());
    let mut terminal_wait = Box::pin(terminal_receipt.wait());
    assert!(
        tokio::time::timeout(Duration::from_millis(20), &mut pending_wait)
            .await
            .is_err()
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(20), &mut terminal_wait)
            .await
            .is_err()
    );

    let mut bytes = vec![0; pending_line.len() + terminal_line.len() + 2];
    output_rx.read_exact(&mut bytes).await.unwrap();
    assert!(pending_wait.await.unwrap().value() < terminal_wait.await.unwrap().value());
}
