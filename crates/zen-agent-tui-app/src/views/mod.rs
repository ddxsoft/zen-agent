pub(crate) mod channels;
mod diagnostics;
mod mcp;
pub(crate) mod skills;
mod status;
pub(crate) mod tasks;

use ratatui::layout::Rect;
use ratatui::Frame;

use crate::app::{AppState, Route, WorkViewKind};
use crate::widgets::RenderContext;

pub fn render(frame: &mut Frame<'_>, area: Rect, state: &AppState, context: &RenderContext<'_>) {
    match state.route {
        Route::WorkView(WorkViewKind::Status) => status::render(frame, area, state, context),
        Route::WorkView(WorkViewKind::Tasks) => tasks::render(frame, area, state, context),
        Route::WorkView(WorkViewKind::Skills) => skills::render(frame, area, state, context),
        Route::WorkView(WorkViewKind::Mcp) => mcp::render(frame, area, state, context),
        Route::WorkView(WorkViewKind::Channels) => channels::render(frame, area, state, context),
        Route::WorkView(WorkViewKind::Diagnostics) => {
            diagnostics::render(frame, area, state, context)
        }
        Route::Chat => {}
    }
}
