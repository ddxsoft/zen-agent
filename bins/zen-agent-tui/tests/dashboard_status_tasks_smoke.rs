use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::sleep;
use uuid::Uuid;
use zen_agent_tui::dashboard::status_tab::{
    render_status_tab_lines, StatusRefreshClock, StatusTab,
};
use zen_agent_tui::dashboard::tasks_tab::{render_tasks_tab_lines, TasksTab};
use zen_agent_tui::dashboard::{
    handle_dashboard_key, DashboardAction, DashboardPanels, DashboardState, DashboardTab,
    DashboardTabPanel,
};

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

fn read(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
        .unwrap_or_else(|err| panic!("failed to read {path}: {err}"))
}

fn status_snapshot() -> zen_agent_tui::client::ControlPlaneStatusSnapshot {
    zen_agent_tui::client::ControlPlaneStatusSnapshot {
        service_name: "zen-agent-service".to_owned(),
        status: "SERVING".to_owned(),
        crate_version: "0.12.1-test".to_owned(),
        protocol_version: "zenagent.control.v1".to_owned(),
        phase: "operator-dashboard".to_owned(),
        session_store_ready: true,
        supported_rpcs: vec![
            "HealthCheck".to_owned(),
            "ListTasks".to_owned(),
            "GetTaskDiagnostics".to_owned(),
        ],
        skill_packages: vec![],
        remote_registries: vec![],
        remote_staged_proposals: vec![],
    }
}

fn skill_catalog_projection() -> zen_agent_tui::client::SkillCatalogProjectionSnapshot {
    zen_agent_tui::client::SkillCatalogProjectionSnapshot {
        scope: zen_agent_tui::client::SkillCatalogScopeMetadataSnapshot {
            workspace_id: "workspace-test".to_owned(),
            source_roots: vec![
                zen_agent_tui::client::SkillCatalogSourceRootMetadataSnapshot {
                    source_kind: zen_agent_tui::client::SkillCatalogSourceKind::Workspace,
                    root_label: "workspace".to_owned(),
                },
            ],
            readiness_revision: "readiness:test".to_owned(),
        },
        generated_at: "2026-07-11T00:00:00Z".to_owned(),
        entries: vec![skill_catalog_entry(
            "skill.demo",
            zen_agent_tui::client::SkillCatalogAvailability::ReviewNeeded,
            zen_agent_tui::client::SkillCatalogReasonCode::NoActiveVersion,
        )],
    }
}

