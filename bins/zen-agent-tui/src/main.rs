use anyhow::Result;
use clap::{Parser, ValueEnum};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum View {
    Status,
    Tasks,
}

#[derive(Debug, Parser)]
struct Cli {
    #[arg(long)]
    endpoint: Option<String>,
    #[arg(long, value_enum, default_value_t = View::Status)]
    view: View,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let endpoint = zen_agent_tui::config::service_endpoint(cli.endpoint);
    match cli.view {
        View::Status => {
            let snapshot = zen_agent_tui::client::fetch_status_snapshot(endpoint).await?;
            zen_agent_tui::ui::render_status_to_terminal(&snapshot)?;
        }
        View::Tasks => {
            let tasks = zen_agent_tui::client::fetch_tasks_snapshot(endpoint).await?;
            zen_agent_tui::ui::render_task_board_to_terminal(&tasks)?;
        }
    }
    Ok(())
}
