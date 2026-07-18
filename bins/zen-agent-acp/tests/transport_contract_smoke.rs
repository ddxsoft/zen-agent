use std::{io, time::Duration};

use agent_client_protocol::{Agent, ConnectTo};
use futures::{SinkExt, StreamExt};
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};
use zen_agent_acp::{
    config::{TransportLimits, DEFAULT_OUTBOUND_QUEUE_CAPACITY, MAX_JSON_MESSAGE_BYTES},
    transport::{BoundedLineTransport, TransportSignal},
};

fn limits() -> TransportLimits {
    TransportLimits {
        max_json_message_bytes: MAX_JSON_MESSAGE_BYTES,
        outbound_queue_capacity: DEFAULT_OUTBOUND_QUEUE_CAPACITY,
        writer_enqueue_timeout: Duration::from_secs(5),
        shutdown_grace: Duration::from_secs(5),
    }
}

#[tokio::test]
async fn accepts_exact_limit_and_rejects_one_byte_over_before_dispatch() {
    let (mut input_tx, input_rx) = duplex(MAX_JSON_MESSAGE_BYTES + 16);
    let (output_tx, _output_rx) = duplex(64);
    let transport = BoundedLineTransport::new(input_rx, output_tx, limits());
    let mut incoming = transport.into_incoming();
    let exact = "x".repeat(MAX_JSON_MESSAGE_BYTES);
    input_tx.write_all(exact.as_bytes()).await.unwrap();
    input_tx.write_all(b"\n").await.unwrap();
    assert_eq!(
        incoming.next().await.unwrap().unwrap().len(),
        MAX_JSON_MESSAGE_BYTES
    );
    input_tx
        .write_all(format!("{}\n", "x".repeat(MAX_JSON_MESSAGE_BYTES + 1)).as_bytes())
        .await
        .unwrap();
    let error = incoming.next().await.unwrap().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
}

#[tokio::test]
async fn crlf_is_normalized_and_partial_eof_is_not_dispatched() {
    let (mut input_tx, input_rx) = duplex(64);
    let (output_tx, _output_rx) = duplex(64);
    let transport = BoundedLineTransport::new(input_rx, output_tx, limits());
    let mut incoming = transport.into_incoming();
    input_tx.write_all(b"{}\r\npartial").await.unwrap();
    input_tx.shutdown().await.unwrap();
    assert_eq!(incoming.next().await.unwrap().unwrap(), "{}");
    assert!(incoming.next().await.unwrap().is_err());
    assert!(incoming.next().await.is_none());
}

#[tokio::test]
async fn write_receipt_arrives_only_after_the_line_is_flushed() {
    let (_input_tx, input_rx) = duplex(64);
    let (output_tx, mut output_rx) = duplex(4096);
    let transport = BoundedLineTransport::new(input_rx, output_tx, limits());
    let control = transport.control();
    let mut outgoing = transport.into_outgoing();
    let (token, mut receipt) = control.register_update_receipt().await.unwrap();
    outgoing
        .send(r#"{"jsonrpc":"2.0","method":"session/update","params":{}}"#.to_owned())
        .await
        .unwrap();
    assert!(receipt.try_recv().is_err());
    let mut bytes = vec![0; 128];
    assert!(output_rx.read(&mut bytes).await.unwrap() > 0);
    assert_eq!(receipt.await.unwrap(), token);
}

#[tokio::test]
async fn official_lines_accepts_the_production_transport_types() {
    let (_input_tx, input_rx) = duplex(64);
    let (output_tx, _output_rx) = duplex(64);
    let transport = BoundedLineTransport::new(input_rx, output_tx, limits());
    fn accepts<T: ConnectTo<Agent>>(_value: T) {}
    accepts(transport.into_lines());
}

#[tokio::test]
async fn eof_emits_a_signal_and_closes_the_incoming_stream() {
    let (input_tx, input_rx) = duplex(64);
    let (output_tx, _output_rx) = duplex(64);
    let transport = BoundedLineTransport::new(input_rx, output_tx, limits());
    let mut signals = transport.subscribe();
    let mut incoming = transport.into_incoming();
    drop(input_tx);
    assert!(incoming.next().await.unwrap().is_err());
    assert_eq!(signals.recv().await.unwrap(), TransportSignal::ReaderEof);
    assert!(incoming.next().await.is_none());
}

#[tokio::test]
async fn queue_capacity_includes_the_line_currently_blocked_in_the_writer() {
    let (_input_tx, input_rx) = duplex(64);
    let (output_tx, _output_rx) = duplex(1);
    let mut bounded = limits();
    bounded.writer_enqueue_timeout = Duration::from_millis(25);
    let transport = BoundedLineTransport::new(input_rx, output_tx, bounded);
    let mut signals = transport.subscribe();
    let mut outgoing = transport.into_outgoing();

    for _ in 0..DEFAULT_OUTBOUND_QUEUE_CAPACITY {
        outgoing.send("{}".to_owned()).await.unwrap();
    }
    let error = outgoing.send("{}".to_owned()).await.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert_eq!(
        signals.recv().await.unwrap(),
        TransportSignal::WriterQueueTimeout
    );
}

#[tokio::test]
async fn official_lines_future_ends_after_reader_eof() {
    let (input_tx, input_rx) = duplex(64);
    let (output_tx, _output_rx) = duplex(64);
    let lines = BoundedLineTransport::new(input_rx, output_tx, limits()).into_lines();
    let (_channel, future) = ConnectTo::<Agent>::into_channel_and_future(lines);
    drop(input_tx);

    let result = tokio::time::timeout(Duration::from_secs(1), future).await;
    assert!(result.is_ok(), "official Lines must not hang after EOF");
    assert!(result.unwrap().is_err(), "EOF must close the SDK actor");
}