fn skill_catalog_entry(
    name: &str,
    availability: zen_agent_tui::client::SkillCatalogAvailability,
    reason: zen_agent_tui::client::SkillCatalogReasonCode,
) -> zen_agent_tui::client::SkillCatalogEntrySnapshot {
    zen_agent_tui::client::SkillCatalogEntrySnapshot {
        identity: zen_agent_tui::client::SkillCatalogEntryIdentitySnapshot {
            source_kind: zen_agent_tui::client::SkillCatalogSourceKind::Workspace,
            root_label: "workspace".to_owned(),
            relative_package_path: Some("skills/demo".to_owned()),
            stable_name: name.to_owned(),
        },
        display_name: "Demo".to_owned(),
        description: "Demo skill".to_owned(),
        category: "daily".to_owned(),
        tags: vec!["demo".to_owned()],
        format: zen_agent_tui::client::SkillCatalogPackageFormat::DirectorySkillPackage,
        runtime_state: "enabled".to_owned(),
        scan_verdict: zen_agent_tui::client::SkillCatalogScanVerdict::Allow,
        is_attachable: true,
        diagnostics: zen_agent_tui::client::SkillCatalogDiagnosticsSummarySnapshot {
            posture: "clean".to_owned(),
            highest_severity: None,
            reason_codes: vec![],
            issue_count: 0,
            source_categories: vec![],
        },
        readiness: zen_agent_tui::client::SkillCatalogReadinessSummarySnapshot {
            posture: "ready".to_owned(),
            missing_requirement_kinds: vec![],
            missing_requirement_names: vec![],
            reason_codes: vec![],
        },
        effectiveness: zen_agent_tui::client::SkillCatalogEffectivenessSummarySnapshot {
            feedback: None,
            posture: "insufficient_data".to_owned(),
            usage_count: 0,
            success_count: 0,
            failure_count: 0,
            reason_codes: vec![],
        },
        lifecycle: zen_agent_tui::client::SkillCatalogLifecycleSummarySnapshot {
            has_registry_entry: false,
            has_active_version: false,
            rollback_available: false,
            readiness_posture: "review_needed".to_owned(),
        },
        availability,
        reason_codes: vec![reason],
        next_action: zen_agent_tui::client::SkillCatalogActionCode::ReviewLifecycle,
        shadowed_sources: vec![],
        human_summary: "Demo needs lifecycle review.".to_owned(),
    }
}
#[test]
fn status_tab_renders_service_health() {
    let snapshot = status_snapshot();
    let rendered = render_status_tab_lines(Some(&snapshot), None, true, None).join("\n");

    assert!(rendered.contains("Active: Status"));
    assert!(rendered.contains("service: zen-agent-service"));
    assert!(rendered.contains("status: SERVING"));
    assert!(rendered.contains("protocol: zenagent.control.v1"));
    assert!(rendered.contains("session_store_ready: true"));
    assert!(rendered.contains("r: refresh"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("Bearer "));
}

#[test]
fn status_tab_renders_unified_skill_catalog_summary() {
    let rendered = render_status_tab_lines(
        Some(&status_snapshot()),
        Some(&skill_catalog_projection()),
        true,
        None,
    )
    .join("\n");

    assert!(rendered.contains("Unified Skills"));
    assert!(rendered.contains("skill.demo"));
    assert!(rendered.contains("skill.catalog.review_needed"));
    assert!(rendered.contains("skill.catalog.no_active_version"));
    assert!(rendered.contains("catalog_generated_at: 2026-07-11T00:00:00Z"));
    assert!(!rendered.contains("skills/demo/SKILL.md"));
    assert!(!rendered.contains("Bearer "));
    assert!(!rendered.contains("secret"));
}

#[test]
fn status_tab_catalog_empty_state_is_operator_readable() {
    let rendered = render_status_tab_lines(Some(&status_snapshot()), None, true, None).join("\n");

    assert!(rendered.contains("Unified Skills"));
    assert!(rendered.contains("skill catalog has not been loaded"));
}
#[test]
fn status_tab_empty_state_is_operator_readable() {
    let rendered = render_status_tab_lines(None, None, true, None).join("\n");

    assert!(rendered.contains("Active: Status"));
    assert!(rendered.contains("status snapshot has not been loaded"));
    assert!(rendered.contains("r: refresh"));
}

#[test]
fn status_refresh_clock_pauses_when_tab_unfocused() {
    let mut clock = StatusRefreshClock::new(Duration::from_secs(2));
    assert!(!clock.is_focused());

    clock.on_focus();
    assert!(clock.is_focused());
    assert!(clock.should_refresh());

    clock.mark_refreshed();
    assert!(!clock.should_refresh());

    clock.on_blur();
    assert!(!clock.is_focused());
    assert!(!clock.should_refresh());
}

#[test]
fn status_refresh_clock_throttles_failed_attempts_without_success() {
    let mut clock = StatusRefreshClock::new(Duration::from_secs(60));
    clock.on_focus();

    assert!(clock.should_refresh());
    clock.mark_attempted();

    assert!(!clock.should_refresh());
}

#[test]
fn status_tab_r_key_requests_refresh_without_global_conflict() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Status,
        None,
    );
    let mut panels =
        DashboardPanels::new(vec![Box::new(StatusTab::with_snapshot(status_snapshot()))]);

    assert_eq!(
        handle_dashboard_key(
            &mut state,
            &mut panels,
            key(KeyCode::Char('r'), KeyModifiers::NONE),
        ),
        DashboardAction::None
    );
    assert!(state.status_line.contains("Status refresh requested"));
}

fn task_snapshot(
    task_id: &str,
    session_id: &str,
    state: &str,
) -> zen_agent_tui::client::TaskSnapshot {
    zen_agent_tui::client::TaskSnapshot {
        task_id: task_id.to_owned(),
        session_id: session_id.to_owned(),
        lifecycle_state: state.to_owned(),
        workspace_id: "workspace-1".to_owned(),
        input_text: format!("input for {task_id}"),
        task_event_count: 3,
        last_event_type: "TaskTransitioned".to_owned(),
        latest_approval_request_id: String::new(),
        latest_approval_request_state: "NONE".to_owned(),
        latest_background_job_id: String::new(),
        latest_background_job_state: "NONE".to_owned(),
    }
}

#[test]
fn tasks_tab_lists_active_tasks() {
    let tasks = vec![
        task_snapshot("task-1", "session-a", "RUNNING"),
        task_snapshot("task-2", "session-b", "WAITING_APPROVAL"),
    ];

    let rendered = render_tasks_tab_lines(&tasks, 1, false).join("\n");

    assert!(rendered.contains("Active: Tasks"));
    assert!(rendered.contains("task-1"));
    assert!(rendered.contains("task-2"));
    assert!(rendered.contains("> WAITING_APPROVAL"));
    assert!(rendered.contains("Enter: detail"));
}

