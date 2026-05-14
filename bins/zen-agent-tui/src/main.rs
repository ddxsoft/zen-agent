use anyhow::Result;
use clap::{Parser, ValueEnum};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum View {
    Status,
    Tasks,
    Session,
    Task,
    Chat,
    ChannelReview,
}

#[derive(Debug, Parser)]
struct Cli {
    #[arg(long)]
    endpoint: Option<String>,
    #[arg(long)]
    profile_dir: Option<std::path::PathBuf>,
    #[arg(long, value_enum, default_value_t = View::Status)]
    view: View,
    #[arg(long)]
    session_id: Option<String>,
    #[arg(long)]
    task_id: Option<String>,
    #[arg(long)]
    adapter_id: Option<String>,
    #[arg(long)]
    once: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let endpoint =
        zen_agent_tui::config::service_endpoint_with_profile(cli.endpoint, cli.profile_dir)?;
    match cli.view {
        View::Status => {
            let snapshot = zen_agent_tui::client::fetch_status_snapshot(endpoint).await?;
            zen_agent_tui::ui::render_status_to_terminal(&snapshot)?;
        }
        View::Tasks => {
            let tasks = zen_agent_tui::client::fetch_tasks_snapshot(endpoint).await?;
            zen_agent_tui::ui::render_task_board_to_terminal(&tasks)?;
        }
        View::Session => {
            let session_id = cli
                .session_id
                .ok_or_else(|| anyhow::anyhow!("--session-id is required for --view session"))?;
            let snapshot =
                zen_agent_tui::client::fetch_session_diagnostics(endpoint, session_id, 0, 12)
                    .await?;
            zen_agent_tui::ui::render_session_diagnostics_to_terminal(&snapshot)?;
        }
        View::Task => {
            let task_id = cli
                .task_id
                .ok_or_else(|| anyhow::anyhow!("--task-id is required for --view task"))?;
            let snapshot =
                zen_agent_tui::client::fetch_task_diagnostics(endpoint, task_id, 0, 12).await?;
            zen_agent_tui::ui::render_task_diagnostics_to_terminal(&snapshot)?;
        }
        View::Chat => {
            let session_id = cli
                .session_id
                .ok_or_else(|| anyhow::anyhow!("--session-id is required for --view chat"))?;
            if cli.once {
                let snapshot =
                    zen_agent_tui::client::fetch_chat_workflow_snapshot(endpoint, session_id)
                        .await?;
                zen_agent_tui::ui::render_chat_workflow_to_terminal(&snapshot)?;
            } else {
                zen_agent_tui::run_interactive_chat_terminal(endpoint, session_id).await?;
            }
        }
        View::ChannelReview => {
            let rendered =
                zen_agent_tui::run_channel_review_once_for_test(endpoint, cli.adapter_id).await?;
            print!("{rendered}");
        }
    }
    Ok(())
}
