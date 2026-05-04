use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
struct Cli {
    #[arg(long)]
    endpoint: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    Status,
    Transcript {
        session_id: String,
    },
    InterruptSession {
        session_id: String,
    },
    ResumeSession {
        session_id: String,
    },
    WatchEvents {
        session_id: String,
        #[arg(long, default_value_t = 2)]
        limit: usize,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let endpoint = zen_agent_cli::config::service_endpoint(cli.endpoint);

    match cli.command {
        Command::Status => {
            print!("{}", zen_agent_cli::run_status_command(endpoint).await?);
        }
        Command::Transcript { session_id } => {
            print!(
                "{}",
                zen_agent_cli::run_transcript_command(endpoint, session_id).await?
            );
        }
        Command::InterruptSession { session_id } => {
            print!(
                "{}",
                zen_agent_cli::run_interrupt_session_command(endpoint, session_id).await?
            );
        }
        Command::ResumeSession { session_id } => {
            print!(
                "{}",
                zen_agent_cli::run_resume_session_command(endpoint, session_id).await?
            );
        }
        Command::WatchEvents { session_id, limit } => {
            print!(
                "{}",
                zen_agent_cli::run_watch_events_command(endpoint, session_id, limit).await?
            );
        }
    }

    Ok(())
}