#[test]
fn tasks_tab_empty_state_is_operator_readable() {
    let rendered = render_tasks_tab_lines(&[], 0, false).join("\n");

    assert!(rendered.contains("Active: Tasks"));
    assert!(rendered.contains("no tasks reported by service"));
}

#[test]
fn tasks_tab_r_key_requests_refresh_after_initial_load() {
    let mut tab = TasksTab::with_tasks(vec![task_snapshot("task-1", "session-a", "RUNNING")]);

    assert!(!tab.refresh_requested());

    let action = tab.handle_key(key(KeyCode::Char('r'), KeyModifiers::NONE));

    assert!(matches!(
        action,
        zen_agent_tui::dashboard::TabAction::Status(_)
    ));
    assert!(tab.refresh_requested());
    tab.mark_refresh_attempted();
    assert!(!tab.refresh_requested());
}

#[test]
fn tasks_tab_selection_moves_and_enter_opens_detail_section() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Tasks,
        None,
    );
    let mut panels = DashboardPanels::new(vec![Box::new(TasksTab::with_tasks(vec![
        task_snapshot("task-1", "session-a", "RUNNING"),
        task_snapshot("task-2", "session-b", "WAITING_APPROVAL"),
    ]))]);

    assert_eq!(
        handle_dashboard_key(
            &mut state,
            &mut panels,
            key(KeyCode::Down, KeyModifiers::NONE),
        ),
        DashboardAction::None
    );
    assert!(state.status_line.contains("selected task task-2"));

    assert_eq!(
        handle_dashboard_key(
            &mut state,
            &mut panels,
            key(KeyCode::Enter, KeyModifiers::NONE),
        ),
        DashboardAction::None
    );
    assert!(state.status_line.contains("opened task detail task-2"));

    let rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&state, &panels, 140, 30);
    assert!(rendered.contains("Task Detail"));
    assert!(rendered.contains("task_id: task-2"));
    assert!(rendered.contains("session_id: session-b"));
}

#[test]
fn tasks_tab_detail_redacts_sensitive_input_text() {
    let mut task = task_snapshot("task-1", "session-a", "RUNNING");
    task.input_text = [
        "deploy with ",
        "Bearer",
        " secret-token and pass",
        "word=plain",
    ]
    .concat();
    let tasks = vec![task];

    let rendered = render_tasks_tab_lines(&tasks, 0, true).join("\n");

    assert!(rendered.contains("Task Detail"));
    assert!(rendered.contains("input: REDACTED"));
    assert!(!rendered.contains("secret-token"));
    assert!(!rendered.contains("password=plain"));
}

#[test]
fn tasks_tab_esc_closes_detail_section_without_quitting_dashboard() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Tasks,
        None,
    );
    let mut panels =
        DashboardPanels::new(vec![Box::new(TasksTab::with_tasks(vec![task_snapshot(
            "task-1",
            "session-a",
            "RUNNING",
        )]))]);

    let _ = handle_dashboard_key(
        &mut state,
        &mut panels,
        key(KeyCode::Enter, KeyModifiers::NONE),
    );
    let _ = handle_dashboard_key(
        &mut state,
        &mut panels,
        key(KeyCode::Esc, KeyModifiers::NONE),
    );

    assert_eq!(state.active_tab, DashboardTab::Tasks);
    assert!(state.status_line.contains("closed task detail"));
}

#[test]
fn m2_dashboard_panels_replace_status_and_tasks_placeholders() {
    let state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Status,
        None,
    );
    let panels = DashboardPanels::operator_m2();
    let rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&state, &panels, 140, 30);

    assert!(rendered.contains("Active: Status"));
    assert!(rendered.contains("status snapshot has not been loaded"));
    assert!(!rendered.contains("Status panel will be implemented in V0.12.1-M2"));
}

#[test]
fn m2_dashboard_keeps_later_tabs_static() {
    let state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Chat,
        Some("session-1".to_owned()),
    );
    let panels = DashboardPanels::operator_m2();
    let rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&state, &panels, 140, 30);

    assert!(rendered.contains("Active: Chat"));
    assert!(rendered.contains("Chat panel will be implemented in V0.12.1-M3"));
}

