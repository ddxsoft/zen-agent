use crate::config::TransportLimits;
use agent_client_protocol::Lines;
use futures::{Sink, Stream};
use std::{
    collections::VecDeque,
    io,
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{broadcast, mpsc, oneshot, Mutex, OwnedSemaphorePermit, Semaphore},
    time::timeout,
};
use tokio_stream::wrappers::ReceiverStream;

pub type IncomingLines = Pin<Box<dyn Stream<Item = io::Result<String>> + Send>>;
pub type OutgoingLines = Pin<Box<dyn Sink<String, Error = io::Error> + Send>>;
pub type SdkLines = Lines<OutgoingLines, IncomingLines>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ConnectionWriteToken(pub u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportSignal {
    ReaderEof,
    InputFrameTooLarge,
    OutputFrameTooLarge,
    WriterQueueTimeout,
    WriterFailed,
    WriterStalled,
    TaskFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptFrameKind {
    SessionUpdate,
    PermissionRequest,
}

type PendingReceipt = (
    ReceiptFrameKind,
    ConnectionWriteToken,
    oneshot::Sender<ConnectionWriteToken>,
);
type WriteReceipt = (ConnectionWriteToken, oneshot::Sender<ConnectionWriteToken>);

#[derive(Debug)]
struct ControlInner {
    next_token: AtomicU64,
    pending_updates: Mutex<VecDeque<PendingReceipt>>,
    signals: broadcast::Sender<TransportSignal>,
}

#[derive(Clone, Debug)]
pub struct TransportControl(Arc<ControlInner>);

impl TransportControl {
    pub fn subscribe(&self) -> broadcast::Receiver<TransportSignal> {
        self.0.signals.subscribe()
    }
    pub async fn register_update_receipt(
        &self,
    ) -> io::Result<(
        ConnectionWriteToken,
        oneshot::Receiver<ConnectionWriteToken>,
    )> {
        self.register_receipt(ReceiptFrameKind::SessionUpdate).await
    }
    pub async fn register_receipt(
        &self,
        kind: ReceiptFrameKind,
    ) -> io::Result<(
        ConnectionWriteToken,
        oneshot::Receiver<ConnectionWriteToken>,
    )> {
        let token = ConnectionWriteToken(self.0.next_token.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = oneshot::channel();
        self.0
            .pending_updates
            .lock()
            .await
            .push_back((kind, token, tx));
        Ok((token, rx))
    }
    pub async fn cancel_update_receipt(&self, token: ConnectionWriteToken) {
        let mut pending = self.0.pending_updates.lock().await;
        if let Some(index) = pending
            .iter()
            .position(|(_, candidate, _)| *candidate == token)
        {
            pending.remove(index);
        }
    }
    fn signal(&self, signal: TransportSignal) {
        let _ = self.0.signals.send(signal);
    }
}

struct WriteCommand {
    line: String,
    receipt: Option<WriteReceipt>,
    _capacity_permit: OwnedSemaphorePermit,
}

pub struct BoundedLineTransport {
    outgoing: OutgoingLines,
    incoming: IncomingLines,
    control: TransportControl,
}

impl BoundedLineTransport {
    pub fn new<R, W>(reader: R, writer: W, limits: TransportLimits) -> Self
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (signals, _) = broadcast::channel(16);
        let control = TransportControl(Arc::new(ControlInner {
            next_token: AtomicU64::new(0),
            pending_updates: Mutex::new(VecDeque::new()),
            signals,
        }));
        let (incoming_tx, incoming_rx) = mpsc::channel(8);
        tokio::spawn(read_lines(reader, incoming_tx, limits, control.clone()));
        let (write_tx, write_rx) = mpsc::channel(limits.outbound_queue_capacity);
        tokio::spawn(write_lines(writer, write_rx, control.clone()));
        let outgoing_control = control.clone();
        let capacity = Arc::new(Semaphore::new(limits.outbound_queue_capacity));
        let outgoing = futures::sink::unfold(write_tx, move |sender, line: String| {
            let control = outgoing_control.clone();
            let capacity = capacity.clone();
            async move {
                if line.len() > limits.max_json_message_bytes {
                    control.signal(TransportSignal::OutputFrameTooLarge);
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "ACP output frame exceeds limit",
                    ));
                }
                let receipt = if let Some(kind) = classify_receipt_frame(&line) {
                    match control.0.pending_updates.lock().await.pop_front() {
                        Some((expected, token, receipt)) if expected == kind => {
                            Some((token, receipt))
                        }
                        Some(_) => {
                            control.signal(TransportSignal::WriterFailed);
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "ACP receipt frame kind mismatch",
                            ));
                        }
                        None => {
                            control.signal(TransportSignal::WriterFailed);
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "ACP receipt frame has no registration",
                            ));
                        }
                    }
                } else {
                    None
                };
                let capacity_permit =
                    match timeout(limits.writer_enqueue_timeout, capacity.acquire_owned()).await {
                        Ok(Ok(permit)) => permit,
                        Ok(Err(_)) => {
                            control.signal(TransportSignal::WriterFailed);
                            return Err(io::Error::new(
                                io::ErrorKind::BrokenPipe,
                                "ACP writer closed",
                            ));
                        }
                        Err(_) => {
                            control.signal(TransportSignal::WriterQueueTimeout);
                            return Err(io::Error::new(
                                io::ErrorKind::TimedOut,
                                "ACP writer queue timed out",
                            ));
                        }
                    };
                match sender
                    .send(WriteCommand {
                        line,
                        receipt,
                        _capacity_permit: capacity_permit,
                    })
                    .await
                {
                    Ok(()) => Ok(sender),
                    Err(_) => {
                        control.signal(TransportSignal::WriterFailed);
                        Err(io::Error::new(
                            io::ErrorKind::BrokenPipe,
                            "ACP writer closed",
                        ))
                    }
                }
            }
        });
        Self {
            outgoing: Box::pin(outgoing),
            incoming: Box::pin(ReceiverStream::new(incoming_rx)),
            control,
        }
    }
    pub fn control(&self) -> TransportControl {
        self.control.clone()
    }
    pub fn subscribe(&self) -> broadcast::Receiver<TransportSignal> {
        self.control.subscribe()
    }
    pub fn into_incoming(self) -> IncomingLines {
        self.incoming
    }
    pub fn into_outgoing(self) -> OutgoingLines {
        self.outgoing
    }
    pub fn into_lines(self) -> SdkLines {
        Lines::new(self.outgoing, self.incoming)
    }
}

