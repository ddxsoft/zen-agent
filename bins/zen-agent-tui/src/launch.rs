use anyhow::Result;
use std::path::PathBuf;

#[derive(Debug)]
pub struct TuiLaunchRequest {
    pub endpoint: Option<String>,
    pub profile_dir: Option<PathBuf>,
    pub session_id: Option<String>,
    pub skill_names: Vec<String>,
    pub event_mode: zen_agent_tui_app::PreviewEventMode,
}

pub async fn launch(request: TuiLaunchRequest) -> Result<()> {
    let endpoint =
        crate::config::service_endpoint_with_profile(request.endpoint, request.profile_dir)?;
    zen_agent_tui_app::run_preview(zen_agent_tui_app::PreviewConfig {
        endpoint,
        session_id: request.session_id,
        skill_names: request.skill_names,
        event_mode: request.event_mode,
    })
    .await
}