#[test]
fn run_dashboard_mounts_operator_m5_panels_after_diagnostics_embed() {
    let source = read("src/dashboard/mod.rs");
    assert!(source.contains("DashboardPanels::operator_m5(session_id.clone(), skill_names)"));
    assert!(!source.contains("let mut panels = DashboardPanels::operator_m4(session_id.clone())"));
    assert!(!source.contains("let mut panels = DashboardPanels::operator_m3(session_id.clone())"));
    assert!(!source.contains("let mut panels = DashboardPanels::operator_m2();"));
    assert!(!source.contains("let mut panels = DashboardPanels::static_skeleton();"));
}

#[test]
fn m2_panel_setters_apply_real_snapshots() {
    let state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Status,
        None,
    );
    let mut panels = DashboardPanels::operator_m2();

    assert!(panels.set_status_snapshot(status_snapshot()));
    let rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&state, &panels, 140, 30);

    assert!(rendered.contains("service: zen-agent-service"));
    assert!(rendered.contains("status: SERVING"));

    let mut task_state = state.clone();
    task_state.active_tab = DashboardTab::Tasks;
    assert!(!panels.tasks_loaded());
    assert!(panels.set_tasks(vec![task_snapshot("task-1", "session-a", "RUNNING",)]));
    assert!(panels.tasks_loaded());

    let rendered = zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(
        &task_state,
        &panels,
        140,
        30,
    );
    assert!(rendered.contains("task-1"));
}

#[test]
fn production_dashboard_source_uses_nonblocking_status_tasks_data_pump() {
    let source = read("src/dashboard/mod.rs");

    assert!(source.contains("enum DashboardDataEvent"));
    assert!(source.contains("struct DashboardRefreshState"));
    assert!(source.contains("tokio::spawn"));
    assert!(source.contains("fetch_status_snapshot"));
    assert!(source.contains("fetch_tasks_snapshot"));
    assert!(source.contains("try_recv"));
    assert!(source.contains("schedule_dashboard_data_refresh"));
    assert!(source.contains("drain_dashboard_data_events"));
}

#[test]
fn data_pump_drain_applies_completed_snapshot_events_to_mounted_panels() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Status,
        None,
    );
    let mut panels = DashboardPanels::operator_m2();
    let mut refresh = zen_agent_tui::dashboard::DashboardRefreshState::default();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

    tx.send(zen_agent_tui::dashboard::DashboardDataEvent::Status(Ok(
        status_snapshot(),
    )))
    .expect("send status event");
    tx.send(zen_agent_tui::dashboard::DashboardDataEvent::Tasks(Ok(
        vec![task_snapshot("task-1", "session-a", "RUNNING")],
    )))
    .expect("send tasks event");

    zen_agent_tui::dashboard::drain_dashboard_data_events(
        &mut state,
        &mut panels,
        &mut refresh,
        &mut rx,
    );

    let rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&state, &panels, 140, 30);
    assert!(rendered.contains("service: zen-agent-service"));

    state.active_tab = DashboardTab::Tasks;
    let rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&state, &panels, 140, 30);
    assert!(rendered.contains("task-1"));
}

#[test]
fn data_pump_drain_applies_skill_catalog_to_status_panel() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Status,
        None,
    );
    let mut panels = DashboardPanels::operator_m2();
    let mut refresh = zen_agent_tui::dashboard::DashboardRefreshState::default();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

    tx.send(zen_agent_tui::dashboard::DashboardDataEvent::Status(Ok(
        status_snapshot(),
    )))
    .expect("send status event");
    tx.send(zen_agent_tui::dashboard::DashboardDataEvent::SkillCatalog(
        Ok(skill_catalog_projection()),
    ))
    .expect("send skill catalog event");

    zen_agent_tui::dashboard::drain_dashboard_data_events(
        &mut state,
        &mut panels,
        &mut refresh,
        &mut rx,
    );

    let rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&state, &panels, 140, 30);
    assert!(rendered.contains("service: zen-agent-service"));
    assert!(rendered.contains("skill.demo"));
    assert!(rendered.contains("skill.catalog.review_needed"));
}

