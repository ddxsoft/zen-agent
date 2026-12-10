use ratatui::layout::{Position, Rect};
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::{AppState, FocusTarget, SubmissionState};
use crate::layout::ChatLayoutMode;
use crate::theme::ThemeRole;

use super::display_window::display_window;
use super::{panel, RenderContext};

pub(crate) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    mode: ChatLayoutMode,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    let posture = if state.composer.interrupt_pending {
        Some("interrupting".to_owned())
    } else if matches!(state.composer.submission, SubmissionState::Pending { .. }) {
        Some("pending".to_owned())
    } else {
        completion_label(state).map(|command| format!("completion: {command}"))
    };
    let separator = if context.capabilities.unicode {
        " · "
    } else {
        " - "
    };
    let mut title = posture.map_or_else(
        || "Composer".to_owned(),
        |posture| format!("Composer{separator}{posture}"),
    );
    let question = state
        .pending_interaction
        .as_ref()
        .and_then(|item| zen_agent_client::QuestionInteraction::parse(item).ok());
    let reviews_plan = state.pending_interaction.as_ref().is_some_and(|item| {
        item.kind == zen_agent_client::InteractionCapability::PlanReview as i32
    });
    if let Some(question) = &question {
        let text = zen_agent_presentation::redact_conversation_text(&question.question).0;
        title = format!("Question{separator}{}", sanitize_line(&text));
    } else if reviews_plan {
        title = "Plan review".to_owned();
    }
    let block = panel(&title, context);
    let inner = block.inner(area);

    let cursor = safe_cursor(&state.composer.buffer, state.composer.cursor);
    let before_cursor = &state.composer.buffer[..cursor];
    let cursor_line = before_cursor.bytes().filter(|byte| *byte == b'\n').count();
    let cursor_segment = before_cursor.rsplit('\n').next().unwrap_or_default();
    let raw_cursor_line = state
        .composer
        .buffer
        .split('\n')
        .nth(cursor_line)
        .unwrap_or_default();
    let (sanitized_cursor_line, sanitized_cursor_byte) =
        sanitize_line_with_cursor(raw_cursor_line, cursor_segment.len());
    let cursor_window = display_window(
        &sanitized_cursor_line,
        sanitized_cursor_byte,
        usize::from(inner.width),
    );
    let visible_height = usize::from(inner.height);
    let (first_line, last_line) = if mode == ChatLayoutMode::Short {
        (cursor_line, cursor_line.saturating_add(1))
    } else {
        let first = cursor_line.saturating_sub(visible_height.saturating_sub(1));
        (first, first.saturating_add(visible_height))
    };
    let mut display_lines = state
        .composer
        .buffer
        .split('\n')
        .skip(first_line)
        .take(last_line.saturating_sub(first_line))
        .enumerate()
        .map(|(visible_index, line)| {
            let logical_index = first_line.saturating_add(visible_index);
            if logical_index == cursor_line {
                Line::from(cursor_window.text.clone())
            } else {
                Line::from(sanitize_line(line))
            }
        })
        .collect::<Vec<_>>();
    if state.composer.buffer.is_empty() && visible_height > 0 {
        display_lines.clear();
        if let Some(question) = &question {
            let mut help = question
                .options
                .iter()
                .enumerate()
                .map(|(index, option)| {
                    let label = zen_agent_presentation::redact_conversation_text(&option.label).0;
                    format!("{}. {}", index + 1, sanitize_line(&label))
                })
                .collect::<Vec<_>>();
            if question.allows_text() {
                help.push("Type an answer".to_owned());
            }
            help.push("/cancel".to_owned());
            display_lines.push(Line::from(help.join(separator)));
        } else if reviews_plan {
            display_lines.push(Line::from("/approve, /return with feedback, or /cancel"));
        } else {
            display_lines.push(Line::from("Type a message"));
        }
    }
    frame.render_widget(
        Paragraph::new(display_lines)
            .style(
                context
                    .theme
                    .style(ThemeRole::Text, context.capabilities.color_depth),
            )
            .block(block),
        area,
    );

    if state.focus == FocusTarget::Composer
        && state.overlay.is_none()
        && inner.width > 0
        && inner.height > 0
    {
        let visible_cursor_row = if mode == ChatLayoutMode::Short {
            0
        } else {
            cursor_line.saturating_sub(first_line)
        };
        let x = inner.x.saturating_add(
            cursor_window
                .cursor_column
                .min(inner.width.saturating_sub(1)),
        );
        let y = inner.y.saturating_add(
            u16::try_from(visible_cursor_row)
                .unwrap_or(u16::MAX)
                .min(inner.height.saturating_sub(1)),
        );
        frame.set_cursor_position(Position::new(x, y));
    }
}

fn completion_label(state: &AppState) -> Option<&'static str> {
    let command = state
        .composer
        .completion
        .as_ref()?
        .candidates
        .get(state.composer.completion.as_ref()?.selected)?;
    crate::input::ActionRegistry
        .slash_candidates("/")
        .into_iter()
        .find_map(|(candidate, slash)| (&candidate == command).then_some(slash))
}

fn safe_cursor(buffer: &str, requested: usize) -> usize {
    let mut cursor = requested.min(buffer.len());
    while !buffer.is_char_boundary(cursor) {
        cursor = cursor.saturating_sub(1);
    }
    cursor
}

fn sanitize_line(line: &str) -> String {
    line.chars()
        .map(|character| {
            if character.is_control() && character != '\t' {
                '�'
            } else {
                character
            }
        })
        .collect()
}

fn sanitize_line_with_cursor(line: &str, requested_cursor: usize) -> (String, usize) {
    let requested_cursor = safe_cursor(line, requested_cursor);
    let mut sanitized = String::with_capacity(line.len());
    let mut sanitized_cursor = 0usize;

    for (byte, character) in line.char_indices() {
        if byte < requested_cursor {
            sanitized_cursor = sanitized.len();
        }
        sanitized.push(if character.is_control() && character != '\t' {
            '�'
        } else {
            character
        });
        if byte < requested_cursor {
            sanitized_cursor = sanitized.len();
        }
    }

    (sanitized, sanitized_cursor)
}

#[cfg(test)]
mod tests {
    use super::completion_label;
    use crate::app::{AppState, CompletionState, LocalSlashCommand};

    #[test]
    fn completion_label_uses_the_registry_command_text() {
        let mut state = AppState::default();
        state.composer.completion = Some(CompletionState {
            candidates: vec![LocalSlashCommand::Help],
            selected: 0,
        });

        assert_eq!(completion_label(&state), Some("/help"));
    }
}
