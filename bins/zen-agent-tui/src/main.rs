use anyhow::Result;
use clap::Parser;

#[derive(Debug, Parser)]
struct Cli {
    #[arg(long)]
    endpoint: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let endpoint = zen_agent_tui::config::service_endpoint(cli.endpoint);
    let snapshot = zen_agent_tui::client::fetch_status_snapshot(endpoint).await?;
    zen_agent_tui::ui::render_status_to_terminal(&snapshot)?;
    Ok(())
}
