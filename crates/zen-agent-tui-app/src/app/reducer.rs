use crate::effect::{
    Effect, EffectCompletion, EffectFailureCode, EffectKind, EffectResult, EffectScope,
};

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
        Action::Bootstrap { watch_mode } => reduce_bootstrap(state, watch_mode),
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
        Action::Service(action) => reduce_service(state, action),
        Action::EffectCompleted(completion) => reduce_completion(state, completion),
        Action::Terminal(_) | Action::Chat(_) | Action::Tick(_) => Reduction::unchanged(),
    };

    debug_assert!(state.validate().is_ok());
    reduction
}

fn reduce_bootstrap(state: &mut AppState, watch_mode: WatchMode) -> Reduction {
    if state.connection != ConnectionState::Disconnected {
        return Reduction::unchanged();
    }
    if !state.can_issue_effects(2) {
        return invalid_action(state);
    }

    state.connection = ConnectionState::Connecting;
    state.session.loading = SessionLoading::Listing;
    state.session.watch_mode = watch_mode;
    state.dirty.header = true;
    state.dirty.sessions = true;
    state.dirty.status_bar = true;
    let connect = state.issue_effect(EffectKind::Connect);
    let list = state.issue_effect(EffectKind::ListSessions);
    Reduction::changed(vec![connect, list])
}

