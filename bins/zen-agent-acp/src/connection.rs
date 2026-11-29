use std::{
    panic::AssertUnwindSafe,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use crate::{
    cancel::handle_cancel_notification,
    config::{AcpBridgeConfig, MAX_JSON_MESSAGE_BYTES},
    error::{method_not_found_error, BridgeError, BridgeErrorKind},
    methods::{
        initialize::handle_initialize,
        session_new::handle_session_new,
        session_prompt::{cleanup_permission, run_prompt_turn, AcpUpdatePort, WriteToken},
        skills::{handle_skill_method, is_skill_method},
    },
    permission::{AcpPermissionPort, PermissionResponseWaiter},
    session_runtime::AcpSessionRegistry,
    supervisor::ConnectionSupervisor,
    transport::{
        BoundedLineTransport, ConnectionWriteToken, ReceiptFrameKind, TransportControl,
        TransportSignal,
    },
    turn::{TurnRuntimeConfig, TurnState},
    zen_client::{
        ZenGrpcSessionClient, ZenGrpcSkillClient, ZenGrpcTurnClient, ZenSessionPort, ZenTurnPort,
    },
};
use agent_client_protocol::{
    schema::v1::{
        CancelNotification, ContentBlock, ContentChunk, InitializeRequest, NewSessionRequest,
        PromptRequest, RequestPermissionRequest, RequestPermissionResponse, SessionId,
        SessionNotification, SessionUpdate, TextContent,
    },
    Agent, Client, ConnectTo, ConnectionTo, Dispatch,
};
use anyhow::{Context, Result};
use async_trait::async_trait;
use futures::FutureExt;
use tokio::{
    sync::{broadcast, oneshot, Mutex},
    time::{timeout, Instant},
};

#[derive(Clone)]
pub struct AcpConnectionDeps {
    pub sessions: Arc<dyn ZenSessionPort>,
    pub turns: Arc<dyn ZenTurnPort>,
}

#[derive(Clone, Debug)]
pub struct WriteReceiptCoordinator {
    control: TransportControl,
    enqueue_lock: Arc<Mutex<()>>,
    receipt_timeout: Duration,
}

impl WriteReceiptCoordinator {
    pub fn new(control: TransportControl, receipt_timeout: Duration) -> Self {
        Self {
            control,
            enqueue_lock: Arc::new(Mutex::new(())),
            receipt_timeout,
        }
    }

    pub async fn enqueue<F>(&self, send: F) -> Result<PendingPhysicalReceipt, BridgeError>
    where
        F: FnOnce() -> Result<(), BridgeError>,
    {
        let _guard = self.enqueue_lock.lock().await;
        let (token, receipt) =
            self.control.register_update_receipt().await.map_err(|_| {
                BridgeError::new(BridgeErrorKind::TransportClosed, "acp.writer.failed")
            })?;
        if let Err(error) = send() {
            self.control.cancel_update_receipt(token).await;
            return Err(error);
        }
        Ok(PendingPhysicalReceipt {
            token,
            receipt,
            receipt_timeout: self.receipt_timeout,
        })
    }

    pub async fn enqueue_permission<F>(
        &self,
        send: F,
    ) -> Result<PermissionResponseWaiter, BridgeError>
    where
        F: FnOnce() -> Result<
            agent_client_protocol::SentRequest<RequestPermissionResponse>,
            BridgeError,
        >,
    {
        let _guard = self.enqueue_lock.lock().await;
        let (token, receipt) = self
            .control
            .register_receipt(ReceiptFrameKind::PermissionRequest)
            .await
            .map_err(|_| BridgeError::new(BridgeErrorKind::TransportClosed, "acp.writer.failed"))?;
        let response = match send() {
            Ok(response) => response,
            Err(error) => {
                self.control.cancel_update_receipt(token).await;
                return Err(error);
            }
        };
        PendingPhysicalReceipt {
            token,
            receipt,
            receipt_timeout: self.receipt_timeout,
        }
        .wait()
        .await?;
        Ok(PermissionResponseWaiter::new(async move {
            response.block_task().await.map_err(|_| {
                BridgeError::new(
                    BridgeErrorKind::TransportClosed,
                    "acp.permission.response_failed",
                )
            })
        }))
    }
}

pub type UpdateReceiptCoordinator = WriteReceiptCoordinator;

pub struct PendingPhysicalReceipt {
    token: ConnectionWriteToken,
    receipt: oneshot::Receiver<ConnectionWriteToken>,
    receipt_timeout: Duration,
}

impl PendingPhysicalReceipt {
    pub async fn wait(self) -> Result<WriteToken, BridgeError> {
        let confirmed = timeout(self.receipt_timeout, self.receipt)
            .await
            .map_err(|_| BridgeError::new(BridgeErrorKind::TransportClosed, "acp.writer.timeout"))?
            .map_err(|_| BridgeError::new(BridgeErrorKind::TransportClosed, "acp.writer.failed"))?;
        if confirmed != self.token {
            return Err(BridgeError::new(
                BridgeErrorKind::Internal,
                "acp.writer.receipt_mismatch",
            ));
        }
        Ok(WriteToken::new(confirmed.0))
    }
}

pub fn chunk_agent_message_text(
    acp_session_id: &str,
    text: &str,
    max_json_message_bytes: usize,
) -> Result<Vec<String>, BridgeError> {
    let empty_size = serialized_update_len(acp_session_id, &agent_text_update(""))?;
    let byte_budget = max_json_message_bytes
        .checked_sub(empty_size)
        .map(|available| available / 6)
        .filter(|budget| *budget > 0)
        .ok_or_else(|| {
            BridgeError::new(BridgeErrorKind::ResourceLimit, "acp.output.frame_too_large")
        })?;
    let mut chunks = Vec::new();
    let mut current = String::new();
    for character in text.chars() {
        if !current.is_empty() && current.len() + character.len_utf8() > byte_budget {
            chunks.push(std::mem::take(&mut current));
        }
        current.push(character);
    }
    if !current.is_empty() || text.is_empty() {
        chunks.push(current);
    }
    for chunk in &chunks {
        if serialized_update_len(acp_session_id, &agent_text_update(chunk))?
            > max_json_message_bytes
        {
            return Err(BridgeError::new(
                BridgeErrorKind::ResourceLimit,
                "acp.output.frame_too_large",
            ));
        }
    }
    Ok(chunks)
}

pub fn normalize_session_update(
    acp_session_id: &str,
    update: SessionUpdate,
    max_json_message_bytes: usize,
) -> Result<Vec<SessionUpdate>, BridgeError> {
    if let SessionUpdate::AgentMessageChunk(chunk) = &update {
        if let ContentBlock::Text(text) = &chunk.content {
            return chunk_agent_message_text(acp_session_id, &text.text, max_json_message_bytes)
                .map(|chunks| {
                    chunks
                        .into_iter()
                        .map(|text| {
                            let mut physical = chunk.clone();
                            physical.content = ContentBlock::Text(TextContent::new(text));
                            SessionUpdate::AgentMessageChunk(physical)
                        })
                        .collect()
                });
        }
    }
    if serialized_update_len(acp_session_id, &update)? > max_json_message_bytes {
        return Err(BridgeError::new(
            BridgeErrorKind::ResourceLimit,
            "acp.output.frame_too_large",
        ));
    }
    Ok(vec![update])
}

fn agent_text_update(text: impl Into<String>) -> SessionUpdate {
    SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(TextContent::new(
        text,
    ))))
}

