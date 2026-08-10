use anyhow::Result;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuiTarget {
    Legacy,
    Next,
}

impl TuiTarget {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Next => "next",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyView {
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

impl From<LegacyView> for crate::dashboard::DashboardView {
    fn from(value: LegacyView) -> Self {
        match value {
            LegacyView::Status => Self::Status,
            LegacyView::Tasks => Self::Tasks,
            LegacyView::Session => Self::Session,
            LegacyView::Task => Self::Task,
            LegacyView::Chat => Self::Chat,
            LegacyView::ChannelReview => Self::ChannelReview,
            LegacyView::AggregatedDiagnostics => Self::AggregatedDiagnostics,
            LegacyView::MemoryEvidence => Self::MemoryEvidence,
            LegacyView::McpAuthorization => Self::McpAuthorization,
        }
    }
}

#[derive(Debug)]
pub struct LegacyLaunchOptions {
    pub view: Option<LegacyView>,
    pub tab: Option<crate::dashboard::DashboardTabArg>,
    pub task_id: Option<String>,
    pub adapter_id: Option<String>,
    pub goal_id: Option<String>,
    pub workspace_id: Option<String>,
    pub channel_adapter_id: Option<String>,
    pub server_id: Option<String>,
    pub scope: String,
    pub limit: usize,
    pub once: bool,
}

#[derive(Debug)]
pub struct TuiLaunchRequest {
    pub target: TuiTarget,
    pub endpoint: Option<String>,
    pub profile_dir: Option<PathBuf>,
    pub session_id: Option<String>,
    pub skill_names: Vec<String>,
    pub event_mode: crate::client::ChatEventMode,
    pub legacy: LegacyLaunchOptions,
}

pub async fn launch(request: TuiLaunchRequest) -> Result<()> {
    let TuiLaunchRequest {
        target,
        endpoint,
        profile_dir,
        session_id,
        skill_names,
        event_mode,
        legacy,
    } = request;
    let endpoint = crate::config::service_endpoint_with_profile(endpoint, profile_dir)?;

    match target {
        TuiTarget::Next => {
            let event_mode = match event_mode {
                crate::client::ChatEventMode::Stream => zen_agent_tui_app::PreviewEventMode::Stream,
                crate::client::ChatEventMode::Poll => zen_agent_tui_app::PreviewEventMode::Poll,
            };
            zen_agent_tui_app::run_preview(zen_agent_tui_app::PreviewConfig {
                endpoint,
                session_id,
                skill_names,
                event_mode,
            })
            .await
        }
        TuiTarget::Legacy => {
            launch_legacy(endpoint, session_id, skill_names, event_mode, legacy).await
        }
    }
}

async fn launch_legacy(
    endpoint: String,
    session_id: Option<String>,
    skill_names: Vec<String>,
    event_mode: crate::client::ChatEventMode,
    options: LegacyLaunchOptions,
) -> Result<()> {
    let launch_mode =
        crate::dashboard::resolve_launch_mode(options.view.map(Into::into), options.tab);
    match launch_mode {
        crate::dashboard::LaunchMode::Dashboard(initial_tab) => {
            crate::dashboard::run_dashboard(
                endpoint,
                initial_tab,
                session_id,
                skill_names,
                event_mode,
            )
            .await?;
        }
        crate::dashboard::LaunchMode::Legacy(view) => match view {
            crate::dashboard::DashboardView::Status => {
                let snapshot = crate::client::fetch_status_snapshot(endpoint.clone()).await?;
                let catalog = crate::client::list_skill_catalog(endpoint, false).await?;
                crate::ui::render_status_to_terminal_with_catalog(&snapshot, Some(&catalog))?;
            }
            crate::dashboard::DashboardView::Tasks => {
                let tasks = crate::client::fetch_tasks_snapshot(endpoint).await?;
                crate::ui::render_task_board_to_terminal(&tasks)?;
            }
            crate::dashboard::DashboardView::Session => {
                let session_id = session_id.ok_or_else(|| {
                    anyhow::anyhow!("--session-id is required for --view session")
                })?;
                let snapshot =
                    crate::client::fetch_session_diagnostics(endpoint, session_id, 0, 12).await?;
                crate::ui::render_session_diagnostics_to_terminal(&snapshot)?;
            }
            crate::dashboard::DashboardView::Task => {
                let task_id = options
                    .task_id
                    .ok_or_else(|| anyhow::anyhow!("--task-id is required for --view task"))?;
                let snapshot =
                    crate::client::fetch_task_diagnostics(endpoint, task_id, 0, 12).await?;
                crate::ui::render_task_diagnostics_to_terminal(&snapshot)?;
            }
            crate::dashboard::DashboardView::Chat => {
                let session_id = session_id
                    .ok_or_else(|| anyhow::anyhow!("--session-id is required for --view chat"))?;
                if options.once {
                    let snapshot =
                        crate::client::fetch_chat_workflow_snapshot(endpoint, session_id).await?;
                    crate::ui::render_chat_workflow_to_terminal(&snapshot)?;
                } else {
                    crate::run_interactive_chat_terminal(
                        endpoint,
                        session_id,
                        skill_names,
                        event_mode,
                    )
                    .await?;
                }
            }
            crate::dashboard::DashboardView::ChannelReview => {
                let rendered = crate::run_channel_review_once(endpoint, options.adapter_id).await?;
                print!("{rendered}");
            }
            crate::dashboard::DashboardView::AggregatedDiagnostics => {
                let snapshot = crate::client::fetch_aggregated_diagnostics(
                    endpoint,
                    session_id,
                    options.goal_id,
                    options.channel_adapter_id,
                    options.limit,
                )
                .await?;
                crate::ui::render_aggregated_diagnostics_to_terminal(&snapshot)?;
            }
            crate::dashboard::DashboardView::MemoryEvidence => {
                let workspace_id = options.workspace_id.ok_or_else(|| {
                    anyhow::anyhow!("--workspace-id is required for --view memory-evidence")
                })?;
                let rendered = crate::run_memory_evidence_once_for_test(
                    endpoint,
                    workspace_id,
                    options.goal_id,
                    session_id,
                    options.scope,
                    160,
                    24,
                )
                .await?;
                print!("{rendered}");
            }
            crate::dashboard::DashboardView::McpAuthorization => {
                let server_id = options.server_id.ok_or_else(|| {
                    anyhow::anyhow!("--server-id is required for --view mcp-authorization")
                })?;
                let rendered = crate::run_mcp_authorization_once(endpoint, server_id).await?;
                print!("{rendered}");
            }
        },
    }
    Ok(())
}