fn reduce_service(state: &mut AppState, action: ServiceAction) -> Reduction {
    match action {
        ServiceAction::ConnectionChanged(connection) => {
            if state.connection == connection {
                return Reduction::unchanged();
            }
            state.connection = connection;
            state.dirty.header = true;
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
        ServiceAction::EventsApplied(batch) => reduce_projected_batch(state, batch),
        ServiceAction::SequenceGap {
            scope,
            session_id,
            expected: _,
            observed: _,
        } => reduce_sequence_gap(state, scope, session_id),
        ServiceAction::WatchModeChanged { scope, mode } => {
            reduce_watch_mode_changed(state, scope, mode)
        }
    }
}

fn reduce_projected_batch(state: &mut AppState, batch: ProjectedServiceBatch) -> Reduction {
    if batch.scope != state.effect_scope()
        || state.session.selected_session_id.as_deref() != Some(batch.session_id.as_str())
        || state.session.recovery != RecoveryState::Watching
        || batch.through_sequence <= state.conversation.applied_sequence
    {
        return Reduction::unchanged();
    }

    for incoming in batch.conversation {
        if let Some(index) = state
            .conversation
            .blocks
            .iter()
            .position(|current| current.block_id() == incoming.block_id())
        {
            if state.conversation.blocks[index] != incoming {
                state.conversation.blocks[index] = incoming;
                state.dirty.conversation = true;
            }
        } else {
            state.conversation.blocks.push(incoming);
            state.dirty.conversation = true;
        }
    }

    if let Some(task) = batch.task {
        if state.context.task.as_ref() != Some(&task) {
            state.context.task = Some(task);
            state.dirty.context = true;
        }
    }
    if let Some(tool) = batch.tool {
        if state.context.tool.as_ref() != Some(&tool) {
            state.context.tool = Some(tool);
            state.dirty.context = true;
        }
    }
    if let Some(approval) = batch.approval {
        if state.context.approval.as_ref() != Some(&approval) {
            state.context.approval = Some(approval);
            state.dirty.context = true;
        }
    }

    state.conversation.applied_sequence = batch.through_sequence;
    Reduction::changed(Vec::new())
}

fn reduce_sequence_gap(state: &mut AppState, scope: EffectScope, session_id: String) -> Reduction {
    if scope != state.effect_scope()
        || state.session.selected_session_id.as_deref() != Some(session_id.as_str())
        || state.session.recovery == RecoveryState::Resyncing
    {
        return Reduction::unchanged();
    }
    if !state.can_issue_effects(1) {
        return invalid_action(state);
    }

    state.session.recovery = RecoveryState::Resyncing;
    state.connection = ConnectionState::Degraded;
    state.notifications.push(AppNotice {
        code: AppNoticeCode::SequenceGap,
    });
    state.dirty.header = true;
    state.dirty.status_bar = true;
    let effect = state.issue_effect(EffectKind::ResyncSession { session_id });
    Reduction::changed(vec![effect])
}

fn reduce_watch_mode_changed(
    state: &mut AppState,
    scope: EffectScope,
    mode: WatchMode,
) -> Reduction {
    if scope != state.effect_scope() || state.session.selected_session_id.is_none() {
        return Reduction::unchanged();
    }

    match mode {
        WatchMode::Poll => {
            if state.session.watch_mode == WatchMode::Poll
                && state.session.reconnect_attempt.is_some()
            {
                return Reduction::unchanged();
            }
            if !state.can_issue_effects(1) {
                return invalid_action(state);
            }
            let Some(attempt) = state.session.reconnect_attempt.unwrap_or(0).checked_add(1) else {
                return invalid_action(state);
            };
            let session_id = state
                .session
                .selected_session_id
                .clone()
                .expect("selected session checked above");
            state.session.watch_mode = WatchMode::Poll;
            state.session.reconnect_attempt = Some(attempt);
            state.connection = ConnectionState::Degraded;
            state.notifications.push(AppNotice {
                code: AppNoticeCode::WatchDegraded,
            });
            state.dirty.header = true;
            state.dirty.status_bar = true;
            let after_sequence = state.conversation.applied_sequence;
            let effect = state.issue_effect(EffectKind::Reconnect {
                session_id,
                after_sequence,
                attempt,
            });
            Reduction::changed(vec![effect])
        }
        WatchMode::Stream => {
            if state.session.watch_mode == WatchMode::Stream
                && state.session.reconnect_attempt.is_none()
                && state.connection == ConnectionState::Connected
            {
                return Reduction::unchanged();
            }
            state.session.watch_mode = WatchMode::Stream;
            state.session.reconnect_attempt = None;
            state.connection = ConnectionState::Connected;
            state.dirty.header = true;
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
    }
}

fn reduce_completion(state: &mut AppState, completion: EffectCompletion) -> Reduction {
    if completion.scope != state.effect_scope()
        || !state.session.active_effects.contains(&completion.id)
    {
        return Reduction::unchanged();
    }

    let result_is_eligible = match &completion.result {
        EffectResult::SessionLoaded { session_id, .. }
        | EffectResult::SessionResynced { session_id, .. }
        | EffectResult::Interrupted { session_id, .. } => {
            state.session.selected_session_id.as_deref() == Some(session_id.as_str())
        }
        EffectResult::Reconnected { session_id, .. } => {
            state.session.selected_session_id.as_deref() == Some(session_id.as_str())
                && state.session.reconnect_attempt.is_some()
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

    if matches!(
        &completion.result,
        EffectResult::SessionLoaded { .. }
            | EffectResult::SessionResynced { .. }
            | EffectResult::Reconnected { .. }
    ) && !state.can_issue_effects(1)
    {
        return Reduction::unchanged();
    }

    state.retire_effect(completion.id);
    let mut effects = Vec::new();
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
        EffectResult::SessionLoaded {
            session_id,
            blocks,
            applied_sequence,
        } => {
            state.session.loading = SessionLoading::Idle;
            replace_session_projection(state, blocks, applied_sequence);
            state.session.recovery = RecoveryState::Watching;
            state.dirty.sessions = true;
            effects.push(state.issue_effect(EffectKind::WatchEvents {
                session_id,
                after_sequence: applied_sequence,
            }));
        }
        EffectResult::SessionResynced {
            session_id,
            blocks,
            applied_sequence,
        } => {
            replace_session_projection(state, blocks, applied_sequence);
            state.session.recovery = RecoveryState::Watching;
            effects.push(state.issue_effect(EffectKind::WatchEvents {
                session_id,
                after_sequence: applied_sequence,
            }));
        }
        EffectResult::Reconnected {
            session_id,
            after_sequence,
        } => {
            state.session.reconnect_attempt = None;
            state.connection = ConnectionState::Connected;
            state.dirty.header = true;
            state.dirty.status_bar = true;
            effects.push(state.issue_effect(EffectKind::WatchEvents {
                session_id,
                after_sequence,
            }));
        }
        EffectResult::Interrupted {
            blocks,
            applied_sequence,
            ..
        } => replace_session_projection(state, blocks, applied_sequence),
        EffectResult::ScopeCancelled => {}
        EffectResult::SubmitReconciled {
            blocks,
            applied_sequence,
            disposition,
            ..
        } => {
            replace_session_projection(state, blocks, applied_sequence);
            state.conversation.pending_user = None;
            state.composer.submission = SubmissionState::Idle;
            state.dirty.composer = true;
            state.dirty.status_bar = true;
            if disposition == SubmitDisposition::WaitingApproval {
                state.notifications.push(AppNotice {
                    code: AppNoticeCode::ApprovalRequiresLegacy,
                });
            }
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

    Reduction::changed(effects)
}

fn replace_session_projection(
    state: &mut AppState,
    blocks: Vec<ConversationBlock>,
    applied_sequence: u64,
) {
    state.conversation.blocks = blocks;
    state.conversation.applied_sequence = applied_sequence;
    state.conversation.scroll_offset = 0;
    state.conversation.follow = true;
    state.dirty.conversation = true;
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
    state.session.watch_mode = WatchMode::Stream;
    state.session.recovery = RecoveryState::Watching;
    state.session.reconnect_attempt = None;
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
