use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::app::{AppState, ApprovalChoice, ApprovalPosture, ApprovalUiState, Confirmation, Route};
use crate::layout::{ChatLayout, LayoutContext, WorkLayout};
use crate::theme::ThemeRole;

use super::{panel, RenderContext};

const CHOICE_HINT: &str = "Up/Down select | Enter confirm | click option | Esc cancel";

pub(crate) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    frame.render_widget(Clear, area);
    let (title, lines) = if let Some(confirmation) = &state.confirmation {
        let rows = match confirmation {
            Confirmation::AbandonApprovalAndSwitch { target_session_id } => vec![
                "An unresolved approval will be abandoned locally.".to_owned(),
                format!("target session: {target_session_id}"),
                "> Confirm | Cancel".to_owned(),
            ],
            Confirmation::AbandonAndCreateSession => vec![
                "Active work in the current session will be abandoned locally.".to_owned(),
                "> Confirm | Cancel".to_owned(),
            ],
            Confirmation::OperatorMutation(pending) => vec![
                format!("action: {}", pending.summary_code),
                "> Confirm | Cancel".to_owned(),
            ],
        };
        (
            match confirmation {
                Confirmation::AbandonApprovalAndSwitch { .. } => "Confirm session switch",
                Confirmation::AbandonAndCreateSession => "Confirm new session",
                Confirmation::OperatorMutation(_) => "Confirm operator action",
            },
            rows,
        )
    } else if let Some(approval) = &state.approval {
        let mut details = Vec::new();
        if is_shell_approval(approval) {
            match inner_rect(area).and_then(|inner| {
                shell_command(approval)
                    .and_then(|command| wrapped_command_lines(command, usize::from(inner.width)))
            }) {
                Some(command_lines) => details.extend(command_lines),
                None => details.push("command: enlarge terminal to review".to_owned()),
            }
        }
        details.push(approval.block.summary.clone());
        details.push(format!("scope: {}", approval.selected_scope_label()));
        details.push(format!("legal scopes: {}", approval.legal_scope_labels()));
        if let Some(reason) = &approval.block.reason_code {
            details.push(format!("reason: {reason}"));
        }
        if approval
            .block
            .fields
            .iter()
            .any(|field| field.key == "operation_family" && field.value == "fixed_program")
        {
            const FIXED_PROGRAM_PRIORITY_KEYS: &[&str] = &[
                "program_id",
                "display_name",
                "subcommand",
                "classification",
                "intent_id",
                "recovery_of",
                "prior_unknown_run_id",
                "prior_unknown_started_at",
                "idempotency_key_prefix",
                "argv",
                "cwd",
                "secret_names",
                "env_names",
                "fixed_program_network",
                "isolation",
                "timeout_secs",
                "registry_digest",
            ];
            for key in FIXED_PROGRAM_PRIORITY_KEYS {
                if let Some(field) = approval.block.fields.iter().find(|field| field.key == *key) {
                    details.push(format!("{}: {}", field.key, field.value));
                }
            }
            details.extend(
                approval
                    .block
                    .fields
                    .iter()
                    .filter(|field| {
                        !matches!(field.key, "command" | "command_reviewable")
                            && !FIXED_PROGRAM_PRIORITY_KEYS.contains(&field.key)
                    })
                    .map(|field| format!("{}: {}", field.key, field.value)),
            );
        } else {
            details.extend(
                approval
                    .block
                    .fields
                    .iter()
                    .filter(|field| !matches!(field.key, "command" | "command_reviewable"))
                    .map(|field| format!("{}: {}", field.key, field.value)),
            );
        }
        details.push(format!("digest: {}", approval.block.request_digest));
        if matches!(approval.posture, ApprovalPosture::Failed { .. }) {
            details.push("response failed; retry or cancel".to_owned());
        }
        (
            "Approval required",
            pinned_choice_lines(
                area,
                &details,
                approval.selected,
                can_approve_in_area(approval, area),
            ),
        )
    } else {
        return;
    };
    let lines = lines.into_iter().map(Line::from).collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(lines)
            .style(
                context
                    .theme
                    .style(ThemeRole::Text, context.capabilities.color_depth),
            )
            .block(panel(title, context)),
        area,
    );
}

pub(crate) fn approval_choice_at(
    state: &AppState,
    column: u16,
    row: u16,
) -> Option<ApprovalChoice> {
    if state.confirmation.is_some() {
        return None;
    }
    let approval = state.approval.as_ref()?;
    if approval.posture != ApprovalPosture::AwaitingDecision {
        return None;
    }
    let overlay = overlay_rect(state)?;
    let inner = inner_rect(overlay)?;
    if column < inner.x || column >= inner.x.saturating_add(inner.width) || row < inner.y {
        return None;
    }
    let choices = selectable_choices(approval_can_approve(state));
    let (first, shown) = choice_layout(inner.height, u16::try_from(choices.len()).unwrap_or(0));
    let relative = row.saturating_sub(inner.y);
    if relative < first || relative >= first.saturating_add(shown) {
        return None;
    }
    choices.get(usize::from(relative - first)).copied()
}