fn serialized_update_len(
    acp_session_id: &str,
    update: &SessionUpdate,
) -> Result<usize, BridgeError> {
    serde_json::to_vec(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": SessionNotification::new(
            SessionId::new(acp_session_id),
            update.clone(),
        ),
    }))
    .map(|bytes| bytes.len())
    .map_err(|_| BridgeError::new(BridgeErrorKind::Internal, "acp.writer.serialize_failed"))
}
struct SdkUpdatePort {
    connection: ConnectionTo<Client>,
    next_token: Arc<AtomicU64>,
    receipts: Option<WriteReceiptCoordinator>,
}

impl SdkUpdatePort {
    fn new(
        connection: ConnectionTo<Client>,
        next_token: Arc<AtomicU64>,
        receipts: Option<WriteReceiptCoordinator>,
    ) -> Self {
        Self {
            connection,
            next_token,
            receipts,
        }
    }

    fn send_update(&self, acp_session_id: &str, update: SessionUpdate) -> Result<(), BridgeError> {
        self.connection
            .send_notification(SessionNotification::new(
                SessionId::new(acp_session_id),
                update,
            ))
            .map_err(|_| BridgeError::new(BridgeErrorKind::TransportClosed, "acp.writer.failed"))
    }
}

struct SdkPermissionPort {
    connection: ConnectionTo<Client>,
    receipts: Option<WriteReceiptCoordinator>,
}

