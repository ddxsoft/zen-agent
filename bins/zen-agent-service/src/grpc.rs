use anyhow::Result;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;
use zen_agent_app::ServiceShellAppService;
use zen_agent_proto::control::{
    health_control_server::{HealthControl, HealthControlServer},
    runtime_control_server::{RuntimeControl, RuntimeControlServer},
    session_control_server::{SessionControl, SessionControlServer},
    GetSessionShellReply, GetSessionShellRequest, GetVersionReply, GetVersionRequest,
    HealthCheckReply, HealthCheckRequest,
};

#[derive(Debug, Clone, Default)]
pub struct ControlPlaneGrpc {
    shell: ServiceShellAppService,
}

#[tonic::async_trait]
impl HealthControl for ControlPlaneGrpc {
    async fn check(
        &self,
        _request: tonic::Request<HealthCheckRequest>,
    ) -> Result<tonic::Response<HealthCheckReply>, tonic::Status> {
        let health = self.shell.health();
        Ok(tonic::Response::new(HealthCheckReply {
            service_name: health.service_name,
            status: health.status,
        }))
    }
}

#[tonic::async_trait]
impl RuntimeControl for ControlPlaneGrpc {
    async fn get_version(
        &self,
        _request: tonic::Request<GetVersionRequest>,
    ) -> Result<tonic::Response<GetVersionReply>, tonic::Status> {
        let version = self.shell.version();
        Ok(tonic::Response::new(GetVersionReply {
            service_name: version.service_name,
            crate_version: version.crate_version,
            protocol_version: version.protocol_version,
            phase: version.phase,
        }))
    }
}

#[tonic::async_trait]
impl SessionControl for ControlPlaneGrpc {
    async fn get_session_shell(
        &self,
        _request: tonic::Request<GetSessionShellRequest>,
    ) -> Result<tonic::Response<GetSessionShellReply>, tonic::Status> {
        let shell = self.shell.session_shell();
        Ok(tonic::Response::new(GetSessionShellReply {
            service_name: shell.service_name,
            phase: shell.phase,
            session_store_ready: shell.session_store_ready,
            supported_rpcs: shell.supported_rpcs,
        }))
    }
}

pub async fn serve_with_listener_shutdown<F>(listener: TcpListener, shutdown: F) -> Result<()>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let grpc = ControlPlaneGrpc::default();

    Server::builder()
        .add_service(HealthControlServer::new(grpc.clone()))
        .add_service(RuntimeControlServer::new(grpc.clone()))
        .add_service(SessionControlServer::new(grpc))
        .serve_with_incoming_shutdown(TcpListenerStream::new(listener), shutdown)
        .await?;

    Ok(())
}
