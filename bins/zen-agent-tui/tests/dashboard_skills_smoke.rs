use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use zen_agent_tui::dashboard::{
    keys, DashboardAction, DashboardPanels, DashboardState, DashboardTab,
};

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent {
        code,
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

#[test]
fn f7_selects_additive_skills_tab() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Status,
        Some("session-1".to_owned()),
    );

    assert_eq!(
        keys::handle_global_key(&mut state, key(KeyCode::F(7))),
        DashboardAction::SwitchTab(DashboardTab::Skills)
    );
    assert_eq!(state.active_tab, DashboardTab::Skills);
    assert_eq!(DashboardTab::ALL.len(), 7);
    assert_eq!(DashboardTab::Skills.label(), "F7 Skills");
}

#[test]
fn operator_panels_mount_skills_without_replacing_existing_tabs() {
    let mut panels = DashboardPanels::operator_m5(Some("session-1".to_owned()), vec![]);
    for tab in DashboardTab::ALL {
        assert!(panels.has_panel_for_test(tab), "missing panel for {tab:?}");
    }
}
