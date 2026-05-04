use anyhow::Result;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter("info").init();
    zen_agent_service::run(zen_agent_service::config::default_bind_address()).await
}
