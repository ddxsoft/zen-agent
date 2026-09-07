use ratatui::layout::Rect;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::{AppState, ConnectionState, RecoveryState, Route, WatchMode, WorkViewKind};
use crate::theme::ThemeRole;

use super::{inner_width, panel, truncate_line, RenderContext};

pub fn safe_endpoint_label(endpoint: &str) -> String {
    if endpoint.chars().any(char::is_whitespace)
        || endpoint.chars().any(char::is_control)
        || endpoint.contains(['?', '#'])
    {
        return "configured".to_owned();
    }
    let Some((scheme, remainder)) = endpoint.split_once("://") else {
        return "configured".to_owned();
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return "configured".to_owned();
    }
    let (authority, path) = remainder.find('/').map_or((remainder, ""), |index| {
        (&remainder[..index], &remainder[index..])
    });
    if !path.is_empty() && path != "/" {
        return "configured".to_owned();
    }
    safe_authority_label(authority).unwrap_or_else(|| "configured".to_owned())
}

pub(crate) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    let selected_session = state
        .session
        .selected_session_id
        .as_deref()
        .map(|selected_id| {
            state
                .session
                .summaries
                .iter()
                .find(|summary| summary.session_id == selected_id)
                .map(|summary| {
                    if summary.title.trim().is_empty() {
                        summary.session_id.as_str()
                    } else {
                        summary.title.as_str()
                    }
                })
                .unwrap_or(selected_id)
        })
        .unwrap_or("none");
    let mut labels = vec![
        "Zen Agent".to_owned(),
        format!("connection: {}", connection_label(&state.connection)),
        format!("session: {selected_session}"),
        format!("watch: {}", watch_label(state.session.watch_mode)),
        format!("recovery: {}", recovery_label(state.session.recovery)),
    ];
    if let Some(task) = &state.context.task {
        labels.push(format!("task: {} {}", task.task_id, task.state));
    }
    labels.push(format!("workspace: {}", context.workspace_label));
    let endpoint =
        safe_authority_label(context.endpoint_label).unwrap_or_else(|| "configured".to_owned());
    labels.push(format!("endpoint: {endpoint}"));
    let line = truncate_line(&labels.join(" | "), inner_width(area));
    frame.render_widget(
        Paragraph::new(line)
            .style(
                context
                    .theme
                    .style(ThemeRole::Text, context.capabilities.color_depth),
            )
            .block(panel(route_title(state.route), context)),
        area,
    );
}

const fn route_title(route: Route) -> &'static str {
    match route {
        Route::Chat => "Chat",
        Route::WorkView(WorkViewKind::Status) => "Status",
        Route::WorkView(WorkViewKind::Tasks) => "Tasks",
        Route::WorkView(WorkViewKind::Skills) => "Skills",
        Route::WorkView(WorkViewKind::Mcp) => "MCP",
        Route::WorkView(WorkViewKind::Channels) => "Channels",
        Route::WorkView(WorkViewKind::Diagnostics) => "Diagnostics",
    }
}

fn safe_authority_label(authority: &str) -> Option<String> {
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains(['/', '\\', '?', '#'])
        || authority.chars().any(char::is_whitespace)
        || authority.chars().any(char::is_control)
    {
        return None;
    }

    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let closing = bracketed.find(']')?;
        let host = &bracketed[..closing];
        let suffix = &bracketed[closing + 1..];
        let port = if suffix.is_empty() {
            None
        } else {
            Some(suffix.strip_prefix(':')?)
        };
        if host.is_empty()
            || !host
                .chars()
                .all(|character| character.is_ascii_hexdigit() || matches!(character, ':' | '.'))
        {
            return None;
        }
        (format!("[{}]", host.to_ascii_lowercase()), port)
    } else {
        if authority.matches(':').count() > 1 {
            return None;
        }
        let (host, port) = authority
            .rsplit_once(':')
            .map_or((authority, None), |(host, port)| (host, Some(port)));
        if host.is_empty()
            || host.starts_with('.')
            || host.ends_with('.')
            || host.contains("..")
            || !host.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '.')
            })
        {
            return None;
        }
        (host.to_ascii_lowercase(), port)
    };

    match port {
        Some(port)
            if !port.is_empty()
                && port.chars().all(|character| character.is_ascii_digit())
                && port.parse::<u16>().is_ok() =>
        {
            Some(format!("{host}:{port}"))
        }
        Some(_) => None,
        None => Some(host),
    }
}

fn connection_label(connection: &ConnectionState) -> String {
    match connection {
        ConnectionState::Disconnected => "disconnected".to_owned(),
        ConnectionState::Connecting => "connecting".to_owned(),
        ConnectionState::Connected => "connected".to_owned(),
        ConnectionState::Degraded => "degraded".to_owned(),
        ConnectionState::Reconnecting { attempt } => format!("reconnecting({attempt})"),
    }
}

const fn watch_label(watch: WatchMode) -> &'static str {
    match watch {
        WatchMode::Stream => "stream",
        WatchMode::Poll => "poll",
    }
}

const fn recovery_label(recovery: RecoveryState) -> &'static str {
    match recovery {
        RecoveryState::Watching => "watching",
        RecoveryState::Reconnecting { .. } => "reconnecting",
        RecoveryState::Resyncing => "resyncing",
        RecoveryState::Exhausted => "reconnect exhausted",
    }
}
