pub mod client;
pub mod composer;
pub mod config;
pub mod dashboard;
mod launch;
pub mod presentation;
#[cfg(any(test, feature = "test-helpers"))]
pub mod test_support;
pub mod tool_result_legacy;
pub mod ui;

pub use composer::{ComposerState, DEFAULT_HISTORY_CAPACITY};
pub use launch::{launch, LegacyLaunchOptions, LegacyView, TuiLaunchRequest, TuiTarget};

use anyhow::{Context, Result};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::path::PathBuf;
use tokio::sync::mpsc;
use tokio::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InteractiveChatTestAction {
    Type(String),
    Submit,
    Approve(String),
    Deny(String),
    Interrupt,
    Resume,
    CancelLatestTask(String),
    WaitForEvent(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelDashboardTestAction {
    Refresh,
    SelectNext,
    ApproveSelected,
    RejectSelected,
    ResetSelected,
    Filter(String),
    OpenDetail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpDashboardTestAction {
    Refresh,
    SelectNext,
    OpenDetail,
    EnableSelected,
    DisableSelected,
}

#[cfg(any(test, feature = "test-helpers"))]
fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    use crossterm::event::KeyEventState;
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

pub async fn run_dashboard_once_for_test(
    endpoint: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_status_snapshot(endpoint.clone()).await?;
    let catalog = client::list_skill_catalog(endpoint, false).await?;
    Ok(ui::render_status_to_string_with_catalog(
        &snapshot,
        Some(&catalog),
        width,
        height,
    ))
}

pub async fn run_dashboard_skeleton_once_for_test(
    endpoint: String,
    initial_tab: dashboard::DashboardTab,
    session_id: Option<String>,
    width: u16,
    height: u16,
) -> Result<String> {
    let state = dashboard::DashboardState::new(endpoint, initial_tab, session_id);
    Ok(dashboard::render_dashboard_to_string(&state, width, height))
}

pub async fn run_dashboard_status_once_for_test(
    endpoint: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_status_snapshot(endpoint.clone()).await?;
    let catalog = client::list_skill_catalog(endpoint.clone(), false).await?;
    let state = dashboard::DashboardState::new(endpoint, dashboard::DashboardTab::Status, None);
    let mut panels = dashboard::DashboardPanels::new(vec![
        Box::new(dashboard::status_tab::StatusTab::with_snapshot(snapshot)),
        Box::new(dashboard::tasks_tab::TasksTab::new()),
    ]);
    let _ = panels.set_skill_catalog(catalog);
    Ok(dashboard::render_dashboard_with_panels_to_string(
        &state, &panels, width, height,
    ))
}

pub async fn run_dashboard_tasks_once_for_test(
    endpoint: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let tasks = client::fetch_tasks_snapshot(endpoint.clone()).await?;
    let state = dashboard::DashboardState::new(endpoint, dashboard::DashboardTab::Tasks, None);
    let panels = dashboard::DashboardPanels::new(vec![
        Box::new(dashboard::status_tab::StatusTab::new(
            std::time::Duration::from_secs(2),
        )),
        Box::new(dashboard::tasks_tab::TasksTab::with_tasks(tasks)),
    ]);
    Ok(dashboard::render_dashboard_with_panels_to_string(
        &state, &panels, width, height,
    ))
}

pub async fn run_transcript_once_for_test(
    endpoint: String,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_session_transcript(endpoint, session_id).await?;
    Ok(ui::render_transcript_to_string(&snapshot, width, height))
}

pub async fn run_session_once_for_test(
    endpoint: String,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let session = client::fetch_session_snapshot(endpoint.clone(), session_id.clone()).await?;
    let transcript = client::fetch_session_transcript(endpoint, session_id).await?;
    Ok(ui::render_session_to_string(
        &session,
        &transcript,
        width,
        height,
    ))
}

pub async fn run_session_once_with_profile_for_test(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_session_once_for_test(endpoint, session_id, width, height).await
}

pub async fn run_tasks_once_for_test(endpoint: String, width: u16, height: u16) -> Result<String> {
    let tasks = client::fetch_tasks_snapshot(endpoint).await?;
    Ok(ui::render_task_board_to_string(&tasks, width, height))
}

pub async fn run_provider_status_once_for_test(endpoint: String) -> Result<String> {
    let snapshot = client::fetch_provider_status(endpoint).await?;
    Ok(ui::render_provider_status_for_test(&snapshot))
}

pub async fn run_mcp_authorization_once_for_test(
    endpoint: String,
    server_id: String,
) -> Result<String> {
    let authorization = client::fetch_mcp_authorization_status(endpoint, server_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("mcp authorization status was not recorded"))?;
    Ok(ui::render_mcp_authorization_for_test(&authorization))
}

pub async fn run_mcp_authorization_once(endpoint: String, server_id: String) -> Result<String> {
    run_mcp_authorization_once_for_test(endpoint, server_id).await
}

pub async fn run_external_source_trust_once_for_test(endpoint: String) -> Result<String> {
    let policies = client::fetch_external_source_trust_policies(endpoint).await?;
    Ok(ui::render_external_source_trust_for_test(&policies))
}

pub async fn run_channel_review_once_for_test(
    endpoint: String,
    adapter_id: Option<String>,
) -> Result<String> {
    let bindings = client::fetch_channel_bindings(endpoint.clone(), adapter_id.clone()).await?;
    let decisions =
        client::fetch_channel_binding_decisions(endpoint.clone(), adapter_id.clone(), 12).await?;
    let diagnostics = client::fetch_channel_ingress_diagnostics(endpoint, adapter_id, 12).await?;
    Ok(ui::render_channel_review_dashboard_for_test(
        &bindings,
        &decisions,
        &diagnostics,
    ))
}

pub async fn run_channel_review_once(
    endpoint: String,
    adapter_id: Option<String>,
) -> Result<String> {
    run_channel_review_once_for_test(endpoint, adapter_id).await
}

pub async fn run_autonomy_status_once_for_test(
    endpoint: String,
    workspace_id: String,
) -> Result<String> {
    let level = client::fetch_autonomy_level(endpoint.clone(), workspace_id.clone()).await?;
    let scopes =
        client::fetch_delegation_scopes(endpoint.clone(), workspace_id.clone(), None, 20).await?;
    let audits = client::fetch_autonomy_audit_events(endpoint, workspace_id, 20).await?;
    Ok(ui::render_autonomy_status_for_test(
        &level.level,
        &scopes,
        &audits,
    ))
}

pub async fn run_session_diagnostics_once_for_test(
    endpoint: String,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_session_diagnostics(endpoint, session_id, 0, 12).await?;
    Ok(ui::render_session_diagnostics_to_string(
        &snapshot, width, height,
    ))
}

pub async fn run_task_diagnostics_once_for_test(
    endpoint: String,
    task_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_task_diagnostics(endpoint, task_id, 0, 12).await?;
    Ok(ui::render_task_diagnostics_to_string(
        &snapshot, width, height,
    ))
}

pub async fn run_aggregated_diagnostics_once_for_test(
    endpoint: String,
    session_id: Option<String>,
    goal_id: Option<String>,
    channel_adapter_id: Option<String>,
    limit: usize,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_aggregated_diagnostics(
        endpoint,
        session_id,
        goal_id,
        channel_adapter_id,
        limit,
    )
    .await?;
    Ok(ui::render_aggregated_diagnostics_for_test(
        &snapshot, width, height,
    ))
}

pub async fn run_dashboard_diagnostics_once_for_test(
    endpoint: String,
    session_id: Option<String>,
    goal_id: Option<String>,
    channel_adapter_id: Option<String>,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_aggregated_diagnostics(
        endpoint.clone(),
        session_id.clone(),
        goal_id,
        channel_adapter_id,
        20,
    )
    .await?;
    let state = dashboard::DashboardState::new(
        endpoint,
        dashboard::DashboardTab::Diagnostics,
        session_id.clone(),
    );
    let mut panels = dashboard::DashboardPanels::operator_m5(session_id, Vec::new());
    panels.set_diagnostics_snapshot(snapshot);
    Ok(dashboard::render_dashboard_with_panels_to_string(
        &state, &panels, width, height,
    ))
}

pub async fn run_memory_evidence_once_for_test(
    endpoint: String,
    workspace_id: String,
    goal_id: Option<String>,
    session_id: Option<String>,
    scope: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let chunks =
        client::fetch_memory_evidence(endpoint, workspace_id, goal_id, session_id, scope, 20)
            .await?;
    Ok(ui::render_memory_evidence_for_test(&chunks, width, height))
}

pub async fn run_chat_once_for_test(
    endpoint: String,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_chat_workflow_snapshot(endpoint, session_id).await?;
    Ok(ui::render_chat_workflow_to_string(&snapshot, width, height))
}

pub async fn run_interactive_chat_script_for_test(
    endpoint: String,
    session_id: String,
    actions: Vec<InteractiveChatTestAction>,
    width: u16,
    height: u16,
) -> Result<String> {
    run_interactive_chat_script_with_skills_for_test(
        endpoint,
        session_id,
        Vec::new(),
        actions,
        width,
        height,
    )
    .await
}

pub async fn run_interactive_chat_script_with_skills_for_test(
    endpoint: String,
    session_id: String,
    skill_names: Vec<String>,
    actions: Vec<InteractiveChatTestAction>,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot =
        client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone()).await?;
    let mut state =
        ui::InteractiveChatState::for_session_with_skills(session_id.clone(), skill_names);
    state.apply_chat_snapshot(&snapshot);
    let mut after_sequence_no = snapshot.session.runtime_event_count;

    for action in actions {
        match action {
            InteractiveChatTestAction::Type(text) => state.composer.insert_str(&text),
            InteractiveChatTestAction::Submit => {
                let Some(prompt_text) = state.composer.take_submit_text() else {
                    continue;
                };
                match client::parse_skill_directive(&prompt_text) {
                    client::SkillDirectiveParseResult::Directive(directive) => {
                        let outcome = state.active_skills.apply_directive(directive);
                        state.skill_status_line = outcome.message;
                        continue;
                    }
                    client::SkillDirectiveParseResult::InvalidUsage(message) => {
                        state.skill_status_line = message;
                        continue;
                    }
                    client::SkillDirectiveParseResult::NotADirective => {}
                }
                state.begin_user_submit();
                client::ChatSessionDriver::new(endpoint.clone(), session_id.clone())
                    .with_active_skills(state.active_skills.to_vec())
                    .submit_prompt(prompt_text)
                    .await
                    .context("interactive chat submit prompt failed")?;
            }
            InteractiveChatTestAction::Approve(note) => {
                if let Some(approval_request_id) = state.latest_approval_request_id.clone() {
                    client::respond_approval(
                        endpoint.clone(),
                        approval_request_id,
                        "approve".to_owned(),
                        note,
                    )
                    .await
                    .context("interactive chat approve failed")?;
                } else {
                    state.status_line = "no pending approval".to_owned();
                }
                let snapshot =
                    client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone())
                        .await?;
                state.apply_chat_snapshot(&snapshot);
                after_sequence_no = state
                    .latest_sequence_no
                    .max(snapshot.session.runtime_event_count);
            }
            InteractiveChatTestAction::Deny(note) => {
                if let Some(approval_request_id) = state.latest_approval_request_id.clone() {
                    client::respond_approval(
                        endpoint.clone(),
                        approval_request_id,
                        "deny".to_owned(),
                        note,
                    )
                    .await
                    .context("interactive chat deny failed")?;
                } else {
                    state.status_line = "no pending approval".to_owned();
                }
                let snapshot =
                    client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone())
                        .await?;
                state.apply_chat_snapshot(&snapshot);
                after_sequence_no = state
                    .latest_sequence_no
                    .max(snapshot.session.runtime_event_count);
            }
            InteractiveChatTestAction::Interrupt => {
                client::interrupt_session(endpoint.clone(), session_id.clone())
                    .await
                    .context("interactive chat interrupt failed")?;
                let snapshot =
                    client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone())
                        .await?;
                state.apply_chat_snapshot(&snapshot);
                state.status_line = "SessionInterrupted".to_owned();
                after_sequence_no = state
                    .latest_sequence_no
                    .max(snapshot.session.runtime_event_count);
            }
            InteractiveChatTestAction::Resume => {
                client::resume_session(endpoint.clone(), session_id.clone())
                    .await
                    .context("interactive chat resume failed")?;
                let snapshot =
                    client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone())
                        .await?;
                state.apply_chat_snapshot(&snapshot);
                state.status_line = "SessionResumed".to_owned();
                after_sequence_no = state
                    .latest_sequence_no
                    .max(snapshot.session.runtime_event_count);
            }
            InteractiveChatTestAction::CancelLatestTask(note) => {
                if let Some(task_id) = state.latest_task_id.clone() {
                    client::cancel_task(endpoint.clone(), task_id, note).await?;
                }
                let snapshot =
                    client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone())
                        .await?;
                state.apply_chat_snapshot(&snapshot);
                after_sequence_no = state
                    .latest_sequence_no
                    .max(snapshot.session.runtime_event_count);
            }
            InteractiveChatTestAction::WaitForEvent(kind) => loop {
                let batch = client::watch_chat_runtime_events(
                    endpoint.clone(),
                    session_id.clone(),
                    after_sequence_no,
                    64,
                    16,
                )
                .await?;
                if batch.is_empty() {
                    state.status_line = format!("event wait idle: {kind}");
                    break;
                }

                let mut saw_kind = false;
                let mut saw_terminal = false;
                for event in &batch {
                    if event.event_type == kind {
                        saw_kind = true;
                    }
                    if matches!(
                        event.event_type.as_str(),
                        "AssistantTurnCompleted" | "ApprovalRequired"
                    ) || (event.event_type == "TaskStateChanged"
                        && event.payload_json.contains("\"to_state\":\"COMPLETED\""))
                        || event.payload_json.contains("\"to_state\":\"FAILED\"")
                        || event.payload_json.contains("\"to_state\":\"CANCELED\"")
                    {
                        saw_terminal = true;
                    }
                    state.apply_runtime_event(event);
                }
                after_sequence_no = batch
                    .last()
                    .map(|event| event.sequence_no)
                    .unwrap_or(after_sequence_no);

                if saw_terminal {
                    let snapshot =
                        client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone())
                            .await?;
                    state.apply_chat_snapshot(&snapshot);
                    after_sequence_no = state
                        .latest_sequence_no
                        .max(snapshot.session.runtime_event_count);
                }

                if saw_kind {
                    state.status_line = format!("observed event: {kind}");
                    break;
                }
            },
        }
    }

    Ok(ui::render_interactive_chat_to_string(&state, width, height))
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn run_dashboard_chat_script_for_test(
    endpoint: String,
    session_id: String,
    actions: Vec<InteractiveChatTestAction>,
    width: u16,
    height: u16,
) -> Result<String> {
    run_dashboard_chat_script_with_skills_for_test(
        endpoint,
        session_id,
        Vec::new(),
        actions,
        width,
        height,
    )
    .await
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn run_dashboard_chat_script_with_skills_for_test(
    endpoint: String,
    mut session_id: String,
    skill_names: Vec<String>,
    actions: Vec<InteractiveChatTestAction>,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot =
        client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone()).await?;
    let mut dashboard_state = dashboard::DashboardState::new(
        endpoint.clone(),
        dashboard::DashboardTab::Chat,
        Some(session_id.clone()),
    );
    let mut panels = dashboard::DashboardPanels::operator_m5(Some(session_id.clone()), skill_names);
    let mut after_sequence_no = snapshot.session.runtime_event_count;
    panels.set_chat_snapshot(snapshot);

    for action in actions {
        match action {
            InteractiveChatTestAction::Type(text) => {
                panels.append_chat_composer_for_test(&text);
            }
            InteractiveChatTestAction::Submit => {
                panels.queue_chat_submit_for_test()?;
                dashboard::dispatch_pending_chat_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
                if let Some(active_session_id) = dashboard_state.session_id.clone() {
                    session_id = active_session_id;
                }
            }
            InteractiveChatTestAction::Approve(note) => {
                panels.queue_chat_approval_for_test("approve", note)?;
                dashboard::dispatch_pending_chat_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
                if let Some(active_session_id) = dashboard_state.session_id.clone() {
                    session_id = active_session_id;
                }
                after_sequence_no = panels
                    .chat_latest_sequence_no()
                    .unwrap_or(after_sequence_no)
                    .max(after_sequence_no);
            }
            InteractiveChatTestAction::Deny(note) => {
                panels.queue_chat_approval_for_test("deny", note)?;
                dashboard::dispatch_pending_chat_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
                if let Some(active_session_id) = dashboard_state.session_id.clone() {
                    session_id = active_session_id;
                }
                after_sequence_no = panels
                    .chat_latest_sequence_no()
                    .unwrap_or(after_sequence_no)
                    .max(after_sequence_no);
            }
            InteractiveChatTestAction::Interrupt => {
                panels.queue_chat_interrupt_for_test()?;
                dashboard::dispatch_pending_chat_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
                if let Some(active_session_id) = dashboard_state.session_id.clone() {
                    session_id = active_session_id;
                }
                after_sequence_no = panels
                    .chat_latest_sequence_no()
                    .unwrap_or(after_sequence_no)
                    .max(after_sequence_no);
            }
            InteractiveChatTestAction::Resume => {
                panels.queue_chat_resume_for_test()?;
                dashboard::dispatch_pending_chat_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
                if let Some(active_session_id) = dashboard_state.session_id.clone() {
                    session_id = active_session_id;
                }
                after_sequence_no = panels
                    .chat_latest_sequence_no()
                    .unwrap_or(after_sequence_no)
                    .max(after_sequence_no);
            }
            InteractiveChatTestAction::CancelLatestTask(note) => {
                panels.queue_chat_cancel_for_test(note)?;
                dashboard::dispatch_pending_chat_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
                if let Some(active_session_id) = dashboard_state.session_id.clone() {
                    session_id = active_session_id;
                }
                after_sequence_no = panels
                    .chat_latest_sequence_no()
                    .unwrap_or(after_sequence_no)
                    .max(after_sequence_no);
            }
            InteractiveChatTestAction::WaitForEvent(kind) => {
                after_sequence_no = dashboard::watch_chat_until_event_for_test(
                    endpoint.clone(),
                    session_id.clone(),
                    after_sequence_no,
                    kind,
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
            }
        }
    }

    Ok(dashboard::render_dashboard_with_panels_to_string(
        &dashboard_state,
        &panels,
        width,
        height,
    ))
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn run_dashboard_channels_script_for_test(
    endpoint: String,
    actions: Vec<ChannelDashboardTestAction>,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = dashboard::fetch_channel_review_snapshot_for_test(endpoint.clone()).await?;
    let mut dashboard_state =
        dashboard::DashboardState::new(endpoint.clone(), dashboard::DashboardTab::Channels, None);
    let mut panels = dashboard::DashboardPanels::operator_m4(None);
    panels.set_channels_snapshot(snapshot);

    for action in actions {
        match action {
            ChannelDashboardTestAction::Refresh => {
                panels
                    .set_channel_intent_for_test(dashboard::channels_tab::ChannelIntent::Refresh)?;
                dashboard::dispatch_pending_channel_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
            }
            ChannelDashboardTestAction::SelectNext => {
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Down, KeyModifiers::NONE),
                );
            }
            ChannelDashboardTestAction::ApproveSelected => {
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Char('a'), KeyModifiers::NONE),
                );
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Enter, KeyModifiers::NONE),
                );
                dashboard::dispatch_pending_channel_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
            }
            ChannelDashboardTestAction::RejectSelected => {
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Char('r'), KeyModifiers::NONE),
                );
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Enter, KeyModifiers::NONE),
                );
                dashboard::dispatch_pending_channel_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
            }
            ChannelDashboardTestAction::ResetSelected => {
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Char('R'), KeyModifiers::SHIFT),
                );
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Enter, KeyModifiers::NONE),
                );
                dashboard::dispatch_pending_channel_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
            }
            ChannelDashboardTestAction::Filter(filter) => {
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Char('/'), KeyModifiers::NONE),
                );
                for value in filter.chars() {
                    dashboard::handle_dashboard_key(
                        &mut dashboard_state,
                        &mut panels,
                        key(KeyCode::Char(value), KeyModifiers::NONE),
                    );
                }
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Enter, KeyModifiers::NONE),
                );
            }
            ChannelDashboardTestAction::OpenDetail => {
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Enter, KeyModifiers::NONE),
                );
            }
        }
    }

    Ok(dashboard::render_dashboard_with_panels_to_string(
        &dashboard_state,
        &panels,
        width,
        height,
    ))
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn run_dashboard_mcp_script_for_test(
    endpoint: String,
    actions: Vec<McpDashboardTestAction>,
    width: u16,
    height: u16,
) -> Result<String> {
    let servers = dashboard::fetch_mcp_servers_for_test(endpoint.clone()).await?;
    let mut dashboard_state =
        dashboard::DashboardState::new(endpoint.clone(), dashboard::DashboardTab::Mcp, None);
    let mut panels = dashboard::DashboardPanels::operator_m4(None);
    panels.set_mcp_servers(servers);

    for action in actions {
        match action {
            McpDashboardTestAction::Refresh => {
                panels.set_mcp_intent_for_test(dashboard::mcp_tab::McpIntent::Refresh)?;
                dashboard::dispatch_pending_mcp_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
            }
            McpDashboardTestAction::SelectNext => {
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Down, KeyModifiers::NONE),
                );
            }
            McpDashboardTestAction::OpenDetail => {
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Enter, KeyModifiers::NONE),
                );
                dashboard::dispatch_pending_mcp_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
            }
            McpDashboardTestAction::EnableSelected => {
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Char('e'), KeyModifiers::NONE),
                );
                dashboard::dispatch_pending_mcp_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
            }
            McpDashboardTestAction::DisableSelected => {
                dashboard::handle_dashboard_key(
                    &mut dashboard_state,
                    &mut panels,
                    key(KeyCode::Char('d'), KeyModifiers::NONE),
                );
                dashboard::dispatch_pending_mcp_intent_for_test(
                    endpoint.clone(),
                    &mut dashboard_state,
                    &mut panels,
                )
                .await?;
            }
        }
    }

    Ok(dashboard::render_dashboard_with_panels_to_string(
        &dashboard_state,
        &panels,
        width,
        height,
    ))
}

