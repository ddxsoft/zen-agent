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
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let endpoint = zen_agent_cli::config::service_endpoint(cli.endpoint);

    match cli.command {
        Command::Status => {
            print!("{}", zen_agent_cli::run_status_command(endpoint).await?);
        }
    }

    Ok(())
}