pub(crate) fn approval_can_approve(state: &AppState) -> bool {
    let Some(approval) = state.approval.as_ref() else {
        return false;
    };
    let Some(area) = overlay_rect(state) else {
        return !is_shell_approval(approval) && approval.can_approve();
    };
    can_approve_in_area(approval, area)
}

fn can_approve_in_area(approval: &ApprovalUiState, area: Rect) -> bool {
    if !approval.can_approve() {
        return false;
    }
    if !is_shell_approval(approval) {
        return true;
    }
    let Some(inner) = inner_rect(area) else {
        return false;
    };
    let Some(lines) = shell_command(approval)
        .and_then(|command| wrapped_command_lines(command, usize::from(inner.width)))
    else {
        return false;
    };
    let (first, _) = choice_layout(inner.height, 3);
    let detail_budget = usize::from(first).saturating_sub(usize::from(first > 0));
    lines.len() <= detail_budget
}

fn is_shell_approval(approval: &ApprovalUiState) -> bool {
    if approval.selected_scope == zen_agent_client::ApprovalScopeSnapshot::Session
        && crate::app::session_program_envelope_is_informed(&approval.block) {
        return false;
    }
    approval.block.fields.iter().any(|field| {
        matches!(field.key, "action" | "requested_tool") && field.value == "native.shell.run"
    })
}

fn shell_command(approval: &ApprovalUiState) -> Option<&str> {
    approval
        .block
        .fields
        .iter()
        .find(|field| field.key == "command")
        .map(|field| field.value.as_str())
}

fn wrapped_command_lines(command: &str, width: usize) -> Option<Vec<String>> {
    const PREFIX: &str = "command: ";
    const CONTINUATION: &str = "         ";
    if width <= UnicodeWidthStr::width(PREFIX) || command.is_empty() {
        return None;
    }
    let mut lines = vec![PREFIX.to_owned()];
    let mut used = UnicodeWidthStr::width(PREFIX);
    for grapheme in UnicodeSegmentation::graphemes(command, true) {
        let grapheme_width = UnicodeWidthStr::width(grapheme);
        if grapheme_width == 0 {
            return None;
        }
        if used + grapheme_width > width {
            if UnicodeWidthStr::width(CONTINUATION) + grapheme_width > width {
                return None;
            }
            lines.push(CONTINUATION.to_owned());
            used = UnicodeWidthStr::width(CONTINUATION);
        }
        lines.last_mut()?.push_str(grapheme);
        used += grapheme_width;
    }
    Some(lines)
}

fn pinned_choice_lines(
    area: Rect,
    details: &[String],
    selected: ApprovalChoice,
    can_approve: bool,
) -> Vec<String> {
    let Some(inner) = inner_rect(area) else {
        return Vec::new();
    };
    let choices = selectable_choices(can_approve);
    let (first, shown) = choice_layout(inner.height, u16::try_from(choices.len()).unwrap_or(0));
    let shown = usize::from(shown);
    let hint_rows = usize::from(first > 0);
    let detail_budget = usize::from(first).saturating_sub(hint_rows);
    let mut lines = details
        .iter()
        .take(detail_budget)
        .cloned()
        .collect::<Vec<_>>();
    lines.resize(detail_budget, String::new());
    if hint_rows == 1 {
        lines.push(CHOICE_HINT.to_owned());
    }
    lines.extend(
        choices
            .into_iter()
            .take(shown)
            .map(|choice| choice_label(choice, selected)),
    );
    lines
}

fn selectable_choices(can_approve: bool) -> Vec<ApprovalChoice> {
    if can_approve {
        vec![
            ApprovalChoice::Approve,
            ApprovalChoice::Deny,
            ApprovalChoice::Cancel,
        ]
    } else {
        vec![ApprovalChoice::Deny, ApprovalChoice::Cancel]
    }
}

fn choice_label(choice: ApprovalChoice, selected: ApprovalChoice) -> String {
    let label = match choice {
        ApprovalChoice::Approve => "Approve",
        ApprovalChoice::Deny => "Deny",
        ApprovalChoice::Cancel => "Cancel",
    };
    if choice == selected {
        format!("> {label}")
    } else {
        format!("  {label}")
    }
}

fn choice_layout(inner_height: u16, choice_count: u16) -> (u16, u16) {
    if inner_height == 0 || choice_count == 0 {
        return (0, 0);
    }
    let shown = choice_count.min(inner_height);
    (inner_height - shown, shown)
}