pub async fn run_interactive_chat_terminal(
    endpoint: String,
    session_id: String,
    skill_names: Vec<String>,
    chat_event_mode: client::ChatEventMode,
) -> Result<()> {
    use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event};
    use crossterm::{
        execute,
        terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    };
    use ratatui::{backend::CrosstermBackend, Terminal};
    use std::io::stdout;

    struct TerminalGuard {
        raw_enabled: bool,
        alternate_entered: bool,
        bracketed_paste_enabled: bool,
    }

    impl TerminalGuard {
        fn new() -> Self {
            Self {
                raw_enabled: false,
                alternate_entered: false,
                bracketed_paste_enabled: false,
            }
        }
    }

    impl Drop for TerminalGuard {
        fn drop(&mut self) {
            let mut stdout = stdout();
            if self.bracketed_paste_enabled {
                let _ = execute!(stdout, DisableBracketedPaste);
            }
            if self.alternate_entered {
                let _ = execute!(stdout, LeaveAlternateScreen);
            }
            if self.raw_enabled {
                let _ = disable_raw_mode();
            }
        }
    }

    let snapshot =
        client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone()).await?;
    let mut state =
        ui::InteractiveChatState::for_session_with_skills(session_id.clone(), skill_names);
    state.apply_chat_snapshot(&snapshot);
    let mut after_sequence_no = snapshot.session.runtime_event_count;

    let (event_tx, mut event_rx) = mpsc::channel(32);
    let watch_endpoint = endpoint.clone();
    let watch_session_id = session_id.clone();
    spawn_interactive_chat_event_watcher(
        watch_endpoint,
        watch_session_id,
        after_sequence_no,
        chat_event_mode,
        event_tx,
        Duration::from_millis(500),
    );

    let mut guard = TerminalGuard::new();
    enable_raw_mode()?;
    guard.raw_enabled = true;
    let mut stdout = stdout();
    execute!(stdout, EnterAlternateScreen)?;
    guard.alternate_entered = true;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    guard.bracketed_paste_enabled = execute!(terminal.backend_mut(), EnableBracketedPaste).is_ok();

    let result: Result<()> = async {
        loop {
            while let Ok(batch) = event_rx.try_recv() {
                if let Some(notice) = batch.notice {
                    state.status_line = notice.message;
                }
                for event in &batch.events {
                    state.apply_runtime_event(event);
                }
                after_sequence_no = batch
                    .events
                    .last()
                    .map(|event| event.sequence_no)
                    .unwrap_or(after_sequence_no);
            }

            terminal.draw(|frame| ui::draw_interactive_chat(frame, &state))?;

            if event::poll(Duration::from_millis(50))? {
                match event::read()? {
                    Event::Key(key) => {
                        let terminal_size = terminal.size()?;
                        let transcript_max_scroll =
                            ui::interactive_chat_transcript_max_scroll(&state, terminal_size);
                        let action =
                            handle_interactive_key_event(&mut state, key, transcript_max_scroll);
                        let should_refresh_snapshot = match action {
                            InteractiveKeyAction::Noop
                            | InteractiveKeyAction::Exit
                            | InteractiveKeyAction::TranscriptTop
                            | InteractiveKeyAction::TranscriptBottom => false,
                            _ => true,
                        };

                        match action {
                            InteractiveKeyAction::Noop => {}
                            InteractiveKeyAction::Exit => break,
                            InteractiveKeyAction::TranscriptTop => {
                                state.scroll_transcript_top();
                            }
                            InteractiveKeyAction::TranscriptBottom => {
                                state.scroll_transcript_bottom();
                            }
                            InteractiveKeyAction::Approve => {
                                if let Some(approval_request_id) =
                                    state.latest_approval_request_id.clone()
                                {
                                    if let Err(error) = client::respond_approval(
                                        endpoint.clone(),
                                        approval_request_id,
                                        "approve".to_owned(),
                                        "approved from tui".to_owned(),
                                    )
                                    .await
                                    {
                                        if is_already_resolved_approval_error(&error) {
                                            state.status_line =
                                                "approval already resolved".to_owned();
                                        } else {
                                            return Err(error.into());
                                        }
                                    }
                                }
                            }
                            InteractiveKeyAction::Deny => {
                                if let Some(approval_request_id) =
                                    state.latest_approval_request_id.clone()
                                {
                                    if let Err(error) = client::respond_approval(
                                        endpoint.clone(),
                                        approval_request_id,
                                        "deny".to_owned(),
                                        "denied from tui".to_owned(),
                                    )
                                    .await
                                    {
                                        if is_already_resolved_approval_error(&error) {
                                            state.status_line =
                                                "approval already resolved".to_owned();
                                        } else {
                                            return Err(error.into());
                                        }
                                    }
                                }
                            }
                            InteractiveKeyAction::Interrupt => {
                                client::interrupt_session(endpoint.clone(), session_id.clone())
                                    .await?;
                            }
                            InteractiveKeyAction::Resume => {
                                client::resume_session(endpoint.clone(), session_id.clone())
                                    .await?;
                            }
                            InteractiveKeyAction::CancelLatestTask => {
                                if let Some(task_id) = state.latest_task_id.clone() {
                                    client::cancel_task(
                                        endpoint.clone(),
                                        task_id,
                                        "canceled from tui".to_owned(),
                                    )
                                    .await?;
                                }
                            }
                            InteractiveKeyAction::SubmitComposer => {
                                if let Some(prompt_text) = state.composer.take_submit_text() {
                                    match client::parse_skill_directive(&prompt_text) {
                                        client::SkillDirectiveParseResult::Directive(directive) => {
                                            let outcome =
                                                state.active_skills.apply_directive(directive);
                                            state.skill_status_line = outcome.message;
                                            continue;
                                        }
                                        client::SkillDirectiveParseResult::InvalidUsage(
                                            message,
                                        ) => {
                                            state.skill_status_line = message;
                                            continue;
                                        }
                                        client::SkillDirectiveParseResult::NotADirective => {}
                                    }
                                    state.begin_user_submit();
                                    client::ChatSessionDriver::new(
                                        endpoint.clone(),
                                        session_id.clone(),
                                    )
                                    .with_active_skills(state.active_skills.to_vec())
                                    .submit_prompt(prompt_text)
                                    .await?;
                                }
                            }
                        }

                        if should_refresh_snapshot {
                            let snapshot = client::fetch_chat_workflow_snapshot(
                                endpoint.clone(),
                                session_id.clone(),
                            )
                            .await?;
                            state.apply_chat_snapshot(&snapshot);
                            after_sequence_no = state
                                .latest_sequence_no
                                .max(snapshot.session.runtime_event_count);
                        }
                    }
                    Event::Paste(text) => {
                        state.composer.insert_str(&text);
                    }
                    _ => {}
                }
            }
        }
        Result::<()>::Ok(())
    }
    .await;

    if guard.bracketed_paste_enabled {
        let _ = execute!(terminal.backend_mut(), DisableBracketedPaste);
        guard.bracketed_paste_enabled = false;
    }
    let leave_result = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    if leave_result.is_ok() {
        guard.alternate_entered = false;
    }
    let raw_result = disable_raw_mode();
    if raw_result.is_ok() {
        guard.raw_enabled = false;
    }

    result?;
    leave_result?;
    raw_result?;
    Ok(())
}