#[async_trait]
impl AcpPermissionPort for SdkPermissionPort {
    async fn send_permission_request(
        &self,
        request: RequestPermissionRequest,
    ) -> Result<PermissionResponseWaiter, BridgeError> {
        self.receipts
            .as_ref()
            .ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorKind::TransportClosed,
                    "acp.writer.receipt_unavailable",
                )
            })?
            .enqueue_permission(|| Ok(self.connection.send_request(request)))
            .await
    }
}

#[async_trait]
impl AcpUpdatePort for SdkUpdatePort {
    async fn send_update_acked(
        &self,
        acp_session_id: &str,
        update: SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        let physical_updates =
            normalize_session_update(acp_session_id, update, MAX_JSON_MESSAGE_BYTES)?;
        let mut last_token = None;
        for physical in physical_updates {
            let token = if let Some(coordinator) = &self.receipts {
                coordinator
                    .enqueue(|| self.send_update(acp_session_id, physical))
                    .await?
                    .wait()
                    .await?
            } else {
                self.send_update(acp_session_id, physical)?;
                WriteToken::new(self.next_token.fetch_add(1, Ordering::SeqCst))
            };
            last_token = Some(token);
        }
        last_token
            .ok_or_else(|| BridgeError::new(BridgeErrorKind::Internal, "acp.writer.empty_update"))
    }
}

pub async fn run_connection(
    transport: impl ConnectTo<Agent> + 'static,
    config: AcpBridgeConfig,
    deps: AcpConnectionDeps,
) -> agent_client_protocol::Result<()> {
    run_connection_inner(transport, config, deps, None, None).await
}

pub async fn run_bounded_connection(
    transport: BoundedLineTransport,
    config: AcpBridgeConfig,
    deps: AcpConnectionDeps,
) -> agent_client_protocol::Result<()> {
    let signals = transport.subscribe();
    let receipts = WriteReceiptCoordinator::new(transport.control(), config.writer_enqueue_timeout);
    run_connection_inner(
        transport.into_lines(),
        config,
        deps,
        Some(receipts),
        Some(signals),
    )
    .await
}

