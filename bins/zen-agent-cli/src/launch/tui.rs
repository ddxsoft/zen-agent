use crate::chat_repl::ChatEventModeArg;
use crate::dispatch::{CommandOutcome, CommandPayload};
use crate::output::CliError;

#[derive(Debug)]
pub struct CliTuiRequest {
    pub endpoint: Option<String>,
    pub profile_dir: Option<std::path::PathBuf>,
    pub session_id: Option<String>,
    pub skill_names: Vec<String>,
    pub event_mode: ChatEventModeArg,
}

impl CliTuiRequest {
    fn into_tui_request(self) -> zen_agent_tui::TuiLaunchRequest {
        let event_mode = match self.event_mode {
            ChatEventModeArg::Stream => zen_agent_tui::PreviewEventMode::Stream,
            ChatEventModeArg::Poll => zen_agent_tui::PreviewEventMode::Poll,
        };
        zen_agent_tui::TuiLaunchRequest {
            endpoint: self.endpoint,
            profile_dir: self.profile_dir,
            session_id: self.session_id,
            skill_names: self.skill_names,
            event_mode,
        }
    }
}

pub async fn launch_tui(request: CliTuiRequest) -> Result<CommandOutcome, CliError> {
    zen_agent_tui::launch(request.into_tui_request())
        .await
        .map_err(|error| {
            CliError::protocol(
                "TUI_LAUNCH_FAILED",
                zen_agent_client::redact_sensitive(&error.to_string()),
            )
        })?;
    Ok(CommandOutcome::success(CommandPayload::text(
        serde_json::Value::Null,
        String::new(),
    )))
}
