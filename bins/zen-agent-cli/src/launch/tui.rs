use crate::chat_repl::ChatEventModeArg;
use crate::dispatch::{CommandOutcome, CommandPayload};
use crate::launch::LaunchTarget;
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
    fn into_tui_request(self, target: zen_agent_tui::TuiTarget) -> zen_agent_tui::TuiLaunchRequest {
        let event_mode = match self.event_mode {
            ChatEventModeArg::Stream => zen_agent_tui::client::ChatEventMode::Stream,
            ChatEventModeArg::Poll => zen_agent_tui::client::ChatEventMode::Poll,
        };
        zen_agent_tui::TuiLaunchRequest {
            target,
            endpoint: self.endpoint,
            profile_dir: self.profile_dir,
            session_id: self.session_id,
            skill_names: self.skill_names,
            event_mode,
            legacy: zen_agent_tui::LegacyLaunchOptions {
                view: None,
                tab: None,
                task_id: None,
                adapter_id: None,
                goal_id: None,
                workspace_id: None,
                channel_adapter_id: None,
                server_id: None,
                scope: "SESSION".to_owned(),
                limit: 20,
                once: false,
            },
        }
    }
}

pub async fn launch_tui(
    target: LaunchTarget,
    request: CliTuiRequest,
) -> Result<CommandOutcome, CliError> {
    let target = match target {
        LaunchTarget::LegacyTui => zen_agent_tui::TuiTarget::Legacy,
        LaunchTarget::NextTui => zen_agent_tui::TuiTarget::Next,
        _ => {
            return Err(CliError::usage(
                "INVALID_LAUNCH_TARGET",
                "command is not a TUI launch",
            ));
        }
    };
    zen_agent_tui::launch(request.into_tui_request(target))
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
