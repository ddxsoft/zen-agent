#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ListViewport {
    pub start: usize,
    pub end: usize,
}

pub fn ensure_selected_visible(
    len: usize,
    selected: Option<usize>,
    current_start: usize,
    capacity: usize,
) -> ListViewport {
    if len == 0 || capacity == 0 {
        return ListViewport::default();
    }
    let selected = selected.unwrap_or(0).min(len - 1);
    let max_start = len.saturating_sub(capacity);
    let start = if selected < current_start {
        selected
    } else if selected >= current_start.saturating_add(capacity) {
        selected.saturating_add(1).saturating_sub(capacity)
    } else {
        current_start
    }
    .min(max_start);
    ListViewport {
        start,
        end: start.saturating_add(capacity).min(len),
    }
}
