use crate::effect::{Effect, EffectCompletion, EffectFailureCode, EffectKind, EffectResult};

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reduction {
    pub state_changed: bool,
    pub effects: Vec<Effect>,
}

impl Reduction {
    fn unchanged() -> Self {
        Self {
            state_changed: false,
            effects: Vec::new(),
        }
    }

    fn changed(effects: Vec<Effect>) -> Self {
        Self {
            state_changed: true,
            effects,
        }
    }
}

pub fn reduce(state: &mut AppState, action: Action) -> Reduction {
    let reduction = match action {
        Action::Navigation(action) => reduce_navigation(state, action),
        Action::Composer(ComposerAction::ReplaceBuffer(buffer)) => {
            state.composer.cursor = buffer.len();
            state.composer.buffer = buffer;
            state.dirty.composer = true;
            Reduction::changed(Vec::new())
        }
        Action::Composer(ComposerAction::Clear) => {
            state.composer.buffer.clear();
            state.composer.cursor = 0;
            state.dirty.composer = true;
            Reduction::changed(Vec::new())
        }
        Action::Composer(ComposerAction::Submit { skills }) => reduce_submit(state, skills),
        Action::Session(SessionAction::Select(session_id)) => {
            reduce_session_select(state, session_id)
        }
        Action::Service(ServiceAction::ConnectionChanged(connection)) => {
            state.connection = connection;
            state.dirty.header = true;
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
        Action::EffectCompleted(completion) => reduce_completion(state, completion),
        Action::Terminal(_) | Action::Chat(_) | Action::Tick(_) => Reduction::unchanged(),
    };

    debug_assert!(state.validate().is_ok());
    reduction
}

fn reduce_completion(state: &mut AppState, completion: EffectCompletion) -> Reduction {
    if completion.scope != state.effect_scope()
        || !state.session.active_effects.contains(&completion.id)
    {
        return Reduction::unchanged();
    }

    let result_is_eligible = match &completion.result {
        EffectResult::SessionLoaded { session_id, .. }
        | EffectResult::Interrupted { session_id } => {
            state.session.selected_session_id.as_deref() == Some(session_id.as_str())
        }
        EffectResult::SubmitReconciled { session_id, .. } => {
            state.session.selected_session_id.as_deref() == Some(session_id.as_str())
                && state
                    .conversation
                    .pending_user
                    .as_ref()
                    .is_some_and(|pending| {
                        pending.effect_id == completion.id && pending.scope == completion.scope
                    })
        }
        EffectResult::Failed(EffectFailureCode::SubmitFailed) => state
            .conversation
            .pending_user
            .as_ref()
            .is_some_and(|pending| {
                pending.effect_id == completion.id && pending.scope == completion.scope
            }),
        _ => true,
    };
    if !result_is_eligible {
        return Reduction::unchanged();
    }

    state.retire_effect(completion.id);
    match completion.result {
        EffectResult::Connected => {
            state.connection = ConnectionState::Connected;
            state.dirty.header = true;
        }
        EffectResult::SessionsListed(summaries) => {
            state.session.summaries = summaries;
            state.session.loading = SessionLoading::Idle;
            state.dirty.sessions = true;
        }
        EffectResult::SessionLoaded { blocks, .. } => {
            state.session.loading = SessionLoading::Idle;
            state.conversation.blocks = blocks;
            state.conversation.scroll_offset = 0;
            state.conversation.follow = true;
            state.dirty.conversation = true;
            state.dirty.sessions = true;
        }
        EffectResult::Interrupted { .. } | EffectResult::ScopeCancelled => {}
        EffectResult::SubmitReconciled { blocks, .. } => {
            state.conversation.blocks = blocks;
            state.conversation.pending_user = None;
            state.composer.submission = SubmissionState::Idle;
            state.dirty.conversation = true;
            state.dirty.composer = true;
            state.dirty.status_bar = true;
        }
        EffectResult::Failed(EffectFailureCode::SubmitFailed)
            if state
                .conversation
                .pending_user
                .as_ref()
                .map(|pending| pending.effect_id)
                == Some(completion.id) =>
        {
            let pending = state
                .conversation
                .pending_user
                .take()
                .expect("eligibility checked pending projection");
            state.composer.buffer = pending.text;
            state.composer.cursor = state.composer.buffer.len();
            state.composer.submission = SubmissionState::Idle;
            state.notifications.push(AppNotice {
                code: AppNoticeCode::SubmitFailed,
            });
            state.dirty.conversation = true;
            state.dirty.composer = true;
            state.dirty.status_bar = true;
        }
        EffectResult::Failed(code) => {
            state.session.loading = SessionLoading::Idle;
            state.notifications.push(AppNotice {
                code: AppNoticeCode::EffectFailed(code),
            });
            state.dirty.status_bar = true;
        }
    }

    Reduction::changed(Vec::new())
}

fn reduce_submit(state: &mut AppState, skills: Vec<String>) -> Reduction {
    let Some(session_id) = state.session.selected_session_id.clone() else {
        return invalid_action(state);
    };
    if state.composer.submission != SubmissionState::Idle
        || state.composer.buffer.trim().is_empty()
        || !state.can_issue_effects(1)
    {
        return invalid_action(state);
    }

    let text = std::mem::take(&mut state.composer.buffer);
    state.composer.cursor = 0;
    let effect = state.issue_effect(EffectKind::SubmitPrompt {
        session_id,
        text: text.clone(),
        skills,
    });
    state.composer.submission = SubmissionState::Pending {
        effect_id: effect.id,
    };
    state.conversation.pending_user = Some(PendingUserProjection {
        effect_id: effect.id,
        scope: effect.scope.clone(),
        text,
    });
    state.dirty.composer = true;
    state.dirty.conversation = true;
    state.dirty.status_bar = true;
    Reduction::changed(vec![effect])
}

fn reduce_navigation(state: &mut AppState, action: NavigationAction) -> Reduction {
    match action {
        NavigationAction::FocusNext if state.overlay.is_none() => {
            state.focus = state.focus.next();
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
        NavigationAction::FocusPrevious if state.overlay.is_none() => {
            state.focus = state.focus.previous();
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
        NavigationAction::OpenOverlay(kind) if state.overlay.is_none() => {
            state.overlay = Some(Overlay::new(kind, state.focus));
            state.dirty.overlay = true;
            Reduction::changed(Vec::new())
        }
        NavigationAction::CloseOverlay => {
            let Some(overlay) = state.overlay.take() else {
                return Reduction::unchanged();
            };
            state.focus = overlay.return_focus;
            state.dirty.overlay = true;
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
        _ => Reduction::unchanged(),
    }
}

fn reduce_session_select(state: &mut AppState, session_id: String) -> Reduction {
    if session_id.is_empty()
        || state.session.selected_session_id.as_deref() == Some(session_id.as_str())
    {
        return if session_id.is_empty() {
            invalid_action(state)
        } else {
            Reduction::unchanged()
        };
    }

    if !state.can_issue_effects(2) {
        return invalid_action(state);
    }

    let cancelled_scope = state.effect_scope();
    let Some(next_generation) = state.session.generation.checked_add(1) else {
        return invalid_action(state);
    };
    state.session.generation = next_generation;
    state.session.selected_session_id = Some(session_id.clone());
    state.session.loading = SessionLoading::LoadingSelected;
    state.session.active_effects.clear();
    state.composer.submission = SubmissionState::Idle;
    state.conversation = ConversationState {
        follow: true,
        ..ConversationState::default()
    };
    state.dirty = DirtyRegions::ALL;

    let cancel = state.issue_effect(EffectKind::CancelScope { cancelled_scope });
    let load = state.issue_effect(EffectKind::LoadSession { session_id });
    Reduction::changed(vec![cancel, load])
}

fn invalid_action(state: &mut AppState) -> Reduction {
    state.notifications.push(AppNotice {
        code: AppNoticeCode::InvalidAction,
    });
    state.dirty.status_bar = true;
    Reduction::changed(Vec::new())
}