fn spawn_interactive_chat_event_watcher(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    chat_event_mode: client::ChatEventMode,
    event_tx: mpsc::Sender<client::ChatEventLoopBatch>,
    retry_delay: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut cursor = after_sequence_no;
        loop {
            let mut watcher = match client::chat_event_watcher(
                endpoint.clone(),
                session_id.clone(),
                cursor,
                client::ChatEventLoopConfig {
                    event_mode: chat_event_mode,
                    replay_limit: 64,
                    batch_limit: 16,
                    ..Default::default()
                },
            )
            .await
            {
                Ok(watcher) => watcher,
                Err(_) => {
                    tokio::time::sleep(retry_delay).await;
                    continue;
                }
            };

            loop {
                match watcher.next_batch().await {
                    Ok(batch) => {
                        advance_interactive_watch_cursor(&mut cursor, &batch);
                        if event_tx.send(batch).await.is_err() {
                            return;
                        }
                    }
                    Err(_) => {
                        tokio::time::sleep(retry_delay).await;
                        break;
                    }
                }
            }
        }
    })
}

fn advance_interactive_watch_cursor(cursor: &mut u64, batch: &client::ChatEventLoopBatch) {
    for event in &batch.events {
        if event.stream_terminal && event.replay_kind == "CURSOR_OUT_OF_RANGE" {
            *cursor = event.latest_sequence_no;
        } else {
            *cursor = (*cursor).max(event.sequence_no);
        }
    }
}

