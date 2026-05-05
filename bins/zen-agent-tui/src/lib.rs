pub mod client;
pub mod config;
pub mod ui;

use anyhow::Result;
use std::path::PathBuf;

pub async fn run_dashboard_once_for_test(
    endpoint: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_status_snapshot(endpoint).await?;
    Ok(ui::render_status_to_string(&snapshot, width, height))
}

pub async fn run_transcript_once_for_test(
    endpoint: String,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_session_transcript(endpoint, session_id).await?;
    Ok(ui::render_transcript_to_string(&snapshot, width, height))
}

pub async fn run_session_once_for_test(
    endpoint: String,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let session = client::fetch_session_snapshot(endpoint.clone(), session_id.clone()).await?;
    let transcript = client::fetch_session_transcript(endpoint, session_id).await?;
    Ok(ui::render_session_to_string(
        &session,
        &transcript,
        width,
        height,
    ))
}

pub async fn run_session_once_with_profile_for_test(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_session_once_for_test(endpoint, session_id, width, height).await
}

pub async fn run_tasks_once_for_test(endpoint: String, width: u16, height: u16) -> Result<String> {
    let tasks = client::fetch_tasks_snapshot(endpoint).await?;
    Ok(ui::render_task_board_to_string(&tasks, width, height))
}

pub async fn run_session_diagnostics_once_for_test(
    endpoint: String,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_session_diagnostics(endpoint, session_id, 0, 12).await?;
    Ok(ui::render_session_diagnostics_to_string(
        &snapshot, width, height,
    ))
}

pub async fn run_task_diagnostics_once_for_test(
    endpoint: String,
    task_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_task_diagnostics(endpoint, task_id, 0, 12).await?;
    Ok(ui::render_task_diagnostics_to_string(
        &snapshot, width, height,
    ))
}

pub async fn run_chat_once_for_test(
    endpoint: String,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_chat_workflow_snapshot(endpoint, session_id).await?;
    Ok(ui::render_chat_workflow_to_string(&snapshot, width, height))
}

pub async fn run_chat_once_with_profile_for_test(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_chat_once_for_test(endpoint, session_id, width, height).await
}

pub async fn run_dashboard_once_with_profile_for_test(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    width: u16,
    height: u16,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_dashboard_once_for_test(endpoint, width, height).await
}
