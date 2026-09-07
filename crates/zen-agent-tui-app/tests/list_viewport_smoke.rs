use zen_agent_tui_app::viewport::{ensure_selected_visible, ListViewport};

#[test]
fn selection_below_window_moves_viewport_to_keep_it_visible() {
    assert_eq!(
        ensure_selected_visible(50, Some(20), 0, 5),
        ListViewport { start: 16, end: 21 }
    );
}

#[test]
fn selection_above_window_moves_viewport_back_to_selected() {
    assert_eq!(
        ensure_selected_visible(50, Some(3), 20, 5),
        ListViewport { start: 3, end: 8 }
    );
}

#[test]
fn empty_or_zero_height_windows_are_empty() {
    assert_eq!(
        ensure_selected_visible(0, None, 9, 5),
        ListViewport { start: 0, end: 0 }
    );
    assert_eq!(
        ensure_selected_visible(10, Some(4), 2, 0),
        ListViewport { start: 0, end: 0 }
    );
}
