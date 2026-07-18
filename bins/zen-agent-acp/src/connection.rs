use std::panic::AssertUnwindSafe;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

use crate::{
    config::AcpBridgeConfig,
    error::{method_not_found_error, BridgeError, BridgeErrorKind},
    methods::{
        initialize::handle_initialize,
        session_new::handle_session_new,
        session_prompt::{run_prompt_turn, AcpUpdatePort, WriteToken},
    },
    session_runtime::AcpSessionRegistry,
    supervisor::ConnectionSupervisor,
    turn::TurnRuntimeConfig,
    zen_client::{ZenGrpcSessionClient, ZenGrpcTurnClient, ZenSessionPort, ZenTurnPort},
};
use agent_client_protocol::{
    schema::v1::{
        CancelNotification, ContentBlock, ContentChunk, InitializeRequest, NewSessionRequest,
        PromptRequest, SessionId, SessionNotification, SessionUpdate, TextContent,
    },
    Agent, Client, ConnectTo, ConnectionTo, Dispatch, Stdio,
};
use anyhow::{Context, Result};
use async_trait::async_trait;
use futures::FutureExt;

#[derive(Clone)]
pub struct AcpConnectionDeps {
    pub sessions: Arc<dyn ZenSessionPort>,
    pub turns: Arc<dyn ZenTurnPort>,
}

struct SdkUpdatePort {
    connection: ConnectionTo<Client>,
    next_token: AtomicU64,
}

impl SdkUpdatePort {
    fn new(connection: ConnectionTo<Client>) -> Self {
        Self {
            connection,
            next_token: AtomicU64::new(0),
        }
    }
}

#[async_trait]
impl AcpUpdatePort for SdkUpdatePort {
    async fn send_agent_message_chunk_acked(
        &self,
        acp_session_id: &str,
        text: String,
    ) -> Result<WriteToken, BridgeError> {
        self.connection
            .send_notification(SessionNotification::new(
                SessionId::new(acp_session_id),
                SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(
                    TextContent::new(text),
                ))),
            ))
            .map_err(|_| BridgeError::new(BridgeErrorKind::Internal, "acp.writer.failed"))?;
        let value = self
            .next_token
            .fetch_add(1, Ordering::SeqCst)
            .checked_add(1)
            .ok_or_else(|| {
                BridgeError::new(BridgeErrorKind::Internal, "acp.writer.token_overflow")
            })?;
        Ok(WriteToken::new(value))
    }
}

pub async fn run_connection(
    transport: impl ConnectTo<Agent> + 'static,
    config: AcpBridgeConfig,
    deps: AcpConnectionDeps,
) -> agent_client_protocol::Result<()> {
    let registry = AcpSessionRegistry::new(config.max_sessions);
    let supervisor = ConnectionSupervisor::new(config.max_in_flight_turns);
    let turn_config = TurnRuntimeConfig::from_bridge(&config);
    Agent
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
                    let updates = SdkUpdatePort::new(connection.clone());
                    let task_supervisor = supervisor.clone();
                    connection.spawn(async move {
                        let outcome = AssertUnwindSafe(run_prompt_turn(
                            request_id,
                            request,
                            &registry,
                            sessions.as_ref(),
                            turns.as_ref(),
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
                async move |notification: CancelNotification, _connection| {
                    let acp_session_id = notification.session_id.0.to_string();
                    let _ = registry.mark_cancel_unsupported(&acp_session_id).await;
                    Ok(())
                }
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_dispatch(
            async move |message: Dispatch, connection: ConnectionTo<Client>| {
                message.respond_with_error(method_not_found_error(), connection)
            },
            agent_client_protocol::on_receive_dispatch!(),
        )
        .connect_to(transport)
        .await
}

fn bounded_request_id(value: serde_json::Value) -> String {
    let value = value.to_string();
    value.chars().take(128).collect()
}

pub async fn run_stdio(config: AcpBridgeConfig) -> Result<()> {
    let sessions: Arc<dyn ZenSessionPort> =
        Arc::new(ZenGrpcSessionClient::new(config.endpoint.clone()));
    let turns: Arc<dyn ZenTurnPort> = Arc::new(ZenGrpcTurnClient::new(config.endpoint.clone()));
    run_connection(Stdio::new(), config, AcpConnectionDeps { sessions, turns })
        .await
        .context("ACP stdio connection failed")
}
