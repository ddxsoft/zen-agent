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

pub async fn run_transcript_command(endpoint: String, session_id: String) -> Result<String> {
    let snapshot = client::fetch_session_transcript(endpoint, session_id).await?;
    let lines = snapshot
        .items
        .into_iter()
        .map(|item| format!("{}: {}", item.role, item.text))
        .collect::<Vec<_>>();
    Ok(lines.join("\n"))
}

pub async fn run_watch_events_command(
    endpoint: String,
    session_id: String,
    limit: usize,
) -> Result<String> {
    let events = client::watch_session_events_until(endpoint, session_id, 1, limit).await?;
    let lines = events
        .into_iter()
        .map(|event| {
            format!(
                "{} {} {}",
                event.sequence_no, event.event_type, event.payload_json
            )
        })
        .collect::<Vec<_>>();
    Ok(lines.join("\n"))
}

pub async fn run_interrupt_session_command(endpoint: String, session_id: String) -> Result<String> {
    let snapshot = client::interrupt_session(endpoint, session_id).await?;
    Ok(format!(
        concat!(
            "session_id: {session_id}\n",
            "lifecycle_state: {lifecycle_state}\n",
            "last_event_type: {last_event_type}\n"
        ),
        session_id = snapshot.session_id,
        lifecycle_state = snapshot.lifecycle_state,
        last_event_type = snapshot.last_event_type,
    ))
}

pub async fn run_resume_session_command(endpoint: String, session_id: String) -> Result<String> {
    let snapshot = client::resume_session(endpoint, session_id).await?;
    Ok(format!(
        concat!(
            "session_id: {session_id}\n",
            "lifecycle_state: {lifecycle_state}\n",
            "last_event_type: {last_event_type}\n"
        ),
        session_id = snapshot.session_id,
        lifecycle_state = snapshot.lifecycle_state,
        last_event_type = snapshot.last_event_type,
    ))
}
