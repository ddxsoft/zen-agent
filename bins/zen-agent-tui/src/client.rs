use anyhow::Result;
use zen_agent_proto::control::{
    health_control_client::HealthControlClient, runtime_control_client::RuntimeControlClient,
    session_control_client::SessionControlClient, GetSessionShellRequest, GetVersionRequest,
    HealthCheckRequest,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlPlaneStatusSnapshot {
    pub service_name: String,
    pub status: String,
    pub crate_version: String,
    pub protocol_version: String,
    pub phase: String,
    pub session_store_ready: bool,
    pub supported_rpcs: Vec<String>,
}

pub async fn fetch_status_snapshot(endpoint: String) -> Result<ControlPlaneStatusSnapshot> {
    let mut health = HealthControlClient::connect(endpoint.clone()).await?;
    let mut version = RuntimeControlClient::connect(endpoint.clone()).await?;
    let mut session = SessionControlClient::connect(endpoint).await?;

    let health = health.check(HealthCheckRequest {}).await?.into_inner();
    let version = version
        .get_version(GetVersionRequest {})
        .await?
        .into_inner();
    let session = session
        .get_session_shell(GetSessionShellRequest {})
        .await?
        .into_inner();

    Ok(ControlPlaneStatusSnapshot {
        service_name: health.service_name,
        status: health.status,
        crate_version: version.crate_version,
        protocol_version: version.protocol_version,
        phase: version.phase,
        session_store_ready: session.session_store_ready,
        supported_rpcs: session.supported_rpcs,
    })
}
