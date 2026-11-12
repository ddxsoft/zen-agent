use ratatui::layout::Rect;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::app::{AppNoticeCode, AppState, FocusTarget, Route, SubmissionState};
use crate::effect::EffectFailureCode;
use crate::theme::ThemeRole;

use super::{truncate_line, RenderContext};

pub(crate) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &AppState,
    context: &RenderContext<'_>,
) {
    if matches!(state.route, Route::WorkView(_)) {
        frame.render_widget(
            Paragraph::new(truncate_line(
                "Esc Chat | r refresh | Ctrl+K commands | Ctrl+Q quit",
                usize::from(area.width),
            ))
            .style(
                context
                    .theme
                    .style(ThemeRole::Status, context.capabilities.color_depth),
            ),
            area,
        );
        return;
    }
    let viewport = &state.conversation.scrollback.viewport;
    let scroll = if viewport.follow() {
        "follow: latest".to_owned()
    } else {
        format!("scroll row: {}", viewport.top_row())
    };
    let submission = if state.composer.interrupt_pending {
        "interrupting"
    } else {
        match state.composer.submission {
            SubmissionState::Idle => "idle",
            SubmissionState::Pending { .. } => "pending",
        }
    };
    let mut labels = vec![
        format!("focus: {}", focus_label(state.focus)),
        scroll,
        format!("submission: {submission}"),
    ];
    if viewport.unseen_blocks() > 0 {
        labels.push(format!(
            "{} new blocks · End to follow",
            viewport.unseen_blocks()
        ));
    }
    if let Some(notice) = state.notifications.back() {
        labels.push(format!("notice: {}", notice_label(notice.code)));
    }
    labels.extend([
        "Tab focus".to_owned(),
        "Ctrl+K commands".to_owned(),
        "F1 help".to_owned(),
        "Ctrl+Q quit".to_owned(),
    ]);
    frame.render_widget(
        Paragraph::new(truncate_line(&labels.join(" | "), usize::from(area.width))).style(
            context
                .theme
                .style(ThemeRole::Status, context.capabilities.color_depth),
        ),
        area,
    );
}

const fn focus_label(focus: FocusTarget) -> &'static str {
    match focus {
        FocusTarget::Sessions => "sessions",
        FocusTarget::Conversation => "conversation",
        FocusTarget::Context => "context",
        FocusTarget::Composer => "composer",
    }
}

fn notice_label(code: AppNoticeCode) -> &'static str {
    match code {
        AppNoticeCode::InvalidAction => "invalid_action",
        AppNoticeCode::ComposerInputTruncated => "composer_input_truncated",
        AppNoticeCode::EffectFailed(failure) => effect_failure_label(failure),
        AppNoticeCode::SubmitFailed => "submit_failed",
        AppNoticeCode::SequenceGap => "sequence_gap",
        AppNoticeCode::WatchDegraded => "watch_degraded",
        AppNoticeCode::ReconnectExhausted => "reconnect_exhausted",
        AppNoticeCode::ApprovalRequiresLegacy => "approval_requires_legacy",
        AppNoticeCode::ApprovalOnceApplied => "approval_once_applied",
        AppNoticeCode::ApprovalSessionApplied => "approval_session_applied",
        AppNoticeCode::ApprovalExactRuleApplied => "approval_exact_rule_applied",
        AppNoticeCode::ApprovalScopeUnknown => "approval_scope_unknown",
        AppNoticeCode::UseCtrlQToQuit => "use_ctrl_q_to_quit",
    }
}

const fn effect_failure_label(code: EffectFailureCode) -> &'static str {
    match code {
        EffectFailureCode::AuthenticationRequired => {
            "run zen --endpoint <service-address> auth login; then /reconnect"
        }
        EffectFailureCode::CredentialStorageUnavailable => {
            "configure system protected credential storage; then run zen auth login"
        }
        EffectFailureCode::ConnectFailed => "effect_connect_failed",
        EffectFailureCode::CreateSessionFailed => "effect_create_session_failed",
        EffectFailureCode::ListSessionsFailed => "effect_list_sessions_failed",
        EffectFailureCode::LoadSessionFailed => "effect_load_session_failed",
        EffectFailureCode::SubmitFailed => "effect_submit_failed",
        EffectFailureCode::InterruptFailed => "effect_interrupt_failed",
        EffectFailureCode::ReconnectFailed => "effect_reconnect_failed",
        EffectFailureCode::WatchFailed => "effect_watch_failed",
        EffectFailureCode::ResyncFailed => "effect_resync_failed",
        EffectFailureCode::ApprovalFailed => "effect_approval_failed",
        EffectFailureCode::Cancelled => "effect_cancelled",
        EffectFailureCode::OperatorFetchFailed => "effect_operator_fetch_failed",
        EffectFailureCode::OperatorMutationFailed => "effect_operator_mutation_failed",
    }
}
