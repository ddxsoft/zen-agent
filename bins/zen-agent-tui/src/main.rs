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

impl From<View> for zen_agent_tui::dashboard::DashboardView {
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

impl From<EventModeArg> for zen_agent_tui_app::PreviewEventMode {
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

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let endpoint =
        zen_agent_tui::config::service_endpoint_with_profile(cli.endpoint, cli.profile_dir)?;

    if cli.ui == Some(UiModeArg::Next) {
        return zen_agent_tui_app::run_preview(zen_agent_tui_app::PreviewConfig {
            endpoint,
            session_id: cli.session_id,
            skill_names: cli.skill_names,
            event_mode: cli.event_mode.into(),
        })
        .await;
    }

    let launch_mode =
        zen_agent_tui::dashboard::resolve_launch_mode(cli.view.map(Into::into), cli.tab);
    let event_mode = cli.event_mode.into();
    match launch_mode {
        zen_agent_tui::dashboard::LaunchMode::Dashboard(initial_tab) => {
            zen_agent_tui::dashboard::run_dashboard(
                endpoint,
                initial_tab,
                cli.session_id,
                cli.skill_names,
                event_mode,
            )
            .await?;
        }
        zen_agent_tui::dashboard::LaunchMode::Legacy(view) => match view {
            zen_agent_tui::dashboard::DashboardView::Status => {
                let snapshot =
                    zen_agent_tui::client::fetch_status_snapshot(endpoint.clone()).await?;
                let catalog = zen_agent_tui::client::list_skill_catalog(endpoint, false).await?;
                zen_agent_tui::ui::render_status_to_terminal_with_catalog(
                    &snapshot,
                    Some(&catalog),
                )?;
            }
            zen_agent_tui::dashboard::DashboardView::Tasks => {
                let tasks = zen_agent_tui::client::fetch_tasks_snapshot(endpoint).await?;
                zen_agent_tui::ui::render_task_board_to_terminal(&tasks)?;
            }
            zen_agent_tui::dashboard::DashboardView::Session => {
                let session_id = cli.session_id.ok_or_else(|| {
                    anyhow::anyhow!("--session-id is required for --view session")
                })?;
                let snapshot =
                    zen_agent_tui::client::fetch_session_diagnostics(endpoint, session_id, 0, 12)
                        .await?;
                zen_agent_tui::ui::render_session_diagnostics_to_terminal(&snapshot)?;
            }
            zen_agent_tui::dashboard::DashboardView::Task => {
                let task_id = cli
                    .task_id
                    .ok_or_else(|| anyhow::anyhow!("--task-id is required for --view task"))?;
                let snapshot =
                    zen_agent_tui::client::fetch_task_diagnostics(endpoint, task_id, 0, 12).await?;
                zen_agent_tui::ui::render_task_diagnostics_to_terminal(&snapshot)?;
            }
            zen_agent_tui::dashboard::DashboardView::Chat => {
                let session_id = cli
                    .session_id
                    .ok_or_else(|| anyhow::anyhow!("--session-id is required for --view chat"))?;
                if cli.once {
                    let snapshot =
                        zen_agent_tui::client::fetch_chat_workflow_snapshot(endpoint, session_id)
                            .await?;
                    zen_agent_tui::ui::render_chat_workflow_to_terminal(&snapshot)?;
                } else {
                    zen_agent_tui::run_interactive_chat_terminal(
                        endpoint,
                        session_id,
                        cli.skill_names,
                        event_mode,
                    )
                    .await?;
                }
            }
            zen_agent_tui::dashboard::DashboardView::ChannelReview => {
                let rendered =
                    zen_agent_tui::run_channel_review_once(endpoint, cli.adapter_id).await?;
                print!("{rendered}");
            }
            zen_agent_tui::dashboard::DashboardView::AggregatedDiagnostics => {
                let snapshot = zen_agent_tui::client::fetch_aggregated_diagnostics(
                    endpoint,
                    cli.session_id,
                    cli.goal_id,
                    cli.channel_adapter_id,
                    cli.limit,
                )
                .await?;
                zen_agent_tui::ui::render_aggregated_diagnostics_to_terminal(&snapshot)?;
            }
            zen_agent_tui::dashboard::DashboardView::MemoryEvidence => {
                let workspace_id = cli.workspace_id.ok_or_else(|| {
                    anyhow::anyhow!("--workspace-id is required for --view memory-evidence")
                })?;
                let rendered = zen_agent_tui::run_memory_evidence_once_for_test(
                    endpoint,
                    workspace_id,
                    cli.goal_id,
                    cli.session_id,
                    cli.scope,
                    160,
                    24,
                )
                .await?;
                print!("{rendered}");
            }
            zen_agent_tui::dashboard::DashboardView::McpAuthorization => {
                let server_id = cli.server_id.ok_or_else(|| {
                    anyhow::anyhow!("--server-id is required for --view mcp-authorization")
                })?;
                let rendered =
                    zen_agent_tui::run_mcp_authorization_once(endpoint, server_id).await?;
                print!("{rendered}");
            }
        },
    }
    Ok(())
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
            zen_agent_tui::dashboard::resolve_launch_mode(cli.view.map(Into::into), cli.tab),
            zen_agent_tui::dashboard::LaunchMode::Dashboard(
                zen_agent_tui::dashboard::DashboardTab::Status
            )
        );
    }
}
