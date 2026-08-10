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
    AggregatedDiagnostics,
    MemoryEvidence,
    McpAuthorization,
}

impl From<View> for zen_agent_tui::LegacyView {
    fn from(value: View) -> Self {
        match value {
            View::Status => Self::Status,
            View::Tasks => Self::Tasks,
            View::Session => Self::Session,
            View::Task => Self::Task,
            View::Chat => Self::Chat,
            View::ChannelReview => Self::ChannelReview,
            View::AggregatedDiagnostics => Self::AggregatedDiagnostics,
            View::MemoryEvidence => Self::MemoryEvidence,
            View::McpAuthorization => Self::McpAuthorization,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum UiModeArg {
    Legacy,
    Next,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum EventModeArg {
    Stream,
    Poll,
}

impl From<EventModeArg> for zen_agent_tui::client::ChatEventMode {
    fn from(value: EventModeArg) -> Self {
        match value {
            EventModeArg::Stream => Self::Stream,
            EventModeArg::Poll => Self::Poll,
        }
    }
}

#[derive(Debug, Parser)]
struct Cli {
    #[arg(long)]
    endpoint: Option<String>,
    #[arg(long)]
    profile_dir: Option<std::path::PathBuf>,
    #[arg(
        long,
        value_enum,
        conflicts_with_all = [
            "view",
            "tab",
            "task_id",
            "adapter_id",
            "goal_id",
            "workspace_id",
            "channel_adapter_id",
            "server_id",
            "scope",
            "limit",
            "once"
        ]
    )]
    ui: Option<UiModeArg>,
    #[arg(long, value_enum)]
    view: Option<View>,
    #[arg(long, value_enum)]
    tab: Option<zen_agent_tui::dashboard::DashboardTabArg>,
    #[arg(long)]
    session_id: Option<String>,
    #[arg(long = "skill")]
    skill_names: Vec<String>,
    #[arg(long, value_enum, default_value_t = EventModeArg::Stream)]
    event_mode: EventModeArg,
    #[arg(long)]
    task_id: Option<String>,
    #[arg(long)]
    adapter_id: Option<String>,
    #[arg(long)]
    goal_id: Option<String>,
    #[arg(long)]
    workspace_id: Option<String>,
    #[arg(long)]
    channel_adapter_id: Option<String>,
    #[arg(long)]
    server_id: Option<String>,
    #[arg(long, default_value = "SESSION")]
    scope: String,
    #[arg(long, default_value_t = 20)]
    limit: usize,
    #[arg(long)]
    once: bool,
}

impl Cli {
    fn into_launch_request(self) -> zen_agent_tui::TuiLaunchRequest {
        zen_agent_tui::TuiLaunchRequest {
            target: match self.ui {
                None | Some(UiModeArg::Legacy) => zen_agent_tui::TuiTarget::Legacy,
                Some(UiModeArg::Next) => zen_agent_tui::TuiTarget::Next,
            },
            endpoint: self.endpoint,
            profile_dir: self.profile_dir,
            session_id: self.session_id,
            skill_names: self.skill_names,
            event_mode: self.event_mode.into(),
            legacy: zen_agent_tui::LegacyLaunchOptions {
                view: self.view.map(Into::into),
                tab: self.tab,
                task_id: self.task_id,
                adapter_id: self.adapter_id,
                goal_id: self.goal_id,
                workspace_id: self.workspace_id,
                channel_adapter_id: self.channel_adapter_id,
                server_id: self.server_id,
                scope: self.scope,
                limit: self.limit,
                once: self.once,
            },
        }
    }
}

const SHIM_WARNING: &str = "warning[ZEN0183_DEPRECATED_COMMAND]: `zen-tui` is deprecated; use `zen --ui legacy`; removal: v0.18.4";

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    eprintln!("{SHIM_WARNING}");
    zen_agent_tui::launch(cli.into_launch_request()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn repeated_skill_flags_parse_in_order() {
        let cli = Cli::try_parse_from([
            "zen-agent-tui",
            "--tab",
            "chat",
            "--session-id",
            "session-1",
            "--skill",
            "skill.safe-execution",
            "--skill",
            "skill.codegen",
        ])
        .expect("repeated --skill flags should parse");

        assert_eq!(
            cli.skill_names,
            vec![
                "skill.safe-execution".to_owned(),
                "skill.codegen".to_owned(),
            ]
        );
    }

    #[test]
    fn event_mode_defaults_to_stream_and_parses_poll() {
        let default_cli = Cli::try_parse_from(["zen-agent-tui"]).expect("default cli should parse");
        assert_eq!(default_cli.event_mode, EventModeArg::Stream);

        let poll_cli = Cli::try_parse_from(["zen-agent-tui", "--event-mode", "poll"])
            .expect("poll mode should parse");
        assert_eq!(poll_cli.event_mode, EventModeArg::Poll);
        assert_eq!(
            zen_agent_tui::client::ChatEventMode::from(poll_cli.event_mode),
            zen_agent_tui::client::ChatEventMode::Poll
        );
    }

    #[test]
    fn next_ui_parses_with_supported_preview_inputs() {
        let cli = Cli::try_parse_from([
            "zen-agent-tui",
            "--ui",
            "next",
            "--session-id",
            "session-1",
            "--skill",
            "skill.safe-execution",
            "--event-mode",
            "poll",
        ])
        .expect("next preview arguments should parse");

        assert_eq!(cli.ui, Some(UiModeArg::Next));
        assert_eq!(cli.session_id.as_deref(), Some("session-1"));
        assert_eq!(cli.event_mode, EventModeArg::Poll);
    }

    #[test]
    fn next_ui_rejects_every_legacy_route_argument() {
        for legacy_args in [
            vec!["--view", "chat"],
            vec!["--tab", "chat"],
            vec!["--task-id", "task-1"],
            vec!["--adapter-id", "adapter-1"],
            vec!["--goal-id", "goal-1"],
            vec!["--workspace-id", "workspace-1"],
            vec!["--channel-adapter-id", "channel-1"],
            vec!["--server-id", "server-1"],
            vec!["--scope", "GOAL"],
            vec!["--limit", "5"],
            vec!["--once"],
        ] {
            let mut args = vec!["zen-agent-tui", "--ui", "next"];
            args.extend(legacy_args);
            let error = Cli::try_parse_from(args).expect_err("legacy route must conflict");
            assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
        }
    }

    #[test]
    fn omitted_ui_preserves_dashboard_default() {
        let cli = Cli::try_parse_from(["zen-agent-tui"]).expect("default cli should parse");
        assert_eq!(cli.ui, None);
        assert_eq!(
            zen_agent_tui::dashboard::resolve_launch_mode(
                cli.view
                    .map(zen_agent_tui::LegacyView::from)
                    .map(Into::into),
                cli.tab,
            ),
            zen_agent_tui::dashboard::LaunchMode::Dashboard(
                zen_agent_tui::dashboard::DashboardTab::Status
            )
        );
    }
}
