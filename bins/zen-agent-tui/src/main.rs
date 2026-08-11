#[tokio::main]
async fn main() -> anyhow::Result<()> {
    zen_agent_tui::launch(zen_agent_tui::TuiLaunchRequest {
        endpoint: None,
        profile_dir: None,
        session_id: None,
        skill_names: Vec::new(),
        event_mode: zen_agent_tui::PreviewEventMode::Stream,
    })
    .await
}
