use std::sync::Arc;

use crate::{
    config::AcpBridgeConfig,
    error::method_not_found_error,
    methods::{initialize::handle_initialize, session_new::handle_session_new},
    session_runtime::AcpSessionRegistry,
    zen_client::{ZenGrpcSessionClient, ZenSessionPort},
};
use agent_client_protocol::{
    schema::v1::{InitializeRequest, NewSessionRequest},
    Agent, Client, ConnectTo, ConnectionTo, Dispatch, Stdio,
};
use anyhow::{Context, Result};

pub async fn run_connection(
    transport: impl ConnectTo<Agent> + 'static,
    max_sessions: usize,
    zen: Arc<dyn ZenSessionPort>,
) -> agent_client_protocol::Result<()> {
    let registry = AcpSessionRegistry::new(max_sessions);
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
                let zen = zen.clone();
                async move |request: NewSessionRequest, responder, _connection| {
                    responder.respond_with_result(
                        handle_session_new(request, zen.as_ref(), &registry)
                            .await
                            .map_err(|error| error.into_rpc_error()),
                    )
                }
            },
            agent_client_protocol::on_receive_request!(),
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

pub async fn run_stdio(config: AcpBridgeConfig) -> Result<()> {
    let zen: Arc<dyn ZenSessionPort> = Arc::new(ZenGrpcSessionClient::new(config.endpoint.clone()));
    run_connection(Stdio::new(), config.max_sessions, zen)
        .await
        .context("ACP stdio connection failed")
}