async fn run_connection_inner(
    transport: impl ConnectTo<Agent> + 'static,
    config: AcpBridgeConfig,
    deps: AcpConnectionDeps,
    receipts: Option<WriteReceiptCoordinator>,
    mut transport_signals: Option<broadcast::Receiver<TransportSignal>>,
) -> agent_client_protocol::Result<()> {
    let registry = AcpSessionRegistry::new(config.max_sessions);
    let supervisor = ConnectionSupervisor::new(config.max_in_flight_turns);
    let next_write_token = Arc::new(AtomicU64::new(0));
    let turn_config = TurnRuntimeConfig::from_bridge(&config);
    let result = Agent
        .builder()
        .name("zen-agent-acp")
        .on_receive_request(
            async move |request: InitializeRequest, responder, _connection| {
                responder.respond_with_result(
                    handle_initialize(request).map_err(|error| error.into_rpc_error()),
                )
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            {
                let registry = registry.clone();
                let sessions = deps.sessions.clone();
                async move |request: NewSessionRequest, responder, _connection| {
                    responder.respond_with_result(
                        handle_session_new(request, sessions.as_ref(), &registry)
                            .await
                            .map_err(|error| error.into_rpc_error()),
                    )
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            {
                let registry = registry.clone();
                let sessions = deps.sessions.clone();
                let turns = deps.turns.clone();
                let supervisor = supervisor.clone();
                let receipts = receipts.clone();
                let next_write_token = next_write_token.clone();
                async move |request: PromptRequest, responder, connection| {
                    let acp_session_id = request.session_id.0.to_string();
                    match registry.get_by_acp(&acp_session_id).await {
                        None => {
                            return responder.respond_with_result(Err(BridgeError::new(
                                BridgeErrorKind::SessionNotFound,
                                "acp.session.not_found",
                            )
                            .into_rpc_error()));
                        }
                        Some(session) if session.in_flight.is_some() => {
                            return responder.respond_with_result(Err(BridgeError::new(
                                BridgeErrorKind::SessionConflict,
                                "acp.session.busy",
                            )
                            .into_rpc_error()));
                        }
                        Some(_) => {}
                    }
                    let permit = match supervisor.try_admit_prompt() {
                        Ok(permit) => permit,
                        Err(error) => {
                            return responder.respond_with_result(Err(error.into_rpc_error()));
                        }
                    };
                    let request_id = bounded_request_id(responder.id());
                    let registry = registry.clone();
                    let sessions = sessions.clone();
                    let turns = turns.clone();
                    let updates = SdkUpdatePort::new(
                        connection.clone(),
                        next_write_token.clone(),
                        receipts.clone(),
                    );
                    let permissions = SdkPermissionPort {
                        connection: connection.clone(),
                        receipts: receipts.clone(),
                    };
                    let task_supervisor = supervisor.clone();
                    connection.spawn(async move {
                        let outcome = AssertUnwindSafe(run_prompt_turn(
                            request_id,
                            request,
                            &registry,
                            sessions.as_ref(),
                            turns.as_ref(),
                            &permissions,
                            &updates,
                            turn_config,
                        ))
                        .catch_unwind()
                        .await;
                        drop(permit);
                        let result = match outcome {
                            Ok(result) => result.map_err(|error| error.into_rpc_error()),
                            Err(_) => {
                                task_supervisor.fail_task();
                                Err(BridgeError::new(
                                    BridgeErrorKind::Internal,
                                    "acp.prompt.task_failed",
                                )
                                .into_rpc_error())
                            }
                        };
                        responder.respond_with_result(result)
                    })?;
                    Ok(())
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_notification(
            {
                let registry = registry.clone();
                let turns = deps.turns.clone();
                async move |notification: CancelNotification, connection| {
                    let acp_session_id = notification.session_id.0.to_string();
                    let registry = registry.clone();
                    let turns = turns.clone();
                    connection.spawn(async move {
                        if let Err(error) = handle_cancel_notification(
                            &acp_session_id,
                            &registry,
                            turns.as_ref(),
                            turn_config.cancel_rpc_timeout,
                        )
                        .await
                        {
                            let _ = registry
                                .quarantine_session(&acp_session_id, error.public_code())
                                .await;
                        }
                        Ok(())
                    })?;
                    Ok(())
                }
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_dispatch(
            {
                let registry = registry.clone();
                let supervisor = supervisor.clone();
                let grpc = Arc::new(ZenGrpcSkillClient::new(config.endpoint.clone()));
                let rpc_timeout = config.prompt_timeout;
                async move |message: Dispatch, connection: ConnectionTo<Client>| {
                    let (request, responder) = match message {
                        Dispatch::Request(request, responder)
                            if is_skill_method(request.method()) =>
                        {
                            (request, responder)
                        }
                        other => {
                            return other.respond_with_error(method_not_found_error(), connection)
                        }
                    };
                    let permit = match supervisor.try_admit_prompt() {
                        Ok(permit) => permit,
                        Err(error) => return responder.respond_with_error(error.into_rpc_error()),
                    };
                    let registry = registry.clone();
                    let grpc = grpc.clone();
                    connection.spawn(async move {
                        let (method, params) = request.into_parts();
                        let result = timeout(
                            rpc_timeout,
                            handle_skill_method(&method, params, &registry, &grpc),
                        )
                        .await
                        .unwrap_or_else(|_| {
                            Err(BridgeError::new(
                                BridgeErrorKind::ServiceUnavailable,
                                "acp.skills.timeout",
                            ))
                        });
                        drop(permit);
                        responder.respond_with_result(result.map_err(BridgeError::into_rpc_error))
                    })?;
                    Ok(())
                }
            },
            agent_client_protocol::on_receive_dispatch!(),
        )
        .connect_to(transport)
        .await;

    if let Some(signals) = transport_signals.as_mut() {
        let mut reader_eof = false;
        let mut fatal_transport = false;
        while let Ok(signal) = signals.try_recv() {
            match signal {
                TransportSignal::ReaderEof => reader_eof = true,
                TransportSignal::InputFrameTooLarge
                | TransportSignal::OutputFrameTooLarge
                | TransportSignal::WriterQueueTimeout
                | TransportSignal::WriterFailed
                | TransportSignal::WriterStalled
                | TransportSignal::TaskFailed => fatal_transport = true,
            }
        }
        if reader_eof || fatal_transport {
            registry.begin_closing().await;
            supervisor.begin_closing();
            let shutdown_deadline = Instant::now() + config.shutdown_grace;
            cleanup_unclaimed_permissions(
                &registry,
                deps.turns.as_ref(),
                shutdown_deadline,
                turn_config,
            )
            .await;
            cleanup_active_turns(
                &registry,
                deps.turns.as_ref(),
                shutdown_deadline,
                turn_config,
            )
            .await;
            let snapshot = registry.shutdown_snapshot().await;
            if reader_eof
                && !fatal_transport
                && snapshot.in_flight.is_empty()
                && snapshot.pending_permissions.is_empty()
            {
                return Ok(());
            }
            registry
                .quarantine_all_in_flight("acp.transport.failed")
                .await;
        }
    }
    result
}

async fn cleanup_active_turns(
    registry: &AcpSessionRegistry,
    turns: &dyn ZenTurnPort,
    deadline: Instant,
    config: TurnRuntimeConfig,
) {
    let sessions = registry.shutdown_snapshot().await.in_flight;
    for session in sessions {
        if Instant::now() >= deadline {
            return;
        }
        let Some(turn) = session.in_flight else {
            continue;
        };
        // A cancelling turn already owns its correlation identity and RPC.  It
        // may only converge through that existing service-side request.
        if matches!(
            turn.state,
            TurnState::CancelRequested | TurnState::Cancelling
        ) {
            continue;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let cancel_timeout = remaining.min(config.cancel_rpc_timeout);
        if cancel_timeout.is_zero() {
            return;
        }
        if let Err(error) =
            handle_cancel_notification(&session.acp_session_id, registry, turns, cancel_timeout)
                .await
        {
            let _ = registry
                .quarantine_session(&session.acp_session_id, error.public_code())
                .await;
        }
    }
}

async fn cleanup_unclaimed_permissions(
    registry: &AcpSessionRegistry,
    turns: &dyn ZenTurnPort,
    deadline: Instant,
    config: TurnRuntimeConfig,
) {
    let permissions = registry.shutdown_snapshot().await.pending_permissions;
    for permission in permissions {
        if Instant::now() >= deadline {
            return;
        }
        let acp_session_id = permission.identity.acp_session_id;
        if let Err(error) =
            cleanup_permission(registry, turns, &acp_session_id, deadline, config).await
        {
            let _ = registry
                .quarantine_session(&acp_session_id, error.public_code())
                .await;
        }
    }
}
fn bounded_request_id(value: serde_json::Value) -> String {
    let value = value.to_string();
    value.chars().take(128).collect()
}

pub async fn run_stdio(config: AcpBridgeConfig) -> Result<()> {
    let sessions: Arc<dyn ZenSessionPort> =
        Arc::new(ZenGrpcSessionClient::new(config.endpoint.clone()));
    let turns: Arc<dyn ZenTurnPort> = Arc::new(ZenGrpcTurnClient::new(config.endpoint.clone()));
    let transport = BoundedLineTransport::new(
        tokio::io::stdin(),
        tokio::io::stdout(),
        config.transport_limits(),
    );
    run_bounded_connection(transport, config, AcpConnectionDeps { sessions, turns })
        .await
        .context("ACP stdio connection failed")
}
