use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use std::fs;
use std::path::Path;
use zen_agent_tui::dashboard::{
    keys, DashboardAction, DashboardPanels, DashboardState, DashboardTab, DashboardTabPanel,
    TabAction,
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

#[test]
fn default_dashboard_state_uses_status_tab() {
    let state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Status,
        None,
    );

    assert_eq!(state.active_tab, DashboardTab::Status);
    assert!(!state.help_overlay);
    assert_eq!(state.session_id, None);
}

#[test]
fn f_keys_switch_tabs() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Status,
        Some("session-1".to_owned()),
    );

    assert_eq!(
        keys::handle_global_key(&mut state, key(KeyCode::F(3), KeyModifiers::NONE)),
        DashboardAction::SwitchTab(DashboardTab::Chat)
    );
    assert_eq!(state.active_tab, DashboardTab::Chat);

    assert_eq!(
        keys::handle_global_key(&mut state, key(KeyCode::F(6), KeyModifiers::NONE)),
        DashboardAction::SwitchTab(DashboardTab::Diagnostics)
    );
    assert_eq!(state.active_tab, DashboardTab::Diagnostics);
}

#[test]
fn help_overlay_and_ctrl_q_are_global() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Chat,
        Some("session-1".to_owned()),
    );

    assert_eq!(
        keys::handle_global_key(&mut state, key(KeyCode::Char('?'), KeyModifiers::SHIFT)),
        DashboardAction::ToggleHelp
    );
    assert!(state.help_overlay);

    assert_eq!(
        keys::handle_global_key(&mut state, key(KeyCode::Esc, KeyModifiers::NONE)),
        DashboardAction::CloseHelp
    );
    assert!(!state.help_overlay);

    assert_eq!(
        keys::handle_global_key(&mut state, key(KeyCode::Char('q'), KeyModifiers::CONTROL)),
        DashboardAction::Quit
    );
}

#[test]
fn esc_without_overlay_does_not_quit_dashboard() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Chat,
        Some("session-1".to_owned()),
    );

    assert_eq!(
        keys::handle_global_key(&mut state, key(KeyCode::Esc, KeyModifiers::NONE)),
        DashboardAction::None
    );
    assert_eq!(state.active_tab, DashboardTab::Chat);
}

#[test]
fn dashboard_skeleton_renders_tab_bar_and_active_content() {
    let state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Channels,
        Some("session-1".to_owned()),
    );

    let rendered = zen_agent_tui::dashboard::render_dashboard_to_string(&state, 100, 24);
    assert!(rendered.contains("F1 Status"));
    assert!(rendered.contains("F4 Channels"));
    assert!(rendered.contains("Active: Channels"));
    assert!(rendered.contains("Channels panel will be implemented in V0.12.1-M4"));
    assert!(rendered.contains("Ctrl+Q quit"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("Bearer "));
}

#[test]
fn dashboard_skeleton_redacts_sensitive_endpoint_and_session_text() {
    let token_key = ["tenant", "_access", "_token", "="].join("");
    let app_secret_key = ["app", "_secret", "="].join("");
    let bearer_prefix = ["Bear", "er "].join("");
    let state = DashboardState::new(
        format!("http://user:secret@example.test:50051?{token_key}top-secret&safe=1"),
        DashboardTab::Status,
        Some(format!(
            "session-1 {app_secret_key}hidden {bearer_prefix}live-token"
        )),
    );

    let rendered = zen_agent_tui::dashboard::render_dashboard_to_string(&state, 120, 24);
    assert!(rendered.contains("REDACTED"));
    assert!(!rendered.contains("secret"));
    assert!(!rendered.contains("top-secret"));
    assert!(!rendered.contains("hidden"));
    assert!(!rendered.contains("live-token"));
    assert!(!rendered.contains("Bearer "));
}

#[test]
fn help_overlay_renders_global_key_contract() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Chat,
        None,
    );
    state.help_overlay = true;

    let rendered = zen_agent_tui::dashboard::render_dashboard_to_string(&state, 100, 24);
    assert!(rendered.contains("Dashboard Help"));
    assert!(rendered.contains("F1-F7"));
    assert!(rendered.contains("Esc closes this help"));
    assert!(rendered.contains("Esc without overlay does not quit Dashboard"));
    assert!(rendered.contains("Chat session sidebar: Ctrl+E toggle"));
}

#[tokio::test]
async fn dashboard_skeleton_helper_defaults_to_status_tab() -> anyhow::Result<()> {
    let rendered = zen_agent_tui::run_dashboard_skeleton_once_for_test(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Status,
        None,
        100,
        24,
    )
    .await?;

    assert!(rendered.contains("Active: Status"));
    assert!(rendered.contains("Status panel will be implemented in V0.12.1-M2"));
    Ok(())
}

#[test]
fn existing_dashboard_once_helper_signature_is_preserved_for_status_smoke() {
    let lib = read("src/lib.rs").replace("\r\n", "\n");
    assert!(lib.contains("pub async fn run_dashboard_once_for_test("));
    assert!(lib.contains("endpoint: String,\n    width: u16,\n    height: u16"));
    assert!(lib.contains("ui::render_status_to_string"));
}

