use anyhow::{Context, Result};
use std::sync::Arc;
use zen_agent_app::{RuntimeWebRetrievalDeps, ZenAgentApp};
use zen_agent_ports::ChatModelPort;
use zen_agent_proto::control::{
    approval_control_server::ApprovalControlServer,
    diagnostics_control_server::DiagnosticsControlServer,
    runtime_control_server::RuntimeControlServer, session_control_server::SessionControlServer,
    task_control_server::TaskControlServer,
};

pub struct OwnedProductService {
    pub app: ZenAgentApp,
    pub endpoint: String,
    pub store: zen_agent_adapters::SqliteRuntimeStateStore,
    pub session: String,
    pub workspace: String,
    pub history: Option<Arc<zen_agent_service::history_evidence::HistoryEvidenceSupervisor>>,
    pub semantic: Option<Arc<zen_agent_service::memory_retrieval::SemanticMemorySupervisor>>,
    pub shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    pub server: Option<tokio::task::JoinHandle<Result<(), tonic::transport::Error>>>,
}

impl OwnedProductService {
    pub async fn start(
        config: &zen_agent_service::config::ResolvedServiceConfig,
        listener: tokio::net::TcpListener,
        web: Option<RuntimeWebRetrievalDeps>,
        model: Arc<dyn ChatModelPort>,
    ) -> Result<Self> {
        let grpc = zen_agent_service::grpc::ControlPlaneGrpc::new_with_retrieval_for_test(
            config, web, model,
        )
        .await
        .context("product composition startup")?;
        let app = grpc.retrieval_app_for_test();
        let history = grpc.history_supervisor_for_test();
        let semantic = grpc.semantic_supervisor_for_test();
        // Reuse the production single-writer pool. Reopening the schema here
        // races the already running history/semantic workers with a second pool.
        let store = grpc.retrieval_store_for_test();
        let endpoint = format!("http://{}", listener.local_addr()?);
        let (shutdown, stop) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(
            tonic::transport::Server::builder()
                .add_service(SessionControlServer::new(grpc.clone()))
                .add_service(RuntimeControlServer::new(grpc.clone()))
                .add_service(ApprovalControlServer::new(grpc.clone()))
                .add_service(TaskControlServer::new(grpc.clone()))
                .add_service(
                    zen_agent_proto::control::knowledge_control_server::KnowledgeControlServer::new(
                        grpc.clone(),
                    ),
                )
                .add_service(DiagnosticsControlServer::new(grpc))
                .serve_with_incoming_shutdown(
                    tokio_stream::wrappers::TcpListenerStream::new(listener),
                    async {
                        let _ = stop.await;
                    },
                ),
        );
        let mut owned = Self {
            app,
            endpoint,
            store,
            session: String::new(),
            workspace: String::new(),
            history,
            semantic,
            shutdown: Some(shutdown),
            server: Some(server),
        };
        // Keep the authenticated client transport, but isolate loopback tests from
        // the host credential vault and any credentials held by the developer.
        let client = zen_agent_client::auth::TeamAuthClient::with_backend(
            &owned.endpoint,
            zen_agent_client::InMemoryProtectedSecretBackend::default(),
        )?;
        let mut sessions = zen_agent_proto::control::session_control_client::SessionControlClient::new(
            client.channel().await?,
        );
        let started = sessions
            .start_session(zen_agent_proto::control::StartSessionRequest::default())
            .await
            .context("product start session")?
            .into_inner();
        owned.session = started.session_id;
        owned.workspace = started.workspace_id;
        Ok(owned)
    }

    pub async fn stop(mut self) -> Result<()> {
        if let Some(history) = &self.history {
            history.shutdown().await?;
        }
        if let Some(semantic) = &self.semantic {
            semantic.shutdown().await?;
        }
        if let Some(stop) = self.shutdown.take() {
            let _ = stop.send(());
        }
        if let Some(mut server) = self.server.take() {
            match tokio::time::timeout(std::time::Duration::from_secs(5), &mut server).await {
                Ok(result) => {
                    result??;
                }
                Err(_) => {
                    server.abort();
                    let _ = server.await;
                    anyhow::bail!("owned_product_shutdown_timeout");
                }
            }
        }
        Ok(())
    }
}

impl Drop for OwnedProductService {
    fn drop(&mut self) {
        if let Some(history) = &self.history {
            history.stop();
        }
        if let Some(semantic) = &self.semantic {
            semantic.stop();
        }
        if let Some(stop) = self.shutdown.take() {
            let _ = stop.send(());
        }
        if let Some(server) = self.server.take() {
            server.abort();
        }
    }
}
