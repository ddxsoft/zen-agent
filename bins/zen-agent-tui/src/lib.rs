pub mod client;
pub mod config;
pub mod ui;

use anyhow::Result;
use std::path::PathBuf;
use tokio::sync::mpsc;
use tokio::time::{sleep, Duration};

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

pub async fn run_dashboard_once_for_test(
    endpoint: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_status_snapshot(endpoint).await?;
    Ok(ui::render_status_to_string(&snapshot, width, height))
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
    let snapshot =
        client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone()).await?;
    let mut state = ui::InteractiveChatState::for_session(session_id.clone());
    state.apply_chat_snapshot(&snapshot);
    let mut after_sequence_no = snapshot.session.runtime_event_count;

    for action in actions {
        match action {
            InteractiveChatTestAction::Type(text) => state.composer_text.push_str(&text),
            InteractiveChatTestAction::Submit => {
                client::submit_prompt(
                    endpoint.clone(),
                    session_id.clone(),
                    state.composer_text.clone(),
                    vec![],
                )
                .await?;
                state.composer_text.clear();
            }
            InteractiveChatTestAction::Approve(note) => {
                if let Some(approval_request_id) = state.latest_approval_request_id.clone() {
                    client::respond_approval(
                        endpoint.clone(),
                        approval_request_id,
                        "approve".to_owned(),
                        note,
                    )
                    .await?;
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
                    .await?;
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
                client::interrupt_session(endpoint.clone(), session_id.clone()).await?;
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
                client::resume_session(endpoint.clone(), session_id.clone()).await?;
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
                let batch = client::watch_session_events_until(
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

pub async fn run_interactive_chat_terminal(endpoint: String, session_id: String) -> Result<()> {
    use crossterm::event::{self, Event, KeyCode, KeyModifiers};
    use crossterm::{
        execute,
        terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    };
    use ratatui::{backend::CrosstermBackend, Terminal};
    use std::io::stdout;

    let snapshot =
        client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone()).await?;
    let mut state = ui::InteractiveChatState::for_session(session_id.clone());
    state.apply_chat_snapshot(&snapshot);
    let mut after_sequence_no = snapshot.session.runtime_event_count;

    let (event_tx, mut event_rx) = mpsc::channel(32);
    let watch_endpoint = endpoint.clone();
    let watch_session_id = session_id.clone();
    tokio::spawn(async move {
        let mut cursor = after_sequence_no;
        loop {
            match client::watch_session_events_until(
                watch_endpoint.clone(),
                watch_session_id.clone(),
                cursor,
                64,
                16,
            )
            .await
            {
                Ok(batch) if batch.is_empty() => {
                    sleep(Duration::from_millis(250)).await;
                }
                Ok(batch) => {
                    cursor = batch
                        .last()
                        .map(|event| event.sequence_no)
                        .unwrap_or(cursor);
                    if event_tx.send(batch).await.is_err() {
                        break;
                    }
                }
                Err(_) => {
                    sleep(Duration::from_millis(500)).await;
                }
            }
        }
    });

    enable_raw_mode()?;
    let mut stdout = stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let result = async {
        loop {
            while let Ok(batch) = event_rx.try_recv() {
                for event in &batch {
                    state.apply_runtime_event(event);
                }
                after_sequence_no = batch
                    .last()
                    .map(|event| event.sequence_no)
                    .unwrap_or(after_sequence_no);
            }

            terminal.draw(|frame| ui::draw_interactive_chat(frame, &state))?;

            if event::poll(Duration::from_millis(50))? {
                if let Event::Key(key) = event::read()? {
                    match (key.code, key.modifiers) {
                        (KeyCode::Esc, _) => break,
                        (KeyCode::Char('a'), KeyModifiers::CONTROL) => {
                            if let Some(approval_request_id) =
                                state.latest_approval_request_id.clone()
                            {
                                client::respond_approval(
                                    endpoint.clone(),
                                    approval_request_id,
                                    "approve".to_owned(),
                                    "approved from tui".to_owned(),
                                )
                                .await?;
                            }
                        }
                        (KeyCode::Char('d'), KeyModifiers::CONTROL) => {
                            if let Some(approval_request_id) =
                                state.latest_approval_request_id.clone()
                            {
                                client::respond_approval(
                                    endpoint.clone(),
                                    approval_request_id,
                                    "deny".to_owned(),
                                    "denied from tui".to_owned(),
                                )
                                .await?;
                            }
                        }
                        (KeyCode::Char('i'), KeyModifiers::CONTROL) => {
                            client::interrupt_session(endpoint.clone(), session_id.clone()).await?;
                        }
                        (KeyCode::Char('r'), KeyModifiers::CONTROL) => {
                            client::resume_session(endpoint.clone(), session_id.clone()).await?;
                        }
                        (KeyCode::Char('x'), KeyModifiers::CONTROL) => {
                            if let Some(task_id) = state.latest_task_id.clone() {
                                client::cancel_task(
                                    endpoint.clone(),
                                    task_id,
                                    "canceled from tui".to_owned(),
                                )
                                .await?;
                            }
                        }
                        (KeyCode::Enter, _) => {
                            if !state.composer_text.is_empty() {
                                client::submit_prompt(
                                    endpoint.clone(),
                                    session_id.clone(),
                                    state.composer_text.clone(),
                                    vec![],
                                )
                                .await?;
                                state.composer_text.clear();
                            }
                        }
                        (KeyCode::Backspace, _) => {
                            state.composer_text.pop();
                        }
                        (KeyCode::Char(ch), modifiers)
                            if modifiers.is_empty() || modifiers == KeyModifiers::SHIFT =>
                        {
                            state.composer_text.push(ch);
                        }
                        _ => {}
                    }

                    let snapshot =
                        client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone())
                            .await?;
                    state.apply_chat_snapshot(&snapshot);
                    after_sequence_no = state
                        .latest_sequence_no
                        .max(snapshot.session.runtime_event_count);
                }
            }
        }
        Result::<()>::Ok(())
    }
    .await;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    result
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
