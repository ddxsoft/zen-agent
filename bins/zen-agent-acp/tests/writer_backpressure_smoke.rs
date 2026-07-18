use std::time::Duration;

use agent_client_protocol::schema::v1::{
    ContentBlock, ContentChunk, SessionId, SessionNotification, SessionUpdate, TextContent,
};
use futures::SinkExt;
use tokio::io::{duplex, AsyncReadExt};
use zen_agent_acp::{
    config::{TransportLimits, DEFAULT_OUTBOUND_QUEUE_CAPACITY, MAX_JSON_MESSAGE_BYTES},
    connection::{chunk_agent_message_text, UpdateReceiptCoordinator},
    transport::BoundedLineTransport,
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
    serde_json::json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": SessionNotification::new(
            SessionId::new(session),
            SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(
                TextContent::new(text),
            ))),
        ),
    })
    .to_string()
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