fn overlay_rect(state: &AppState) -> Option<Rect> {
    if state.terminal_columns == 0 || state.terminal_rows == 0 {
        return None;
    }
    let area = Rect::new(0, 0, state.terminal_columns, state.terminal_rows);
    let context = LayoutContext {
        overlay: state.overlay.map(|overlay| overlay.kind),
    };
    match state.route {
        Route::Chat => ChatLayout::compute(area, &context).overlay,
        Route::WorkView(_) => WorkLayout::compute(area, &context).overlay,
    }
}

fn inner_rect(area: Rect) -> Option<Rect> {
    if area.width < 2 || area.height < 2 {
        return None;
    }
    Some(Rect {
        x: area.x.saturating_add(1),
        y: area.y.saturating_add(1),
        width: area.width.saturating_sub(2),
        height: area.height.saturating_sub(2),
    })
}

#[cfg(test)]
mod tests {
    use super::wrapped_command_lines;

    #[test]
    fn wide_command_character_requires_a_full_visible_cell() {
        assert!(wrapped_command_lines("界", 10).is_none());
    }

    #[test]
    fn emoji_grapheme_requires_its_full_display_width() {
        assert!(wrapped_command_lines("©️", 10).is_none());
    }

    #[test]
    fn fixed_program_write_recovery_fields_render_at_top_in_priority_order() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        use zen_agent_presentation::{
            ApprovalBlock, BlockId, BlockMeta, CollapsePosture, PresentationField, Sensitivity,
        };
        use crate::app::{AppState, ApprovalChoice, ApprovalUiState};
        use crate::input::ActionRegistry;
        use crate::terminal::{BorderSet, TerminalCapabilities};
        use crate::theme::{ColorDepth, Theme};

        let block = ApprovalBlock {
            meta: BlockMeta {
                id: BlockId("approval-fp-render-1".to_owned()),
                revision: 1,
                stream_key: None,
                sequence_no: None,
                occurred_at: None,
                sensitivity: Sensitivity::OperatorSafe,
                collapse: CollapsePosture::Expanded,
            },
            request_digest: "req-fp-render-1".to_owned(),
            state: "pending".to_owned(),
            summary: "action=native.program.run:anim:write | once-only write".to_owned(),
            reason_code: Some("sandbox.fixed_program.write".to_owned()),
            fields: vec![
                PresentationField {
                    key: "workspace",
                    value: "ws-1".to_owned(),
                },
                PresentationField {
                    key: "operation_family",
                    value: "fixed_program".to_owned(),
                },
                PresentationField {
                    key: "program_id",
                    value: "anim".to_owned(),
                },
                PresentationField {
                    key: "subcommand",
                    value: "pipeline resume".to_owned(),
                },
                PresentationField {
                    key: "classification",
                    value: "write".to_owned(),
                },
                PresentationField {
                    key: "registry_digest",
                    value: "sha256:abc".to_owned(),
                },
                PresentationField {
                    key: "intent_id",
                    value: "intent_31".to_owned(),
                },
                PresentationField {
                    key: "recovery_of",
                    value: "run_prior_1".to_owned(),
                },
                PresentationField {
                    key: "prior_unknown_run_id",
                    value: "run_prior_1".to_owned(),
                },
                PresentationField {
                    key: "prior_unknown_started_at",
                    value: "2026-12-14T00:00:00Z".to_owned(),
                },
                PresentationField {
                    key: "idempotency_key_prefix",
                    value: "idem01...".to_owned(),
                },
                PresentationField {
                    key: "isolation",
                    value: "host native, no network namespace".to_owned(),
                },
            ],
        };
        let mut state = AppState::default();
        state.approval = Some(ApprovalUiState::once_only(block, ApprovalChoice::Approve));
        let backend = TestBackend::new(100, 30);
        let mut terminal = Terminal::new(backend).expect("terminal");
        let registry = ActionRegistry;
        let ctx = super::RenderContext {
            capabilities: TerminalCapabilities {
                stdout_is_terminal: true,
                unicode: false,
                border_set: BorderSet::Ascii,
                color_depth: ColorDepth::NoColor,
            },
            theme: Theme::default_dark(),
            registry: &registry,
            workspace_label: "current",
            endpoint_label: "local service",
        };
        terminal
            .draw(|frame| super::render(frame, frame.area(), &state, &ctx))
            .expect("draw approval overlay");
        let buffer = terminal.backend().buffer();
        let text = (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        let classification_pos = text.find("classification: write").expect("classification");
        let intent_pos = text.find("intent_id: intent_31").expect("intent_id");
        let recovery_pos = text.find("recovery_of: run_prior_1").expect("recovery_of");
        let prior_pos = text
            .find("prior_unknown_run_id: run_prior_1")
            .expect("prior_unknown_run_id");
        let workspace_pos = text.find("workspace: ws-1").expect("workspace");
        assert!(classification_pos < intent_pos);
        assert!(intent_pos < recovery_pos);
        assert!(recovery_pos < prior_pos);
        assert!(prior_pos < workspace_pos);
    }
}
