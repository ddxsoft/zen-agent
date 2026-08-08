use crate::effect::{Effect, EffectKind};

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
        Action::Composer(ComposerAction::Submit { .. }) => invalid_action(state),
        Action::Session(SessionAction::Select(session_id)) => {
            reduce_session_select(state, session_id)
        }
        Action::Service(ServiceAction::ConnectionChanged(connection)) => {
            state.connection = connection;
            state.dirty.header = true;
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
        Action::Terminal(_) | Action::Chat(_) | Action::EffectCompleted(_) | Action::Tick(_) => {
            Reduction::unchanged()
        }
    };

    debug_assert!(state.validate().is_ok());
    reduction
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