#[test]
fn dashboard_module_owns_single_terminal_event_loop() {
    let dashboard = read("src/dashboard/mod.rs");
    let keys = read("src/dashboard/keys.rs");

    assert_eq!(
        dashboard
            .matches("execute!(stdout, EnterAlternateScreen)")
            .count(),
        1,
        "dashboard/mod.rs should own exactly one alternate-screen entry"
    );
    assert_eq!(
        dashboard.matches("event::poll").count(),
        1,
        "dashboard/mod.rs should own exactly one event poll loop"
    );
    assert!(!keys.contains("EnterAlternateScreen"));
    assert!(!keys.contains("event::poll"));
}

#[test]
fn dashboard_terminal_cleanup_flags_clear_after_successful_cleanup() {
    let dashboard = read("src/dashboard/mod.rs");
    let leave_index = dashboard
        .find("execute!(terminal.backend_mut(), LeaveAlternateScreen)")
        .expect("dashboard should explicitly leave alternate screen");
    let alternate_flag_index = dashboard
        .find("guard.alternate_entered = false")
        .expect("dashboard should clear alternate guard flag");
    assert!(
        leave_index < alternate_flag_index,
        "alternate-screen guard flag must be cleared after LeaveAlternateScreen succeeds"
    );

    let disable_index = dashboard
        .find("let raw_result = disable_raw_mode()")
        .expect("dashboard should explicitly disable raw mode");
    let raw_flag_index = dashboard
        .find("guard.raw_enabled = false")
        .expect("dashboard should clear raw-mode guard flag");
    assert!(
        disable_index < raw_flag_index,
        "raw-mode guard flag must be cleared after disable_raw_mode succeeds"
    );
}

#[test]
fn dashboard_does_not_call_legacy_interactive_chat_terminal() {
    let dashboard = read("src/dashboard/mod.rs");
    assert!(
        !dashboard.contains("run_interactive_chat_terminal"),
        "Dashboard Chat tab must not nest the legacy full-screen chat loop"
    );
}

#[derive(Debug)]
struct RecordingPanel {
    tab: DashboardTab,
    key_count: usize,
    focus_count: usize,
    blur_count: usize,
}

impl RecordingPanel {
    fn new(tab: DashboardTab) -> Self {
        Self {
            tab,
            key_count: 0,
            focus_count: 0,
            blur_count: 0,
        }
    }
}

impl DashboardTabPanel for RecordingPanel {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn tab(&self) -> DashboardTab {
        self.tab
    }

    fn draw_lines(&self, _state: &DashboardState) -> Vec<String> {
        vec![format!("panel {:?}", self.tab)]
    }

    fn handle_key(&mut self, _key: KeyEvent) -> TabAction {
        self.key_count += 1;
        TabAction::Status(format!("local keys={}", self.key_count))
    }

    fn on_focus(&mut self) {
        self.focus_count += 1;
    }

    fn on_blur(&mut self) {
        self.blur_count += 1;
    }
}

#[test]
fn mounted_panels_receive_local_keys_after_global_routing_and_focus_changes() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Status,
        None,
    );
    let mut panels = DashboardPanels::new(vec![
        Box::new(RecordingPanel::new(DashboardTab::Status)),
        Box::new(RecordingPanel::new(DashboardTab::Chat)),
    ]);

    assert_eq!(
        zen_agent_tui::dashboard::handle_dashboard_key(
            &mut state,
            &mut panels,
            key(KeyCode::F(3), KeyModifiers::NONE),
        ),
        DashboardAction::SwitchTab(DashboardTab::Chat)
    );
    assert_eq!(state.active_tab, DashboardTab::Chat);
    assert!(state.status_line.contains("active tab: Chat"));

    assert_eq!(
        zen_agent_tui::dashboard::handle_dashboard_key(
            &mut state,
            &mut panels,
            key(KeyCode::Char('x'), KeyModifiers::NONE),
        ),
        DashboardAction::None
    );
    assert_eq!(state.status_line, "local keys=1");
}

#[test]
fn default_launch_is_dashboard_status_tab() {
    let mode = zen_agent_tui::dashboard::resolve_launch_mode(None, None);
    assert_eq!(
        mode,
        zen_agent_tui::dashboard::LaunchMode::Dashboard(DashboardTab::Status)
    );
}

#[test]
fn tab_flag_selects_initial_dashboard_tab() {
    let mode = zen_agent_tui::dashboard::resolve_launch_mode(
        None,
        Some(zen_agent_tui::dashboard::DashboardTabArg::Mcp),
    );
    assert_eq!(
        mode,
        zen_agent_tui::dashboard::LaunchMode::Dashboard(DashboardTab::Mcp)
    );
}

#[test]
fn legacy_view_flag_still_works() {
    let mode = zen_agent_tui::dashboard::resolve_launch_mode(
        Some(zen_agent_tui::dashboard::DashboardView::Chat),
        Some(zen_agent_tui::dashboard::DashboardTabArg::Mcp),
    );
    assert_eq!(
        mode,
        zen_agent_tui::dashboard::LaunchMode::Legacy(zen_agent_tui::dashboard::DashboardView::Chat)
    );
}

#[test]
fn launch_facade_routes_omitted_view_to_dashboard() {
    let main = read("src/main.rs");
    let launch = read("src/launch.rs");
    assert!(main.contains("view: Option<View>"));
    assert!(main.contains("tab: Option<zen_agent_tui::dashboard::DashboardTabArg>"));
    assert!(main.contains("zen_agent_tui::launch(cli.into_launch_request()).await"));
    assert!(launch.contains("LaunchMode::Dashboard(initial_tab)"));
    assert!(launch.contains("crate::dashboard::run_dashboard"));
}
