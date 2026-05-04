pub mod client;
pub mod config;

use anyhow::Result;

pub async fn run_status_command(endpoint: String) -> Result<String> {
    let snapshot = client::fetch_status_snapshot(endpoint).await?;
    Ok(format!(
        concat!(
            "service: {service}\n",
            "status: {status}\n",
            "phase: {phase}\n",
            "protocol: {protocol}\n",
            "crate_version: {crate_version}\n",
            "session_store_ready: {session_store_ready}\n",
            "supported_rpcs: {supported_rpcs}\n"
        ),
        service = snapshot.service_name,
        status = snapshot.status,
        phase = snapshot.phase,
        protocol = snapshot.protocol_version,
        crate_version = snapshot.crate_version,
        session_store_ready = snapshot.session_store_ready,
        supported_rpcs = snapshot.supported_rpcs.join(","),
    ))
}
