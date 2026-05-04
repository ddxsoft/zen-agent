use anyhow::Result;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter("info").init();
    let workspace = zen_agent_app::build_bootstrap_workspace();
    tracing::info!(
        workspace = workspace.0.as_str(),
        "zen-agent-service bootstrap placeholder"
    );
    Ok(())
}
