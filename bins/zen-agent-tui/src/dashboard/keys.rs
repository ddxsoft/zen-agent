use super::{DashboardAction, DashboardState, DashboardTab};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

pub fn tab_from_function_key(code: KeyCode) -> Option<DashboardTab> {
    match code {
        KeyCode::F(1) => Some(DashboardTab::Status),
        KeyCode::F(2) => Some(DashboardTab::Tasks),
        KeyCode::F(3) => Some(DashboardTab::Chat),
        KeyCode::F(4) => Some(DashboardTab::Channels),
        KeyCode::F(5) => Some(DashboardTab::Mcp),
        KeyCode::F(6) => Some(DashboardTab::Diagnostics),
        KeyCode::F(7) => Some(DashboardTab::Skills),
        _ => None,
    }
}

pub fn handle_global_key(state: &mut DashboardState, key: KeyEvent) -> DashboardAction {
    if key.kind != KeyEventKind::Press {
        return DashboardAction::None;
    }

    if let Some(tab) = tab_from_function_key(key.code) {
        state.active_tab = tab;
        state.status_line = format!("active tab: {}", tab.title());
        return DashboardAction::SwitchTab(tab);
    }

    match (key.code, key.modifiers) {
        (KeyCode::Char('q'), KeyModifiers::CONTROL) => DashboardAction::Quit,
        (KeyCode::Char('?'), _) => {
            state.help_overlay = !state.help_overlay;
            DashboardAction::ToggleHelp
        }
        (KeyCode::Esc, _) if state.help_overlay => {
            state.help_overlay = false;
            DashboardAction::CloseHelp
        }
        (KeyCode::Esc, _) => DashboardAction::None,
        _ => DashboardAction::None,
    }
}
