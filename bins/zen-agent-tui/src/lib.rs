pub mod client;
pub mod config;
pub mod ui;

use anyhow::Result;

pub async fn run_dashboard_once_for_test(
    endpoint: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_status_snapshot(endpoint).await?;
    Ok(ui::render_status_to_string(&snapshot, width, height))
}