#[doc(hidden)]
pub fn spawn_interactive_chat_event_watcher_for_test(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    chat_event_mode: client::ChatEventMode,
    event_tx: mpsc::Sender<client::ChatEventLoopBatch>,
    retry_delay: Duration,
) -> tokio::task::JoinHandle<()> {
    spawn_interactive_chat_event_watcher(
        endpoint,
        session_id,
        after_sequence_no,
        chat_event_mode,
        event_tx,
        retry_delay,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractiveKeyAction {
    Noop,
    Exit,
    SubmitComposer,
    TranscriptTop,
    TranscriptBottom,
    Approve,
    Deny,
    Interrupt,
    Resume,
    CancelLatestTask,
}

fn trim_blank_lines_preview(text: &str) -> String {
    composer::trim_blank_lines_for_preview(text)
}

pub fn handle_interactive_key_event(
    state: &mut ui::InteractiveChatState,
    key: KeyEvent,
    transcript_max_scroll: u16,
) -> InteractiveKeyAction {
    const TRANSCRIPT_PAGE_STEP: u16 = 10;

    if key.kind != KeyEventKind::Press {
        return InteractiveKeyAction::Noop;
    }

    match (key.code, key.modifiers) {
        (KeyCode::Esc, _) => InteractiveKeyAction::Exit,
        // Transcript scroll keeps PageUp/PageDown/Home/End.
        // Callers must pass the real viewport max_scroll; u16::MAX breaks follow-bottom.
        (KeyCode::PageUp, _) => {
            state.scroll_transcript_up(TRANSCRIPT_PAGE_STEP, transcript_max_scroll);
            InteractiveKeyAction::Noop
        }
        (KeyCode::PageDown, _) => {
            state.scroll_transcript_down(TRANSCRIPT_PAGE_STEP, transcript_max_scroll);
            InteractiveKeyAction::Noop
        }
        (KeyCode::Home, _) => InteractiveKeyAction::TranscriptTop,
        (KeyCode::End, _) => InteractiveKeyAction::TranscriptBottom,
        (KeyCode::Char('a'), KeyModifiers::CONTROL) => InteractiveKeyAction::Approve,
        (KeyCode::Char('d'), KeyModifiers::CONTROL) => InteractiveKeyAction::Deny,
        (KeyCode::Char('i'), KeyModifiers::CONTROL) => InteractiveKeyAction::Interrupt,
        (KeyCode::Char('r'), KeyModifiers::CONTROL) => InteractiveKeyAction::Resume,
        (KeyCode::Char('x'), KeyModifiers::CONTROL) => InteractiveKeyAction::CancelLatestTask,
        (KeyCode::Char('u'), KeyModifiers::CONTROL) => {
            state.composer.clear();
            InteractiveKeyAction::Noop
        }
        (KeyCode::Enter, modifiers) if modifiers.contains(KeyModifiers::ALT) => {
            state.composer.insert_newline();
            InteractiveKeyAction::Noop
        }
        (KeyCode::Enter, _) | (KeyCode::Char('s'), KeyModifiers::CONTROL) => {
            // Chat tab / legacy loop call take_submit_text on SubmitComposer.
            // Return SubmitComposer only when non-empty after trim preview.
            if state.composer.is_empty()
                || trim_blank_lines_preview(&state.composer.display_text()).is_empty()
            {
                InteractiveKeyAction::Noop
            } else {
                state.scroll_transcript_bottom();
                InteractiveKeyAction::SubmitComposer
            }
        }
        (KeyCode::Up, _) => {
            state.composer.history_prev();
            InteractiveKeyAction::Noop
        }
        (KeyCode::Down, _) => {
            state.composer.history_next();
            InteractiveKeyAction::Noop
        }
        (KeyCode::Backspace, _) => {
            state.composer.backspace();
            InteractiveKeyAction::Noop
        }
        (KeyCode::Char(ch), modifiers)
            if modifiers.is_empty() || modifiers == KeyModifiers::SHIFT =>
        {
            state.composer.insert_char(ch);
            InteractiveKeyAction::Noop
        }
        _ => InteractiveKeyAction::Noop,
    }
}

pub fn handle_interactive_key_event_for_test(state: &mut ui::InteractiveChatState, key: KeyEvent) {
    let _ = handle_interactive_key_event(state, key, 0);
}

fn is_already_resolved_approval_error(error: &impl std::fmt::Display) -> bool {
    error
        .to_string()
        .contains("approval request already resolved")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

    #[test]
    fn ctrl_s_submits_composer() {
        let mut state = ui::InteractiveChatState::for_session("session-1".to_owned());
        state.composer.insert_str("draft");
        let action = handle_interactive_key_event(
            &mut state,
            KeyEvent {
                code: KeyCode::Char('s'),
                modifiers: KeyModifiers::CONTROL,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            },
            0,
        );

        assert_eq!(action, InteractiveKeyAction::SubmitComposer);
    }

    #[test]
    fn page_up_from_follow_bottom_moves_viewport_up_by_page() {
        let mut state = ui::InteractiveChatState::for_session("session-1".to_owned());
        assert_eq!(
            state.transcript_scroll_position,
            ui::TranscriptScrollPosition::FollowBottom
        );

        let max_scroll = 20u16;
        let action = handle_interactive_key_event(
            &mut state,
            KeyEvent {
                code: KeyCode::PageUp,
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            },
            max_scroll,
        );

        assert_eq!(action, InteractiveKeyAction::Noop);
        // Follow-bottom (None) + PageUp(10) must land at max_scroll - 10, not stay clamped at bottom.
        assert_eq!(state.current_transcript_scroll(max_scroll), 10);
        assert_eq!(
            state.transcript_scroll_position,
            ui::TranscriptScrollPosition::Offset(10)
        );
    }

    #[test]
    fn transcript_navigation_keys_adjust_scroll_offset() {
        let mut state = ui::InteractiveChatState::for_session("session-1".to_owned());
        state.transcript_scroll_position = ui::TranscriptScrollPosition::Offset(15);

        let action = handle_interactive_key_event(
            &mut state,
            KeyEvent {
                code: KeyCode::PageUp,
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            },
            15,
        );
        assert_eq!(action, InteractiveKeyAction::Noop);
        assert_eq!(
            state.transcript_scroll_position,
            ui::TranscriptScrollPosition::Offset(5)
        );

        let _ = handle_interactive_key_event(
            &mut state,
            KeyEvent {
                code: KeyCode::PageDown,
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            },
            15,
        );
        // Landing on max_scroll restores follow-bottom.
        assert_eq!(
            state.transcript_scroll_position,
            ui::TranscriptScrollPosition::FollowBottom
        );
        assert_eq!(state.current_transcript_scroll(15), 15);
    }

    #[test]
    fn transcript_navigation_page_and_boundary_keys_adjust_scroll_offset() {
        let mut state = ui::InteractiveChatState::for_session("session-1".to_owned());
        state.transcript_scroll_position = ui::TranscriptScrollPosition::Offset(12);

        let _ = handle_interactive_key_event(
            &mut state,
            KeyEvent {
                code: KeyCode::PageUp,
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            },
            12,
        );
        assert_eq!(
            state.transcript_scroll_position,
            ui::TranscriptScrollPosition::Offset(2)
        );

        let _ = handle_interactive_key_event(
            &mut state,
            KeyEvent {
                code: KeyCode::PageDown,
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            },
            12,
        );
        // Landing on max_scroll restores follow-bottom.
        assert_eq!(
            state.transcript_scroll_position,
            ui::TranscriptScrollPosition::FollowBottom
        );
        assert_eq!(state.current_transcript_scroll(12), 12);

        state.transcript_scroll_position = ui::TranscriptScrollPosition::Offset(12);
        let action = handle_interactive_key_event(
            &mut state,
            KeyEvent {
                code: KeyCode::Home,
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            },
            12,
        );
        assert_eq!(action, InteractiveKeyAction::TranscriptTop);
        state.scroll_transcript_top();
        assert_eq!(
            state.transcript_scroll_position,
            ui::TranscriptScrollPosition::Offset(0)
        );

        let action = handle_interactive_key_event(
            &mut state,
            KeyEvent {
                code: KeyCode::End,
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            },
            12,
        );
        assert_eq!(action, InteractiveKeyAction::TranscriptBottom);
        state.scroll_transcript_bottom();
        assert_eq!(
            state.transcript_scroll_position,
            ui::TranscriptScrollPosition::FollowBottom
        );
    }

    #[test]
    fn submit_action_restores_transcript_auto_follow() {
        let mut state = ui::InteractiveChatState::for_session("session-1".to_owned());
        state.composer.insert_str("draft");
        state.transcript_scroll_position = ui::TranscriptScrollPosition::Offset(7);

        let action = handle_interactive_key_event(
            &mut state,
            KeyEvent {
                code: KeyCode::Char('s'),
                modifiers: KeyModifiers::CONTROL,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            },
            0,
        );

        assert_eq!(action, InteractiveKeyAction::SubmitComposer);
        assert_eq!(
            state.transcript_scroll_position,
            ui::TranscriptScrollPosition::FollowBottom
        );
    }

    #[test]
    fn already_resolved_approval_errors_are_treated_as_non_fatal() {
        let error = anyhow::anyhow!(
            "status: FailedPrecondition, message: \"approval request already resolved\""
        );

        assert!(is_already_resolved_approval_error(&error));
    }
}

pub async fn run_chat_once_with_profile_for_test(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_chat_once_for_test(endpoint, session_id, width, height).await
}

pub async fn run_dashboard_once_with_profile_for_test(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    width: u16,
    height: u16,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_dashboard_once_for_test(endpoint, width, height).await
}
