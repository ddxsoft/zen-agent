use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use crate::app::{AppState, ApprovalChoice, ApprovalPosture, Confirmation};
use crate::theme::ThemeRole;

use super::{inner_width, panel, truncate_line, RenderContext};

pub(crate) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    frame.render_widget(Clear, area);
    let width = inner_width(area);
    let (title, rows) = if let Some(confirmation) = &state.confirmation {
        match confirmation {
            Confirmation::AbandonApprovalAndSwitch { target_session_id } => (
                "Confirm session switch",
                vec![
                    "An unresolved approval will be abandoned locally.".to_owned(),
                    format!("target session: {target_session_id}"),
                    "> Confirm | Cancel".to_owned(),
                ],
            ),
            Confirmation::AbandonAndCreateSession => (
                "Confirm new session",
                vec![
                    "Active work in the current session will be abandoned locally.".to_owned(),
                    "> Confirm | Cancel".to_owned(),
                ],
            ),
            Confirmation::OperatorMutation(pending) => (
                "Confirm operator action",
                vec![
                    format!("action: {}", pending.summary_code),
                    "> Confirm | Cancel".to_owned(),
                ],
            ),
        }
    } else if let Some(approval) = &state.approval {
        let mut rows = vec![approval.block.summary.clone()];
        rows.push(format!("scope: {}", approval.selected_scope_label()));
        rows.push(format!("legal scopes: {}", approval.legal_scope_labels()));
        if let Some(reason) = &approval.block.reason_code {
            rows.push(format!("reason: {reason}"));
        }
        rows.extend(
            approval
                .block
                .fields
                .iter()
                .map(|field| format!("{}: {}", field.key, field.value)),
        );
        rows.push(format!("digest: {}", approval.block.request_digest));
        if matches!(approval.posture, ApprovalPosture::Failed { .. }) {
            rows.push("response failed; retry or cancel".to_owned());
        }
        rows.push(choice_row(approval.selected, approval.can_approve()));
        ("Approval required", rows)
    } else {
        return;
    };
    let lines = rows
        .into_iter()
        .map(|row| Line::from(truncate_line(&row, width)))
        .collect::<Vec<_>>();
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

fn choice_row(selected: ApprovalChoice, can_approve: bool) -> String {
    let choices = if can_approve {
        vec![
            (ApprovalChoice::Approve, "Approve"),
            (ApprovalChoice::Deny, "Deny"),
            (ApprovalChoice::Cancel, "Cancel"),
        ]
    } else {
        vec![
            (ApprovalChoice::Deny, "Deny"),
            (ApprovalChoice::Cancel, "Cancel"),
        ]
    };
    choices
        .into_iter()
        .map(|(choice, label)| {
            if choice == selected {
                format!("> {label}")
            } else {
                format!("  {label}")
            }
        })
        .collect::<Vec<_>>()
        .join(" | ")
}