#[tokio::test]
async fn dashboard_status_tab_renders_service_health_from_client() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    wait_for_serving(&endpoint).await?;

    let rendered =
        zen_agent_tui::run_dashboard_status_once_for_test(endpoint.clone(), 180, 40).await?;

    assert!(rendered.contains("Zen Agent Dashboard"));
    assert!(rendered.contains("Active: Status"));
    assert!(rendered.contains("zen-agent-service"));
    assert!(rendered.contains("SERVING"));
    assert!(rendered.contains("ListTasks"));
    assert!(!rendered.contains("Status panel will be implemented in V0.12.1-M2"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn dashboard_tasks_tab_renders_service_owned_tasks() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    wait_for_serving(&endpoint).await?;
    let first = start_session(endpoint.clone()).await?;
    let second = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), first, "background:echo queued work").await?;
    submit_prompt(endpoint.clone(), second, "approval:deploy prod").await?;

    let rendered =
        zen_agent_tui::run_dashboard_tasks_once_for_test(endpoint.clone(), 180, 40).await?;

    assert!(rendered.contains("Zen Agent Dashboard"));
    assert!(rendered.contains("Active: Tasks"));
    assert!(rendered.contains("WAITING_APPROVAL"));
    assert!(rendered.contains("PLANNED") || rendered.contains("COMPLETED"));
    assert!(!rendered.contains("Tasks panel will be implemented in V0.12.1-M2"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

async fn start_session(endpoint: String) -> Result<String> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, StartSessionRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    Ok(started.session_id)
}

async fn submit_prompt(endpoint: String, session_id: String, prompt_text: &str) -> Result<()> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, SubmitPromptRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    client
        .submit_prompt(SubmitPromptRequest {
            session_id,
            prompt_text: prompt_text.to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;
    Ok(())
}

async fn spawn_test_server() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    spawn_test_server_with_database(&temp_sqlite_database_url("dashboard-status-tasks")).await
}

async fn spawn_test_server_with_database(
    database_url: &str,
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let endpoint = format!("http://{}", addr);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let database_url = database_url.to_owned();
    let workspace_root = temp_workspace_root("dashboard-status-tasks-workspace")?;

    let server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_shutdown_database_url_workspace_root(
            listener,
            database_url,
            workspace_root,
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });

    Ok((endpoint, shutdown_tx, server_task))
}

async fn wait_for_serving(endpoint: &str) -> Result<()> {
    use zen_agent_proto::control::{
        health_control_client::HealthControlClient, HealthCheckRequest,
    };

    for _ in 0..40 {
        if let Ok(mut client) = HealthControlClient::connect(endpoint.to_owned()).await {
            if let Ok(reply) = client.check(HealthCheckRequest {}).await {
                if reply.into_inner().status == "SERVING" {
                    return Ok(());
                }
            }
        }
        sleep(Duration::from_millis(50)).await;
    }

    anyhow::bail!("service never reached SERVING")
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn temp_workspace_root(name: &str) -> Result<PathBuf> {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}

#[test]
fn production_dashboard_catalog_refresh_uses_independent_ttl() {
    let source = read("src/dashboard/mod.rs");
    // verify the 30s TTL constant or comparison is present
    assert!(source.contains("last_catalog_fetch"));
    assert!(
        source.contains("Duration::from_secs(30)") || source.contains("CATALOG_TTL"),
        "catalog refresh must have a 30s TTL"
    );
    // verify drain sets last_catalog_fetch
    assert!(source.contains("last_catalog_fetch = Some("));
}

#[test]
fn status_tab_catalog_error_shows_in_content_area() {
    // Simulate a catalog error without a snapshot
    let mut tab = zen_agent_tui::dashboard::status_tab::StatusTab::new(Duration::from_secs(2));
    tab.set_catalog_error("connection refused".to_owned());
    // The error must appear in the lines produced by the tab
    let state = zen_agent_tui::dashboard::DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        zen_agent_tui::dashboard::DashboardTab::Status,
        None,
    );
    let lines = zen_agent_tui::dashboard::DashboardTabPanel::draw_lines(&tab, &state).join("\n");
    assert!(lines.contains("skill catalog error"));
    assert!(lines.contains("operator_fetch_failed"));
    assert!(!lines.contains("connection refused"));
}

#[test]
fn status_tab_uses_shared_skill_catalog_projector_not_legacy_ui_formatter() {
    let source = read("src/dashboard/status_tab.rs");
    assert!(source.contains("project_skill_catalog_status"));
    assert!(!source.contains("ui::render_skill_catalog_summary_lines"));
}

#[test]
fn status_tab_catalog_error_cleared_on_successful_load() {
    let mut tab = zen_agent_tui::dashboard::status_tab::StatusTab::new(Duration::from_secs(2));
    tab.set_catalog_error("previous error".to_owned());
    tab.set_skill_catalog(skill_catalog_projection());
    let state = zen_agent_tui::dashboard::DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        zen_agent_tui::dashboard::DashboardTab::Status,
        None,
    );
    let lines = zen_agent_tui::dashboard::DashboardTabPanel::draw_lines(&tab, &state).join("\n");
    assert!(!lines.contains("previous error"));
    assert!(lines.contains("skill.demo"));
}