async fn read_lines<R>(
    mut reader: R,
    sender: mpsc::Sender<io::Result<String>>,
    limits: TransportLimits,
    control: TransportControl,
) where
    R: AsyncRead + Unpin,
{
    let mut buffer = Vec::with_capacity(8192.min(limits.max_json_message_bytes));
    let mut chunk = [0_u8; 8192];
    loop {
        let count = match reader.read(&mut chunk).await {
            Ok(0) => {
                control.signal(TransportSignal::ReaderEof);
                let _ = sender
                    .send(Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "ACP input closed",
                    )))
                    .await;
                return;
            }
            Ok(count) => count,
            Err(error) => {
                control.signal(TransportSignal::ReaderEof);
                let _ = sender.send(Err(error)).await;
                return;
            }
        };
        for byte in &chunk[..count] {
            if *byte == b'\n' {
                if buffer.last() == Some(&b'\r') {
                    buffer.pop();
                }
                let line = match String::from_utf8(std::mem::take(&mut buffer)) {
                    Ok(line) => line,
                    Err(error) => {
                        let _ = sender
                            .send(Err(io::Error::new(io::ErrorKind::InvalidData, error)))
                            .await;
                        return;
                    }
                };
                if sender.send(Ok(line)).await.is_err() {
                    return;
                }
            } else if buffer.len() == limits.max_json_message_bytes {
                control.signal(TransportSignal::InputFrameTooLarge);
                let _ = sender
                    .send(Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "ACP input frame exceeds limit",
                    )))
                    .await;
                return;
            } else {
                buffer.push(*byte);
            }
        }
    }
}

async fn write_lines<W>(
    mut writer: W,
    mut receiver: mpsc::Receiver<WriteCommand>,
    control: TransportControl,
) where
    W: AsyncWrite + Unpin,
{
    while let Some(command) = receiver.recv().await {
        let result = async {
            writer.write_all(command.line.as_bytes()).await?;
            writer.write_all(b"\n").await?;
            writer.flush().await
        }
        .await;
        if result.is_err() {
            control.signal(TransportSignal::WriterFailed);
            return;
        }
        if let Some((token, receipt)) = command.receipt {
            let _ = receipt.send(token);
        }
    }
}

pub fn classify_receipt_frame(line: &str) -> Option<ReceiptFrameKind> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    match value.get("method").and_then(serde_json::Value::as_str) {
        Some("session/update") => Some(ReceiptFrameKind::SessionUpdate),
        Some("session/request_permission") => Some(ReceiptFrameKind::PermissionRequest),
        _ => None,
    }
}
