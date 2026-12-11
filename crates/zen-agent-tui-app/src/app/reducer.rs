use crate::effect::{
    Effect, EffectCompletion, EffectFailureCode, EffectKind, EffectResult, EffectScope,
};
use zen_agent_presentation::ApprovalBlock;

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
    if matches!(
        &action,
        Action::Session(_)
            | Action::Composer(ComposerAction::Submit { .. })
            | Action::Operator(
                OperatorAction::RequestMutation(_)
                    | OperatorAction::Refresh
                    | OperatorAction::ReturnToChat
                    | OperatorAction::Open(_)
            )
    ) {
        state.skill_review = None;
    }
    if let Some(reduction) = reduce_skill_review_input(state, &action) {
        return finish_reduction(state, reduction);
    }
    if let Some(reduction) = reduce_modal_input(state, &action) {
        return finish_reduction(state, reduction);
    }
    let reduction = match action {
        Action::Bootstrap { watch_mode } => reduce_bootstrap(state, watch_mode),
        Action::Navigation(action) => reduce_navigation(state, action),
        Action::Composer(action) => reduce_composer(state, action),
        Action::Approval(action) => reduce_approval(state, action),
        Action::Confirmation(action) => reduce_confirmation(state, action),
        Action::Operator(action) => reduce_operator(state, action),
        Action::SkillReview(action) => reduce_skill_review(state, action),
        Action::Chat(action) => reduce_chat(state, action),
        Action::Session(action) => reduce_session(state, action),
        Action::Service(action) => reduce_service(state, action),
        Action::EffectCompleted(completion) => reduce_completion(state, completion),
        Action::Pointer(action) => reduce_pointer(state, action),
        Action::Terminal(TerminalAction::Resized { width, height }) => {
            reduce_terminal_resize(state, width, height)
        }
        Action::Terminal(TerminalAction::RenderProfileChanged {
            theme_id,
            color_depth,
        }) => {
            let Some(color_depth) = crate::theme::ColorDepth::from_cache_code(color_depth) else {
                return invalid_action(state);
            };
            if !state
                .conversation
                .scrollback
                .set_render_profile(crate::theme::ThemeId(theme_id), color_depth)
            {
                Reduction::unchanged()
            } else {
                state.dirty.conversation = true;
                Reduction::changed(Vec::new())
            }
        }
        Action::Terminal(TerminalAction::QuitRequested) | Action::Tick(_) => Reduction::unchanged(),
    };

    finish_reduction(state, reduction)
}

fn finish_reduction(state: &mut AppState, mut reduction: Reduction) -> Reduction {
    if clamp_context_scroll(state) {
        reduction.state_changed = true;
    }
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
    state.session.requested_watch_mode = watch_mode;
    state.dirty.header = true;
    state.dirty.sessions = true;
    state.dirty.status_bar = true;
    let connect = state.issue_root_effect(EffectKind::Connect);
    let list = state.issue_root_effect(EffectKind::ListSessions);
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
    {
        return Reduction::unchanged();
    }
    if batch.through_sequence <= state.conversation.applied_sequence {
        return upgrade_stale_approval_event(state, &batch);
    }

    let approval_block = batch.approval.clone();
    let approval_event = batch.approval_event.clone();
    if let Some(todo) = batch.execution_todo {
        apply_execution_todo(state, todo);
    }

    for incoming in batch.conversation {
        let change = state.conversation.scrollback.upsert(incoming);
        if change.changed {
            state.dirty.conversation = true;
            state.dirty.status_bar = true;
        }
    }

    for update in batch.stream_postures {
        if state
            .conversation
            .scrollback
            .set_stream_posture(update.block_id, update.posture)
        {
            state.dirty.conversation = true;
            state.dirty.status_bar = true;
        }
    }

    let mut effects = Vec::new();
    if let Some(task) = batch.task {
        if state.context.task.as_ref() != Some(&task) {
            if task.state.eq_ignore_ascii_case("WAITING_INTERACTION") || state.pending_interaction.is_some() {
                effects.extend(load_pending_interaction(state, &batch.session_id));
            }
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
    if let Some(error) = batch.error {
        if state.context.error.as_ref() != Some(&error) {
            state.context.error = Some(error);
            state.dirty.context = true;
        }
    }
    if let Some(update) = approval_event {
        match update.kind {
            ApprovalEventKind::Required => {
                if let Some(block) = approval_block {
                    let already_showing =
                        state
                            .approval_correlation
                            .as_ref()
                            .is_some_and(|correlation| {
                                correlation.request_id == update.request_id
                                    && correlation.session_id == batch.session_id
                            });
                    if !already_showing {
                        install_pending_approval(
                            state,
                            batch.session_id.clone(),
                            update.request_id,
                            block,
                            vec![zen_agent_client::ApprovalScopeSnapshot::Once],
                            false,
                        );
                    } else {
                        upgrade_pending_approval_block(state, block);
                    }
                }
            }
            ApprovalEventKind::Resolved => clear_resolved_approval(state, &update.request_id),
        }
    }

    state.conversation.applied_sequence = batch.through_sequence;
    Reduction::changed(effects)
}

fn load_pending_interaction(state: &mut AppState, session_id: &str) -> Option<Effect> {
    if !state.can_issue_effects(1) {
        return None;
    }
    let effect = state.issue_effect(EffectKind::LoadPendingInteraction { session_id: session_id.to_owned() });
    state.interaction_load = Some(effect.id);
    Some(effect)
}

fn apply_execution_todo(state: &mut AppState, todo: zen_agent_client::snapshots::ExecutionTodoSnapshot) {
    if state.context.execution_todo.as_ref().is_none_or(|current| todo.revision > current.revision) {
        state.context.execution_todo = Some(todo);
        state.dirty.context = true;
    }
}

fn upgrade_stale_approval_event(state: &mut AppState, batch: &ProjectedServiceBatch) -> Reduction {
    let Some(update) = batch.approval_event.as_ref() else {
        return Reduction::unchanged();
    };
    if update.kind != ApprovalEventKind::Required {
        return Reduction::unchanged();
    }
    let Some(block) = batch.approval.clone() else {
        return Reduction::unchanged();
    };
    let already_showing = state
        .approval_correlation
        .as_ref()
        .is_some_and(|correlation| {
            correlation.request_id == update.request_id
                && correlation.session_id == batch.session_id
        });
    if !already_showing || !approval_block_is_informed(&block) {
        return Reduction::unchanged();
    }
    let before = state.approval.clone();
    upgrade_pending_approval_block(state, block);
    if state.approval == before {
        Reduction::unchanged()
    } else {
        Reduction::changed(Vec::new())
    }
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
            if state.session.requested_watch_mode == WatchMode::Poll {
                state.session.recovery_attempt = 0;
                return Reduction::unchanged();
            }
            if state.session.watch_mode == WatchMode::Poll
                && matches!(state.session.recovery, RecoveryState::Reconnecting { .. })
            {
                return Reduction::unchanged();
            }
            let session_id = state
                .session
                .selected_session_id
                .clone()
                .expect("selected session checked above");
            state.session.watch_mode = WatchMode::Poll;
            state.notifications.push(AppNotice {
                code: AppNoticeCode::WatchDegraded,
            });
            state.dirty.header = true;
            state.dirty.status_bar = true;
            retry_or_exhaust(state, session_id, state.session.recovery_attempt)
        }
        WatchMode::Stream => {
            state.session.recovery_attempt = 0;
            if state.session.watch_mode == WatchMode::Stream
                && state.session.recovery == RecoveryState::Watching
                && state.connection == ConnectionState::Connected
            {
                return Reduction::unchanged();
            }
            state.session.watch_mode = WatchMode::Stream;
            state.session.recovery = RecoveryState::Watching;
            state.connection = ConnectionState::Connected;
            state.dirty.header = true;
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
    }
}

fn start_reconnect(state: &mut AppState, session_id: String, attempt: u32) -> Reduction {
    if attempt == 0 || attempt > MAX_RECONNECT_ATTEMPTS || !state.can_issue_effects(1) {
        return invalid_action(state);
    }
    state.session.recovery = RecoveryState::Reconnecting { attempt };
    state.session.recovery_attempt = attempt;
    state.connection = ConnectionState::Reconnecting { attempt };
    state.dirty.header = true;
    state.dirty.status_bar = true;
    let effect = state.issue_effect(EffectKind::Reconnect {
        session_id,
        after_sequence: state.conversation.applied_sequence,
        attempt,
    });
    Reduction::changed(vec![effect])
}

fn retry_or_exhaust(state: &mut AppState, session_id: String, attempt: u32) -> Reduction {
    if let Some(next) = next_reconnect_attempt(attempt) {
        return start_reconnect(state, session_id, next);
    }
    state.session.recovery = RecoveryState::Exhausted;
    state.connection = ConnectionState::Degraded;
    state.notifications.push(AppNotice {
        code: AppNoticeCode::ReconnectExhausted,
    });
    state.dirty.header = true;
    state.dirty.status_bar = true;
    let mut effects = Vec::new();
    if let Some(pending) = state.conversation.pending_user.take() {
        state.retire_effect(pending.effect_id);
        clear_interrupt_posture(state);
        state.composer.buffer = pending.text;
        state.composer.cursor = state.composer.buffer.len();
        state.composer.submission = SubmissionState::Idle;
        state.dirty.composer = true;
        state.dirty.conversation = true;
        let cancelled_scope = state.effect_scope();
        effects.push(state.issue_effect(EffectKind::CancelScope { cancelled_scope }));
    }
    Reduction::changed(effects)
}

fn apply_sessions_listed(state: &mut AppState, summaries: Vec<SessionSummary>) {
    state.session.summaries = summaries;
    state.session.highlighted_index = selected_summary_index(state)
        .or_else(|| (!state.session.summaries.is_empty()).then_some(0));
    if state.session.loading == SessionLoading::Listing {
        state.session.loading = SessionLoading::Idle;
    }
    state.dirty.sessions = true;
}

fn reduce_completion(state: &mut AppState, completion: EffectCompletion) -> Reduction {
    if !state.completion_is_active(&completion) {
        return Reduction::unchanged();
    }

    let result_is_eligible = match &completion.result {
        EffectResult::SessionCreated { .. } => {
            matches!(
                state.session.creation,
                SessionCreationState::Creating { .. }
            )
        }
        EffectResult::SessionLoaded { session_id, .. }
        | EffectResult::SessionResynced { session_id, .. }
        | EffectResult::Interrupted { session_id, .. } => {
            state.session.selected_session_id.as_deref() == Some(session_id.as_str())
        }
        EffectResult::Reconnected { session_id, .. } => {
            state.session.selected_session_id.as_deref() == Some(session_id.as_str())
                && matches!(state.session.recovery, RecoveryState::Reconnecting { .. })
        }
        EffectResult::WatchFailed { session_id } => {
            state.session.selected_session_id.as_deref() == Some(session_id.as_str())
        }
        EffectResult::ReconnectFailed {
            session_id,
            attempt,
        } => {
            state.session.selected_session_id.as_deref() == Some(session_id.as_str())
                && state.session.recovery == (RecoveryState::Reconnecting { attempt: *attempt })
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
        EffectResult::ApprovalResponded {
            session_id,
            approval_request_id,
            decision,
            ..
        }
        | EffectResult::ApprovalResponseFailed {
            session_id,
            approval_request_id,
            decision,
            ..
        } => {
            state.session.selected_session_id.as_deref() == Some(session_id.as_str())
                && state
                    .approval_correlation
                    .as_ref()
                    .is_some_and(|correlation| {
                        correlation.session_id == *session_id
                            && correlation.request_id == *approval_request_id
                    })
                && state.approval.as_ref().is_some_and(|approval| {
                    approval.posture
                        == (ApprovalPosture::Submitting {
                            effect_id: completion.id,
                            decision: *decision,
                        })
                })
        }
        EffectResult::TasksFetched(_) => state.tasks_view.data.is_loading_effect(completion.id),
        EffectResult::SkillsFetched(_) => state.skills_view.data.is_loading_effect(completion.id),
        EffectResult::McpFetched(_) => state.mcp_view.data.is_loading_effect(completion.id),
        EffectResult::ChannelsFetched(_) => {
            state.channels_view.data.is_loading_effect(completion.id)
        }
        EffectResult::DiagnosticsFetched(_) => {
            state.diagnostics_view.data.is_loading_effect(completion.id)
        }
        EffectResult::OperatorMutationApplied { intent } => state
            .operator_mutation
            .matches_submission(completion.id, intent),
        EffectResult::Failed(EffectFailureCode::OperatorMutationFailed) => {
            matches!(
                state.operator_mutation,
                OperatorMutationState::Submitting { effect_id, .. } if effect_id == completion.id
            ) || state
                .skill_review
                .as_ref()
                .is_some_and(|review| review.in_flight == Some(completion.id))
        }
        EffectResult::Failed(EffectFailureCode::SubmitFailed) => state
            .conversation
            .pending_user
            .as_ref()
            .is_some_and(|pending| {
                pending.effect_id == completion.id && pending.scope == completion.scope
            }),
        EffectResult::Failed(EffectFailureCode::CreateSessionFailed) => {
            matches!(
                state.session.creation,
                SessionCreationState::Creating { .. }
            )
        }
        EffectResult::Failed(EffectFailureCode::ApprovalFailed) => {
            state.approval.as_ref().is_some_and(|approval| {
                matches!(
                    approval.posture,
                    ApprovalPosture::Submitting { effect_id, .. } if effect_id == completion.id
                )
            })
        }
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
            | EffectResult::WatchFailed { .. }
            | EffectResult::ReconnectFailed { .. }
    ) && !state.can_issue_effects(1)
    {
        return Reduction::unchanged();
    }
    if matches!(&completion.result, EffectResult::SessionCreated { .. })
        && (!state.can_issue_effects(3) || state.session.generation == u64::MAX)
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
        EffectResult::SessionCreated { session_id } => {
            let pending = match std::mem::take(&mut state.session.creation) {
                SessionCreationState::Creating { pending } => pending,
                other => {
                    state.session.creation = other;
                    return Reduction::unchanged();
                }
            };
            let cancelled_scope = prepare_session_switch(state, session_id.clone());
            state.session.creation = SessionCreationState::LoadingCreated {
                session_id: session_id.clone(),
                pending,
            };
            if cancelled_scope != EffectScope::root() {
                effects.push(state.issue_effect(EffectKind::CancelScope { cancelled_scope }));
            }
            effects.push(state.issue_effect(EffectKind::LoadSession {
                session_id: session_id.clone(),
            }));
            effects.push(state.issue_root_effect(EffectKind::ListSessions));
        }
        EffectResult::SessionsListed(summaries) => {
            apply_sessions_listed(state, summaries);
        }
        EffectResult::PendingInteractionLoaded(pending) if state.interaction_load == Some(completion.id) => {
            state.interaction_load = None;
            state.pending_interaction = pending.filter(|item| state.session.selected_session_id.as_deref() == Some(&item.session_id));
            if let Some(item) = state.pending_interaction.as_ref() {
                let presentation = if let Ok(plan) = zen_agent_client::PlanReviewInteraction::parse(item) {
                    Some(format!("Plan revision {}\n\n{}", plan.plan_revision, plan.markdown))
                } else if let Ok(question) = zen_agent_client::QuestionInteraction::parse(item) {
                    let mut text = question.question;
                    for (index, option) in question.options.iter().enumerate() {
                        text.push_str(&format!("\n{}. {}", index + 1, option.label));
                    }
                    Some(text)
                } else {
                    None
                };
                if let Some(text) = presentation {
                    insert_interaction_message(state, format!("interaction:{}", item.interaction_id), item.revision, &text);
                }
            }
            state.dirty.composer = true;
        }
        EffectResult::SessionPlanModeChanged { enabled } => {
            let text = if enabled { "Plan Mode enabled" } else { "Plan Mode disabled" };
            insert_interaction_message(state, format!("plan-mode:{}", completion.id.0), 1, text);
            state.composer.buffer.clear();
            state.composer.cursor = 0;
            state.dirty.composer = true;
        }
        EffectResult::WebResearchCommandCompleted(message) => {
            insert_interaction_message(state, format!("web-research:{}", completion.id.0), 1, &message);
        }
        EffectResult::InteractionResolved { interaction_id, succeeded } if state.interaction_resolution == Some(completion.id) => {
            state.interaction_resolution = None;
            if succeeded {
                if state.pending_interaction.as_ref().is_some_and(|item| item.interaction_id == interaction_id) {
                    state.pending_interaction = None;
                }
                state.composer.buffer.clear();
                state.composer.cursor = 0;
            } else {
                state.notifications.push(AppNotice { code: AppNoticeCode::InvalidAction });
            }
            if let Some(session_id) = state.session.selected_session_id.clone() {
                effects.extend(load_pending_interaction(state, &session_id));
            }
            state.dirty.composer = true;
            state.dirty.status_bar = true;
        }
        EffectResult::PendingInteractionLoaded(_) | EffectResult::InteractionResolved { .. } => {}
        EffectResult::ExecutionTodoLoaded(todo) => {
            if let Some(todo) = todo { apply_execution_todo(state, todo); }
        }
        EffectResult::SessionLoaded {
            session_id,
            blocks,
            applied_sequence,
            pending_approval,
        } => {
            if blocks.iter().any(|block| matches!(block, ConversationBlock::TaskStatus(task) if task.state.eq_ignore_ascii_case("WAITING_INTERACTION"))) {
                effects.extend(load_pending_interaction(state, &session_id));
            }
            let pending_first = match &state.session.creation {
                SessionCreationState::LoadingCreated {
                    session_id: created_session_id,
                    ..
                } if created_session_id == &session_id => {
                    let SessionCreationState::LoadingCreated { pending, .. } =
                        std::mem::take(&mut state.session.creation)
                    else {
                        unreachable!("creation state matched before take")
                    };
                    pending
                }
                _ => None,
            };
            state.session.loading = SessionLoading::Idle;
            replace_session_projection(
                state,
                blocks,
                applied_sequence,
                ProjectionReplaceMode::InitialSessionLoad,
            );
            state.session.recovery = RecoveryState::Watching;
            state.dirty.sessions = true;
            if let Some(pending) = pending_approval {
                install_pending_approval(
                    state,
                    session_id.clone(),
                    pending.approval_request_id,
                    pending.block,
                    pending.legal_scopes,
                    pending.reusable_approval_allowed,
                );
            }
            effects.push(state.issue_effect(EffectKind::WatchEvents {
                session_id: session_id.clone(),
                after_sequence: applied_sequence,
            }));
            if let Some(pending) = pending_first {
                effects.push(issue_prompt_submit(
                    state,
                    session_id.clone(),
                    pending.text,
                    pending.skills,
                ));
            }
            if state.can_issue_effects(1) {
                effects.push(state.issue_effect(EffectKind::LoadExecutionTodo { session_id }));
            }
        }
        EffectResult::SessionResynced {
            session_id,
            blocks,
            applied_sequence,
        } => {
            replace_session_projection(
                state,
                blocks,
                applied_sequence,
                ProjectionReplaceMode::PreserveViewport,
            );
            state.session.recovery = RecoveryState::Watching;
            state.session.watch_mode = state.session.requested_watch_mode;
            state.connection = ConnectionState::Connected;
            state.dirty.header = true;
            effects.extend(load_pending_interaction(state, &session_id));
            effects.push(state.issue_effect(EffectKind::WatchEvents {
                session_id: session_id.clone(),
                after_sequence: applied_sequence,
            }));
            if state.can_issue_effects(1) {
                effects.push(state.issue_effect(EffectKind::LoadExecutionTodo { session_id }));
            }
        }
        EffectResult::Reconnected {
            session_id,
            after_sequence: _,
        } => {
            state.session.recovery = RecoveryState::Resyncing;
            state.connection = ConnectionState::Connected;
            state.dirty.header = true;
            state.dirty.status_bar = true;
            effects.push(state.issue_effect(EffectKind::ResyncSession { session_id }));
        }
        EffectResult::WatchFailed { session_id } => {
            state.notifications.push(AppNotice {
                code: AppNoticeCode::WatchDegraded,
            });
            return retry_or_exhaust(state, session_id, state.session.recovery_attempt);
        }
        EffectResult::ReconnectFailed {
            session_id,
            attempt,
        } => {
            return retry_or_exhaust(state, session_id, attempt);
        }
        EffectResult::Interrupted {
            blocks,
            applied_sequence,
            ..
        } => {
            if let Some(pending) = state.conversation.pending_user.take() {
                state.retire_effect(pending.effect_id);
            }
            clear_interrupt_posture(state);
            state.composer.submission = SubmissionState::Idle;
            state.dirty.composer = true;
            state.dirty.status_bar = true;
            replace_session_projection(
                state,
                blocks,
                applied_sequence,
                ProjectionReplaceMode::PreserveViewport,
            );
        }
        EffectResult::ApprovalResponded {
            blocks,
            applied_sequence,
            effective_scope,
            ..
        } => {
            state.notifications.push(AppNotice {
                code: match effective_scope {
                    zen_agent_client::ApprovalScopeSnapshot::Once => {
                        AppNoticeCode::ApprovalOnceApplied
                    }
                    zen_agent_client::ApprovalScopeSnapshot::Session => {
                        AppNoticeCode::ApprovalSessionApplied
                    }
                    zen_agent_client::ApprovalScopeSnapshot::ExactRule => {
                        AppNoticeCode::ApprovalExactRuleApplied
                    }
                    zen_agent_client::ApprovalScopeSnapshot::Unspecified
                    | zen_agent_client::ApprovalScopeSnapshot::Unknown(_) => {
                        AppNoticeCode::ApprovalScopeUnknown
                    }
                },
            });
            replace_session_projection(
                state,
                blocks,
                applied_sequence,
                ProjectionReplaceMode::PreserveViewport,
            );
            state.approval = None;
            state.skill_review = None;
            state.confirmation = None;
            state.approval_correlation = None;
            state.context.approval = None;
            if matches!(
                state.overlay.map(|overlay| overlay.kind),
                Some(OverlayKind::Approval | OverlayKind::Confirmation)
            ) {
                state.overlay = None;
            }
            state.dirty.overlay = true;
            state.dirty.context = true;
            state.dirty.status_bar = true;
        }
        EffectResult::ApprovalResponseFailed {
            blocks,
            applied_sequence,
            decision,
            ..
        } => {
            if let Some(approval) = state.approval.as_mut() {
                approval.posture = ApprovalPosture::Failed { decision };
            }
            replace_session_projection(
                state,
                blocks,
                applied_sequence,
                ProjectionReplaceMode::PreserveViewport,
            );
            state.notifications.push(AppNotice {
                code: AppNoticeCode::EffectFailed(EffectFailureCode::ApprovalFailed),
            });
            // Keep the safe approval context available for retry while exposing
            // the persisted continuation failure in the conversation.
            if matches!(
                state.overlay.map(|overlay| overlay.kind),
                Some(OverlayKind::Approval | OverlayKind::Confirmation)
            ) {
                state.overlay = None;
            }
            state.dirty.overlay = true;
            state.dirty.status_bar = true;
        }
        EffectResult::ScopeCancelled => {}
        EffectResult::StatusSnapshotFetched(blocks) => {
            if matches!(
                state.status_view.control_plane,
                LoadState::Loading { effect_id } if effect_id == completion.id
            ) {
                state.status_view.control_plane = LoadState::Ready(blocks);
                state.dirty.work_view = true;
            }
        }
        EffectResult::StatusSkillCatalogFetched(blocks) => {
            if matches!(
                state.status_view.skill_catalog,
                LoadState::Loading { effect_id } if effect_id == completion.id
            ) {
                state.status_view.skill_catalog = LoadState::Ready(blocks);
                state.dirty.work_view = true;
            }
        }
        EffectResult::TasksFetched(tasks) => {
            state.tasks_view.data = LoadState::Ready(tasks);
            clamp_tasks_selection(state);
            state.dirty.work_view = true;
        }
        EffectResult::SkillUsePrepared(snapshot) => {
            if let Some(review) = state.skill_review.as_mut().filter(|review| {
                review.in_flight == Some(completion.id)
                    && review.scope == completion.scope
                    && review.skill_name == snapshot.skill_name
                    && review.scope.session_id.as_deref() == Some(snapshot.session_id.as_str())
            }) {
                review.in_flight = None;
                review.snapshot = Some(snapshot);
                state.dirty.work_view = true;
            }
        }
        EffectResult::SkillUseConfirmed(snapshot) => {
            if state.skill_review.as_ref().is_some_and(|review| {
                review.in_flight == Some(completion.id)
                    && review.submitting
                    && review.skill_name == snapshot.skill_name
            }) {
                state.skill_review = None;
                state.skill_use_result = Some(snapshot);
                let refresh = issue_skills_fetch(state, true);
                effects.extend(refresh.effects);
                state.dirty.work_view = true;
            }
        }
        EffectResult::SkillReviewRejected => {
            if state
                .skill_review
                .as_ref()
                .is_some_and(|review| review.in_flight == Some(completion.id) && review.submitting)
            {
                state.skill_review = None;
                effects.extend(issue_skills_fetch(state, true).effects);
                state.dirty.work_view = true;
            }
        }
        EffectResult::SkillsFetched(skills) => {
            if let Some(page) = state.pending_skill_page.take() {
                match page.navigation {
                    SkillPageNavigation::Forward(page_token) => {
                        state
                            .skill_page_history
                            .push(state.skill_current_page_token.replace(page_token));
                    }
                    SkillPageNavigation::Backward(page_token) => {
                        let _ = state.skill_page_history.pop();
                        state.skill_current_page_token = page_token;
                    }
                }
                state.skills_view.selected = 0;
                state.skills_view.detail_open = false;
                state.skill_detail_scroll = 0;
            }
            state.skills_view.data = LoadState::Ready(skills);
            clamp_skills_selection(state);
            state.dirty.work_view = true;
        }
        EffectResult::McpFetched(data) => {
            state.mcp_view.data = LoadState::Ready(data);
            clamp_mcp_selection(state);
            state.dirty.work_view = true;
        }
        EffectResult::ChannelsFetched(data) => {
            state.channels_view.data = LoadState::Ready(data);
            clamp_channels_selection(state);
            state.dirty.work_view = true;
        }
        EffectResult::DiagnosticsFetched(data) => {
            state.diagnostics_view.data = LoadState::Ready(data);
            clamp_diagnostics_selection(state);
            state.dirty.work_view = true;
        }
        EffectResult::OperatorMutationApplied { .. } => {
            state.operator_mutation = OperatorMutationState::Idle;
            state.dirty.overlay = true;
            state.dirty.status_bar = true;
            if state.route == Route::WorkView(WorkViewKind::Tasks) && state.can_issue_effects(1) {
                let refresh = state.issue_effect(EffectKind::FetchTasks);
                state.tasks_view.data = LoadState::Loading {
                    effect_id: refresh.id,
                };
                state.dirty.work_view = true;
                effects.push(refresh);
            } else if state.route == Route::WorkView(WorkViewKind::Mcp)
                && state.can_issue_effects(1)
            {
                let refresh = state.issue_effect(EffectKind::FetchMcp);
                state.mcp_view.data = LoadState::Loading {
                    effect_id: refresh.id,
                };
                state.dirty.work_view = true;
                effects.push(refresh);
            } else if state.route == Route::WorkView(WorkViewKind::Skills)
                && state.can_issue_effects(1)
            {
                effects.push(fetch_first_skill_page(state, false));
            } else if state.route == Route::WorkView(WorkViewKind::Channels)
                && state.can_issue_effects(1)
            {
                let refresh = state.issue_effect(EffectKind::FetchChannels {
                    filter: state.channel_filter.clone(),
                });
                state.channels_view.data = LoadState::Loading {
                    effect_id: refresh.id,
                };
                state.dirty.work_view = true;
                effects.push(refresh);
            }
        }
        EffectResult::SubmitReconciled {
            session_id,
            blocks,
            applied_sequence,
            disposition,
            pending_approval,
        } => {
            if disposition == SubmitDisposition::WaitingInteraction {
                effects.extend(load_pending_interaction(state, &session_id));
            }
            let blocks =
                merge_reconciled_blocks(state.conversation.scrollback.store.blocks(), blocks);
            let refresh_sessions = state
                .conversation
                .pending_user
                .as_ref()
                .is_some_and(|pending| pending.refresh_sessions_on_success)
                && blocks
                    .iter()
                    .any(|block| matches!(block, ConversationBlock::User(_)));
            clear_interrupt_posture(state);
            replace_session_projection(
                state,
                blocks,
                applied_sequence,
                ProjectionReplaceMode::InitialSessionLoad,
            );
            state.conversation.pending_user = None;
            state.composer.submission = SubmissionState::Idle;
            state.dirty.composer = true;
            state.dirty.status_bar = true;
            if refresh_sessions && state.can_issue_effects(1) {
                effects.push(state.issue_root_effect(EffectKind::ListSessions));
            }
            if let Some(pending) = pending_approval {
                let already_showing =
                    state
                        .approval_correlation
                        .as_ref()
                        .is_some_and(|correlation| {
                            correlation.request_id == pending.approval_request_id
                                && correlation.session_id == *session_id
                        });
                if !already_showing {
                    install_pending_approval(
                        state,
                        session_id.clone(),
                        pending.approval_request_id,
                        pending.block,
                        pending.legal_scopes,
                        pending.reusable_approval_allowed,
                    );
                } else if let Some(approval) = state.approval.as_mut() {
                    if approval.posture == ApprovalPosture::AwaitingDecision {
                        let first_session_scope = !approval
                            .legal_scopes
                            .contains(&zen_agent_client::ApprovalScopeSnapshot::Session);
                        approval.legal_scopes = normalized_approval_scopes(
                            pending.legal_scopes,
                            pending.reusable_approval_allowed,
                        );
                        if first_session_scope
                            && approval
                                .legal_scopes
                                .contains(&zen_agent_client::ApprovalScopeSnapshot::Session)
                            && session_program_envelope_is_informed(&pending.block)
                        {
                            approval.block = pending.block.clone();
                            approval.selected_scope =
                                zen_agent_client::ApprovalScopeSnapshot::Session;
                        }
                        if !approval.legal_scopes.contains(&approval.selected_scope) {
                            approval.selected_scope = zen_agent_client::ApprovalScopeSnapshot::Once;
                        }
                        state.dirty.overlay = true;
                    }
                }
            } else if disposition == SubmitDisposition::WaitingApproval && state.approval.is_none()
            {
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
            clear_interrupt_posture(state);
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
        EffectResult::Failed(EffectFailureCode::CreateSessionFailed) => {
            if let SessionCreationState::Creating { pending } =
                std::mem::take(&mut state.session.creation)
            {
                restore_pending_first_submit(state, pending);
            }
            state.notifications.push(AppNotice {
                code: AppNoticeCode::EffectFailed(EffectFailureCode::CreateSessionFailed),
            });
            state.dirty.status_bar = true;
        }
        EffectResult::Failed(EffectFailureCode::LoadSessionFailed)
            if matches!(
                state.session.creation,
                SessionCreationState::LoadingCreated { .. }
            ) =>
        {
            let SessionCreationState::LoadingCreated { pending, .. } =
                std::mem::take(&mut state.session.creation)
            else {
                unreachable!("guard checked created-session load")
            };
            restore_pending_first_submit(state, pending);
            state.session.loading = SessionLoading::Idle;
            state.notifications.push(AppNotice {
                code: AppNoticeCode::EffectFailed(EffectFailureCode::LoadSessionFailed),
            });
            state.dirty.status_bar = true;
        }
        EffectResult::Failed(EffectFailureCode::ApprovalFailed) => {
            let Some(approval) = state.approval.as_mut() else {
                return Reduction::unchanged();
            };
            let ApprovalPosture::Submitting { decision, .. } = approval.posture else {
                return Reduction::unchanged();
            };
            approval.posture = ApprovalPosture::Failed { decision };
            state.notifications.push(AppNotice {
                code: AppNoticeCode::EffectFailed(EffectFailureCode::ApprovalFailed),
            });
            state.dirty.overlay = true;
            state.dirty.status_bar = true;
        }
        EffectResult::Failed(EffectFailureCode::OperatorFetchFailed) => {
            if state
                .skill_review
                .as_ref()
                .is_some_and(|review| review.in_flight == Some(completion.id))
            {
                state.skill_review = None;
                state.dirty.work_view = true;
            }
            if matches!(
                state.status_view.control_plane,
                LoadState::Loading { effect_id } if effect_id == completion.id
            ) {
                state.status_view.control_plane =
                    LoadState::Failed(EffectFailureCode::OperatorFetchFailed);
                state.dirty.work_view = true;
            } else if matches!(
                state.status_view.skill_catalog,
                LoadState::Loading { effect_id } if effect_id == completion.id
            ) {
                state.status_view.skill_catalog =
                    LoadState::Failed(EffectFailureCode::OperatorFetchFailed);
                state.dirty.work_view = true;
            } else if state.tasks_view.data.is_loading_effect(completion.id) {
                state.tasks_view.data = LoadState::Failed(EffectFailureCode::OperatorFetchFailed);
                state.dirty.work_view = true;
            } else if state.skills_view.data.is_loading_effect(completion.id) {
                state.skills_view.data = state.pending_skill_page.take().map_or(
                    LoadState::Failed(EffectFailureCode::OperatorFetchFailed),
                    |page| page.previous_data,
                );
                state.dirty.work_view = true;
            } else if state.mcp_view.data.is_loading_effect(completion.id) {
                state.mcp_view.data = LoadState::Failed(EffectFailureCode::OperatorFetchFailed);
                state.dirty.work_view = true;
            } else if state.channels_view.data.is_loading_effect(completion.id) {
                state.channels_view.data =
                    LoadState::Failed(EffectFailureCode::OperatorFetchFailed);
                state.dirty.work_view = true;
            } else if state.diagnostics_view.data.is_loading_effect(completion.id) {
                state.diagnostics_view.data =
                    LoadState::Failed(EffectFailureCode::OperatorFetchFailed);
                state.dirty.work_view = true;
            }
            state.notifications.push(AppNotice {
                code: AppNoticeCode::EffectFailed(EffectFailureCode::OperatorFetchFailed),
            });
            state.dirty.status_bar = true;
        }
        EffectResult::Failed(EffectFailureCode::OperatorMutationFailed) => {
            if state
                .skill_review
                .as_ref()
                .is_some_and(|review| review.in_flight == Some(completion.id))
            {
                state.skill_review = None;
                state.notifications.push(AppNotice {
                    code: AppNoticeCode::EffectFailed(EffectFailureCode::OperatorMutationFailed),
                });
                state.dirty.work_view = true;
                state.dirty.status_bar = true;
                return Reduction::changed(vec![]);
            }
            let OperatorMutationState::Submitting { pending, .. } =
                std::mem::take(&mut state.operator_mutation)
            else {
                return Reduction::unchanged();
            };
            state.operator_mutation = OperatorMutationState::Failed { pending };
            state.notifications.push(AppNotice {
                code: AppNoticeCode::EffectFailed(EffectFailureCode::OperatorMutationFailed),
            });
            state.dirty.overlay = true;
            state.dirty.status_bar = true;
        }
        EffectResult::Failed(EffectFailureCode::ResyncFailed) => {
            let Some(session_id) = state.session.selected_session_id.clone() else {
                return Reduction::unchanged();
            };
            state.notifications.push(AppNotice {
                code: AppNoticeCode::EffectFailed(EffectFailureCode::ResyncFailed),
            });
            return retry_or_exhaust(state, session_id, state.session.recovery_attempt);
        }
        EffectResult::Failed(
            code @ (EffectFailureCode::AuthenticationRequired
            | EffectFailureCode::CredentialStorageUnavailable),
        ) => {
            // Stop automatic recovery without dropping a pending user's input or leaving
            // an approval/mutation referring to the effect retired above.
            if let Some(session_id) = state.session.selected_session_id.clone() {
                effects.extend(retry_or_exhaust(state, session_id, MAX_RECONNECT_ATTEMPTS).effects);
            }
            match std::mem::take(&mut state.session.creation) {
                SessionCreationState::Creating { pending }
                | SessionCreationState::LoadingCreated { pending, .. } => {
                    restore_pending_first_submit(state, pending)
                }
                _ => {}
            }
            if let Some(approval) = state.approval.as_mut() {
                if let ApprovalPosture::Submitting {
                    effect_id,
                    decision,
                } = approval.posture
                {
                    if effect_id == completion.id {
                        approval.posture = ApprovalPosture::Failed { decision };
                    }
                }
            }
            if matches!(state.operator_mutation, OperatorMutationState::Submitting { effect_id, .. } if effect_id == completion.id)
            {
                if let OperatorMutationState::Submitting { pending, .. } =
                    std::mem::take(&mut state.operator_mutation)
                {
                    state.operator_mutation = OperatorMutationState::Failed { pending };
                }
            }
            if state
                .skill_review
                .as_ref()
                .is_some_and(|review| review.in_flight == Some(completion.id))
            {
                state.skill_review = None;
            }
            clear_interrupt_posture(state);
            state.session.loading = SessionLoading::Idle;
            state.session.recovery = RecoveryState::Exhausted;
            state.connection = ConnectionState::Degraded;
            state.notifications.push(AppNotice {
                code: AppNoticeCode::EffectFailed(code),
            });
            state.dirty.header = true;
            state.dirty.status_bar = true;
            state.dirty.overlay = true;
            state.dirty.work_view = true;
        }
        EffectResult::Failed(code) => {
            if code == EffectFailureCode::InterruptFailed {
                clear_interrupt_posture(state);
            }
            state.session.loading = SessionLoading::Idle;
            state.notifications.push(AppNotice {
                code: AppNoticeCode::EffectFailed(code),
            });
            state.dirty.status_bar = true;
        }
    }

    Reduction::changed(effects)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProjectionReplaceMode {
    InitialSessionLoad,
    PreserveViewport,
}

fn replace_session_projection(
    state: &mut AppState,
    mut blocks: Vec<ConversationBlock>,
    applied_sequence: u64,
    mode: ProjectionReplaceMode,
) {
    absorb_context_blocks(state, &blocks);
    blocks.retain(|block| {
        !matches!(
            block,
            ConversationBlock::TaskStatus(_)
                | ConversationBlock::ToolCall(_)
                | ConversationBlock::Approval(_)
        )
    });
    state.conversation.scrollback.replace_all(blocks);
    if mode == ProjectionReplaceMode::InitialSessionLoad {
        state.conversation.scrollback.follow_latest();
    }
    state.conversation.applied_sequence = applied_sequence;
    state.dirty.conversation = true;
    state.dirty.status_bar = true;
}

fn absorb_context_blocks(state: &mut AppState, blocks: &[ConversationBlock]) {
    let mut changed = false;
    for block in blocks {
        match block {
            ConversationBlock::TaskStatus(block) => {
                state.context.task = Some(block.clone());
                changed = true;
            }
            ConversationBlock::ToolCall(block) => {
                state.context.tool = Some(block.clone());
                changed = true;
            }
            ConversationBlock::Approval(block) => {
                state.context.approval = Some(block.clone());
                changed = true;
            }
            ConversationBlock::Error(block) => {
                state.context.error = Some(block.clone());
                changed = true;
            }
            _ => {}
        }
    }
    if changed {
        state.dirty.context = true;
    }
}

fn reduce_composer(state: &mut AppState, action: ComposerAction) -> Reduction {
    if state.session.creation != SessionCreationState::Idle {
        return Reduction::unchanged();
    }
    if matches!(action, ComposerAction::ConfigureSkills(_)) {
        let ComposerAction::ConfigureSkills(skills) = action else {
            unreachable!("configure match checked above");
        };
        if state.composer.configured_skills == skills {
            return Reduction::unchanged();
        }
        state.context.skills = skills
            .iter()
            .map(|name| SkillSummary {
                name: name.clone(),
                state: "configured".to_owned(),
            })
            .collect();
        state.composer.configured_skills = skills;
        state.dirty.context = true;
        return Reduction::changed(Vec::new());
    }
    if state.route == Route::WorkView(WorkViewKind::Channels) {
        return match action {
            ComposerAction::InsertText(text) if text == "/" && !state.channel_filter_mode => {
                state.channel_filter_mode = true;
                state.dirty.work_view = true;
                Reduction::changed(Vec::new())
            }
            ComposerAction::InsertText(text) | ComposerAction::Paste(text)
                if state.channel_filter_mode =>
            {
                reduce_operator(
                    state,
                    OperatorAction::SetFilter(format!("{}{}", state.channel_filter, text)),
                )
            }
            ComposerAction::Backspace if state.channel_filter_mode => {
                let mut filter = state.channel_filter.clone();
                filter.pop();
                reduce_operator(state, OperatorAction::SetFilter(filter))
            }
            ComposerAction::InsertText(text)
                if state.channels_view.detail_open && matches!(text.as_str(), "a" | "r" | "R") =>
            {
                let code = match text.as_str() {
                    "a" => "operator.channel.approve",
                    "r" => "operator.channel.reject",
                    "R" => "operator.channel.reset",
                    _ => unreachable!("guarded channel shortcut"),
                };
                request_selected_channel_intent(state, code)
            }
            ComposerAction::InsertText(text) if text == "r" => {
                reduce_operator(state, OperatorAction::Refresh)
            }
            _ => Reduction::unchanged(),
        };
    }
    if state.route == Route::WorkView(WorkViewKind::Skills)
        && matches!(&action, ComposerAction::InsertText(text) if text == "x")
    {
        if state.approval.is_some()
            || state.confirmation.is_some()
            || !matches!(state.operator_mutation, OperatorMutationState::Idle)
        {
            return Reduction::unchanged();
        }
        let pending = skill_data(state)
            .filter(|data| {
                data.usage
                    .as_ref()
                    .is_some_and(|usage| usage.daily_use_ui_enabled)
            })
            .and_then(|data| data.rows.get(state.skills_view.selected))
            .and_then(|row| {
                row.intents.iter().find(|pending| {
                    matches!(
                        &pending.intent,
                        OperatorMutation::Skill(SkillMutationIntent::Detach { .. })
                    )
                })
            })
            .cloned();
        return pending.map_or_else(Reduction::unchanged, |pending| {
            submit_operator_mutation(state, pending)
        });
    }
    if state.route == Route::WorkView(WorkViewKind::Skills)
        && matches!(&action, ComposerAction::InsertText(text) if text == "p" || text == "]")
    {
        let token = skill_data(state)
            .and_then(|data| data.usage.as_ref())
            .and_then(|usage| usage.next_page_token.clone());
        if let Some(page_token) = token {
            if state.skill_review.is_none() && state.can_issue_effects(1) {
                return fetch_skill_page(state, SkillPageNavigation::Forward(page_token));
            }
        }
        return Reduction::unchanged();
    }
    if state.route == Route::WorkView(WorkViewKind::Skills)
        && matches!(&action, ComposerAction::InsertText(text) if text == "P" || text == "[")
    {
        if state.skill_review.is_none() && state.can_issue_effects(1) && skill_data(state).is_some()
        {
            if let Some(previous_token) = state.skill_page_history.last().cloned() {
                return fetch_skill_page(state, SkillPageNavigation::Backward(previous_token));
            }
        }
        return Reduction::unchanged();
    }
    if state.route == Route::WorkView(WorkViewKind::Skills)
        && matches!(&action, ComposerAction::InsertText(text) if text == "d")
    {
        state.skills_view.detail_open = !state.skills_view.detail_open;
        state.skill_detail_scroll = 0;
        state.dirty.work_view = true;
        return Reduction::changed(vec![]);
    }
    if state.route == Route::WorkView(WorkViewKind::Skills) && state.skills_view.detail_open {
        if let ComposerAction::InsertText(text) = &action {
            match text.as_str() {
                "J" => return scroll_skill_details(state, true),
                "K" => return scroll_skill_details(state, false),
                _ => {}
            }
        }
    }
    if matches!(state.route, Route::WorkView(_)) {
        return match action {
            ComposerAction::InsertText(text) if text == "r" => {
                reduce_operator(state, OperatorAction::Refresh)
            }
            _ => Reduction::unchanged(),
        };
    }
    if state.overlay.is_some() {
        return Reduction::unchanged();
    }

    match action {
        ComposerAction::ConfigureSkills(_) => unreachable!("handled above"),
        ComposerAction::ReplaceBuffer(buffer) => {
            state.composer.cursor = buffer.len();
            state.composer.buffer = buffer;
            reset_history_navigation(state);
            refresh_completion(state);
            mark_composer_changed(state)
        }
        ComposerAction::InsertText(text) | ComposerAction::Paste(text)
            if state.focus == FocusTarget::Composer =>
        {
            reduce_composer_insert(state, &text)
        }
        ComposerAction::Backspace if state.focus == FocusTarget::Composer => {
            let previous = previous_char_boundary(&state.composer.buffer, state.composer.cursor);
            if previous == state.composer.cursor {
                return Reduction::unchanged();
            }
            state.composer.buffer.drain(previous..state.composer.cursor);
            state.composer.cursor = previous;
            reset_history_navigation(state);
            refresh_completion(state);
            mark_composer_changed(state)
        }
        ComposerAction::Delete if state.focus == FocusTarget::Composer => {
            let next = next_char_boundary(&state.composer.buffer, state.composer.cursor);
            if next == state.composer.cursor {
                return Reduction::unchanged();
            }
            state.composer.buffer.drain(state.composer.cursor..next);
            reset_history_navigation(state);
            refresh_completion(state);
            mark_composer_changed(state)
        }
        ComposerAction::MoveLeft if state.focus == FocusTarget::Composer => {
            let previous = previous_char_boundary(&state.composer.buffer, state.composer.cursor);
            if previous == state.composer.cursor {
                return Reduction::unchanged();
            }
            state.composer.cursor = previous;
            refresh_completion(state);
            mark_composer_changed(state)
        }
        ComposerAction::MoveRight if state.focus == FocusTarget::Composer => {
            let next = next_char_boundary(&state.composer.buffer, state.composer.cursor);
            if next == state.composer.cursor {
                return Reduction::unchanged();
            }
            state.composer.cursor = next;
            refresh_completion(state);
            mark_composer_changed(state)
        }
        ComposerAction::InsertNewline if state.focus == FocusTarget::Composer => {
            reduce_composer_insert(state, "\n")
        }
        ComposerAction::HistoryPrevious if state.focus == FocusTarget::Composer => {
            browse_history(state, -1)
        }
        ComposerAction::HistoryNext if state.focus == FocusTarget::Composer => {
            browse_history(state, 1)
        }
        ComposerAction::RefreshCompletion if state.focus == FocusTarget::Composer => {
            let before = state.composer.completion.clone();
            refresh_completion(state);
            if state.composer.completion == before {
                Reduction::unchanged()
            } else {
                mark_composer_changed(state)
            }
        }
        ComposerAction::AcceptCompletion if state.focus == FocusTarget::Composer => {
            accept_completion(state)
        }
        ComposerAction::Clear => clear_composer(state),
        ComposerAction::Submit { skills } => reduce_submit(state, skills),
        ComposerAction::InsertText(_)
        | ComposerAction::Paste(_)
        | ComposerAction::Backspace
        | ComposerAction::Delete
        | ComposerAction::MoveLeft
        | ComposerAction::MoveRight
        | ComposerAction::InsertNewline
        | ComposerAction::HistoryPrevious
        | ComposerAction::HistoryNext
        | ComposerAction::RefreshCompletion
        | ComposerAction::AcceptCompletion => Reduction::unchanged(),
    }
}

fn reduce_chat(state: &mut AppState, action: ChatAction) -> Reduction {
    if let Some(overlay) = state.overlay {
        return match (overlay.kind, action) {
            (OverlayKind::Context, ChatAction::ScrollBy(delta)) => scroll_context(state, delta),
            _ => Reduction::unchanged(),
        };
    }
    match action {
        ChatAction::ScrollBy(delta) if state.focus == FocusTarget::Context => {
            scroll_context(state, delta)
        }
        ChatAction::ScrollBy(delta) => scroll_conversation(state, delta),
        ChatAction::FollowLatest => {
            let viewport = &state.conversation.scrollback.viewport;
            if viewport.follow() && viewport.unseen_blocks() == 0 {
                return Reduction::unchanged();
            }
            state.conversation.scrollback.follow_latest();
            state.dirty.conversation = true;
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
        ChatAction::ToggleFold(block_id) => {
            if !state.conversation.scrollback.toggle_fold(block_id) {
                return Reduction::unchanged();
            }
            state.dirty.conversation = true;
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
    }
}

fn reduce_session(state: &mut AppState, action: SessionAction) -> Reduction {
    if state.overlay.is_some() {
        return Reduction::unchanged();
    }
    match action {
        SessionAction::Create => reduce_create_session(state),
        SessionAction::Reconnect => reduce_manual_reconnect(state),
        SessionAction::HighlightPrevious => move_session_highlight(state, -1),
        SessionAction::HighlightNext => move_session_highlight(state, 1),
        SessionAction::ActivateHighlighted => activate_highlighted_session(state),
        SessionAction::Select(session_id) => reduce_session_select(state, session_id),
    }
}

fn reduce_submit(state: &mut AppState, skills: Vec<String>) -> Reduction {
    if let Some(interaction) = state.pending_interaction.clone() {
        let answer = state.composer.buffer.trim();
        if state.interaction_resolution.is_some() || answer.is_empty() || !state.can_issue_effects(1) {
            return invalid_action(state);
        }
        let effect = state.issue_effect(EffectKind::ResolveInteraction { interaction, answer: answer.to_owned() });
        state.interaction_resolution = Some(effect.id);
        state.dirty.composer = true;
        return Reduction::changed(vec![effect]);
    }
    if state.interaction_resolution.is_some() {
        return invalid_action(state);
    }
    if let command @ ("/plan on" | "/plan off") = state.composer.buffer.trim() {
        let Some(session_id) = state.session.selected_session_id.clone() else {
            return invalid_action(state);
        };
        if !state.can_issue_effects(1) {
            return invalid_action(state);
        }
        let enabled = command == "/plan on";
        let effect = state.issue_effect(EffectKind::SetSessionPlanMode { session_id, enabled });
        return Reduction::changed(vec![effect]);
    }
    if let Some(command) = zen_agent_client::WebResearchCommand::parse(&state.composer.buffer) {
        let Some(session_id) = state.session.selected_session_id.clone() else {
            return invalid_action(state);
        };
        if !state.can_issue_effects(1) {
            return invalid_action(state);
        }
        state.composer.buffer.clear();
        state.composer.cursor = 0;
        state.composer.completion = None;
        state.dirty.composer = true;
        let effect = state.issue_effect(EffectKind::WebResearchCommand { session_id, command });
        return Reduction::changed(vec![effect]);
    }
    if let Some(command) = matching_local_slash(&state.composer.buffer) {
        return execute_local_slash(state, command);
    }
    let Some(session_id) = state.session.selected_session_id.clone() else {
        if state.session.creation != SessionCreationState::Idle
            || state.composer.submission != SubmissionState::Idle
            || state.composer.buffer.trim().is_empty()
            || !state.can_issue_effects(1)
        {
            return invalid_action(state);
        }
        let text = std::mem::take(&mut state.composer.buffer);
        state.composer.cursor = 0;
        state.composer.completion = None;
        let effect = state.issue_root_effect(EffectKind::CreateSession);
        state.session.creation = SessionCreationState::Creating {
            pending: Some(PendingFirstSubmit { text, skills }),
        };
        state.dirty.composer = true;
        state.dirty.status_bar = true;
        return Reduction::changed(vec![effect]);
    };
    if state.session.loading == SessionLoading::LoadingSelected {
        return invalid_action(state);
    }
    if state.composer.submission != SubmissionState::Idle
        || state.composer.buffer.trim().is_empty()
        || !state.can_issue_effects(1)
    {
        return invalid_action(state);
    }

    let text = std::mem::take(&mut state.composer.buffer);
    state.composer.cursor = 0;
    state.composer.completion = None;
    let effect = issue_prompt_submit(state, session_id, text, skills);
    Reduction::changed(vec![effect])
}

fn insert_interaction_message(state: &mut AppState, id: String, revision: u64, text: &str) {
    use zen_agent_presentation::{BlockId, BlockMeta, CollapsePosture, MessageBlock, Sensitivity};
    state.conversation.scrollback.upsert(ConversationBlock::Assistant(MessageBlock {
        meta: BlockMeta {
            id: BlockId(id),
            revision,
            stream_key: None,
            sequence_no: None,
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Expanded,
        },
        text: zen_agent_presentation::redact_conversation_text(text).0,
    }));
    state.dirty.conversation = true;
}

fn issue_prompt_submit(
    state: &mut AppState,
    session_id: String,
    text: String,
    skills: Vec<String>,
) -> Effect {
    let refresh_sessions_on_success = !state
        .conversation
        .scrollback
        .store
        .blocks()
        .iter()
        .any(|block| matches!(block, ConversationBlock::User(_)));
    record_history(&mut state.composer.history, &text);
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
        refresh_sessions_on_success,
    });
    state.dirty.composer = true;
    state.dirty.conversation = true;
    state.dirty.status_bar = true;
    effect
}

fn restore_pending_first_submit(state: &mut AppState, pending: Option<PendingFirstSubmit>) {
    if let Some(pending) = pending {
        state.composer.buffer = pending.text;
        state.composer.cursor = state.composer.buffer.len();
        state.composer.configured_skills = pending.skills;
        state.composer.completion = None;
        state.dirty.composer = true;
    }
}

fn reduce_navigation(state: &mut AppState, action: NavigationAction) -> Reduction {
    if let Some(overlay) = state.overlay {
        return match (overlay.kind, action) {
            (OverlayKind::Sessions, NavigationAction::MovePrevious) => {
                move_session_highlight(state, -1)
            }
            (OverlayKind::Sessions, NavigationAction::MoveNext) => move_session_highlight(state, 1),
            (OverlayKind::Context, NavigationAction::MovePrevious) => scroll_context(state, 1),
            (OverlayKind::Context, NavigationAction::MoveNext) => scroll_context(state, -1),
            (OverlayKind::Sessions, NavigationAction::Activate) => {
                activate_session_and_return_to_chat(state)
            }
            (
                OverlayKind::Command
                | OverlayKind::Help
                | OverlayKind::Sessions
                | OverlayKind::Context,
                NavigationAction::CloseOverlay | NavigationAction::Escape,
            ) => close_overlay(state),
            _ => Reduction::unchanged(),
        };
    }

    if matches!(state.route, Route::WorkView(_)) {
        if state.route == Route::WorkView(WorkViewKind::Channels) && state.channel_filter_mode {
            return match action {
                NavigationAction::Activate
                | NavigationAction::Escape
                | NavigationAction::CloseOverlay => {
                    state.channel_filter_mode = false;
                    state.dirty.work_view = true;
                    Reduction::changed(Vec::new())
                }
                _ => Reduction::unchanged(),
            };
        }
        return match action {
            NavigationAction::MovePrevious => reduce_operator(state, OperatorAction::MovePrevious),
            NavigationAction::MoveNext => reduce_operator(state, OperatorAction::MoveNext),
            NavigationAction::Activate => reduce_operator(state, OperatorAction::Activate),
            NavigationAction::Escape | NavigationAction::CloseOverlay => {
                reduce_operator(state, OperatorAction::Escape)
            }
            NavigationAction::FocusNext
            | NavigationAction::FocusPrevious
            | NavigationAction::OpenOverlay(_)
            | NavigationAction::InterruptOrClear => Reduction::unchanged(),
        };
    }

    match action {
        NavigationAction::FocusNext => {
            if state.focus == FocusTarget::Composer && state.composer.completion.is_some() {
                return reduce_composer(state, ComposerAction::AcceptCompletion);
            }
            state.focus = state.focus.next();
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
        NavigationAction::FocusPrevious => {
            state.focus = state.focus.previous();
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
        NavigationAction::MovePrevious => match state.focus {
            FocusTarget::Sessions => move_session_highlight(state, -1),
            FocusTarget::Conversation => scroll_conversation(state, 1),
            FocusTarget::Context => scroll_context(state, 1),
            FocusTarget::Composer if state.composer.completion.is_some() => {
                move_completion(state, -1)
            }
            FocusTarget::Composer => reduce_composer(state, ComposerAction::HistoryPrevious),
        },
        NavigationAction::MoveNext => match state.focus {
            FocusTarget::Sessions => move_session_highlight(state, 1),
            FocusTarget::Conversation => scroll_conversation(state, -1),
            FocusTarget::Context => scroll_context(state, -1),
            FocusTarget::Composer if state.composer.completion.is_some() => {
                move_completion(state, 1)
            }
            FocusTarget::Composer => reduce_composer(state, ComposerAction::HistoryNext),
        },
        NavigationAction::Activate => match state.focus {
            FocusTarget::Sessions => activate_session_and_return_to_chat(state),
            FocusTarget::Composer => reduce_submit(state, state.composer.configured_skills.clone()),
            FocusTarget::Conversation => {
                let Some(block_id) = state
                    .conversation
                    .scrollback
                    .viewport
                    .anchor()
                    .map(|anchor| anchor.segment_id.block_id.clone())
                else {
                    return Reduction::unchanged();
                };
                reduce_chat(state, ChatAction::ToggleFold(block_id))
            }
            FocusTarget::Context => Reduction::unchanged(),
        },
        NavigationAction::OpenOverlay(kind) => {
            state.overlay = Some(Overlay::new(kind, state.focus));
            match kind {
                OverlayKind::Sessions => state.focus = FocusTarget::Sessions,
                OverlayKind::Context => state.focus = FocusTarget::Context,
                OverlayKind::Command | OverlayKind::Help => {}
                OverlayKind::Approval | OverlayKind::Confirmation => {
                    return Reduction::unchanged();
                }
            }
            state.dirty.overlay = true;
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
        NavigationAction::CloseOverlay => Reduction::unchanged(),
        NavigationAction::Escape => Reduction::unchanged(),
        NavigationAction::InterruptOrClear => reduce_interrupt_or_clear(state),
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

    if matches!(
        state.operator_mutation,
        OperatorMutationState::Submitting { .. }
    ) || matches!(state.confirmation, Some(Confirmation::OperatorMutation(_)))
    {
        return invalid_action(state);
    }

    if state.approval_correlation.is_some() {
        return begin_abandon_confirmation(state, session_id);
    }

    if !state.can_issue_effects(2) {
        return invalid_action(state);
    }
    if state.session.generation == u64::MAX {
        return invalid_action(state);
    }

    let cancelled_scope = prepare_session_switch(state, session_id.clone());
    if cancelled_scope == state.effect_scope() {
        return invalid_action(state);
    }
    let cancel = state.issue_effect(EffectKind::CancelScope { cancelled_scope });
    let load = state.issue_effect(EffectKind::LoadSession { session_id });
    Reduction::changed(vec![cancel, load])
}

fn prepare_session_switch(state: &mut AppState, session_id: String) -> EffectScope {
    let cancelled_scope = state.effect_scope();
    state.session.generation = state
        .session
        .generation
        .checked_add(1)
        .expect("callers check effect identity and generation capacity");
    state.session.selected_session_id = Some(session_id.clone());
    if let Some(index) = state
        .session
        .summaries
        .iter()
        .position(|summary| summary.session_id == session_id)
    {
        state.session.highlighted_index = Some(index);
    }
    state.session.loading = SessionLoading::LoadingSelected;
    state.session.watch_mode = state.session.requested_watch_mode;
    state.session.recovery_attempt = 0;
    state.session.recovery = RecoveryState::Watching;
    state.session.active_effects.clear();
    state.composer.submission = SubmissionState::Idle;
    state.composer.interrupt_pending = false;
    state.composer.interrupt_effect_id = None;
    let conversation_width = state.conversation.scrollback.layout.width;
    let conversation_height = state.conversation.scrollback.viewport.height;
    state.conversation = ConversationState::default();
    if conversation_width > 0 || conversation_height > 0 {
        state
            .conversation
            .scrollback
            .resize(conversation_width, conversation_height);
    }
    state.approval = None;
    if state.pending_interaction.take().is_some() || state.interaction_resolution.is_some() {
        state.composer.buffer.clear();
        state.composer.cursor = 0;
    }
    state.interaction_load = None;
    state.interaction_resolution = None;
    state.skill_review = None;
    clear_skill_pagination(state);
    state.skills_view = WorkViewState::default();
    state.confirmation = None;
    state.approval_correlation = None;
    state.context.task = None;
    state.context.execution_todo = None;
    state.context.tool = None;
    state.context.approval = None;
    state.context.error = None;
    state.context.scroll_offset = 0;
    if matches!(
        state.overlay.map(|overlay| overlay.kind),
        Some(OverlayKind::Approval | OverlayKind::Confirmation)
    ) {
        state.overlay = None;
    }
    state.dirty = DirtyRegions::ALL;
    cancelled_scope
}

fn reduce_create_session(state: &mut AppState) -> Reduction {
    if state.session.creation != SessionCreationState::Idle {
        return invalid_action(state);
    }
    if state.approval_correlation.is_some()
        || state.composer.submission != SubmissionState::Idle
        || !matches!(state.operator_mutation, OperatorMutationState::Idle)
    {
        state.confirmation = Some(Confirmation::AbandonAndCreateSession);
        state.overlay = Some(Overlay::new(OverlayKind::Confirmation, state.focus));
        state.dirty.overlay = true;
        state.dirty.status_bar = true;
        return Reduction::changed(Vec::new());
    }
    if !state.can_issue_effects(1) {
        return invalid_action(state);
    }
    let effect = state.issue_root_effect(EffectKind::CreateSession);
    state.session.creation = SessionCreationState::Creating { pending: None };
    state.dirty.sessions = true;
    state.dirty.status_bar = true;
    Reduction::changed(vec![effect])
}

fn reduce_manual_reconnect(state: &mut AppState) -> Reduction {
    if state.session.recovery != RecoveryState::Exhausted {
        return invalid_action(state);
    }
    let Some(session_id) = state.session.selected_session_id.clone() else {
        return invalid_action(state);
    };
    start_reconnect(state, session_id, 1)
}

fn close_overlay(state: &mut AppState) -> Reduction {
    let Some(overlay) = state.overlay.take() else {
        return Reduction::unchanged();
    };
    state.focus = overlay.return_focus;
    state.dirty.overlay = true;
    state.dirty.status_bar = true;
    Reduction::changed(Vec::new())
}

fn reduce_interrupt_or_clear(state: &mut AppState) -> Reduction {
    match state.composer.submission {
        SubmissionState::Pending { .. } => {
            if state.composer.interrupt_pending || !state.can_issue_effects(1) {
                return Reduction::unchanged();
            }
            let Some(session_id) = state.session.selected_session_id.clone() else {
                return invalid_action(state);
            };
            let effect = state.issue_effect(EffectKind::InterruptSession { session_id });
            state.composer.interrupt_pending = true;
            state.composer.interrupt_effect_id = Some(effect.id);
            state.dirty.status_bar = true;
            Reduction::changed(vec![effect])
        }
        SubmissionState::Idle if !state.composer.buffer.is_empty() => clear_composer(state),
        SubmissionState::Idle => {
            state.notifications.push(AppNotice {
                code: AppNoticeCode::UseCtrlQToQuit,
            });
            state.dirty.status_bar = true;
            Reduction::changed(Vec::new())
        }
    }
}

fn clear_interrupt_posture(state: &mut AppState) {
    if let Some(interrupt_id) = state.composer.interrupt_effect_id.take() {
        state.retire_effect(interrupt_id);
    }
    state.composer.interrupt_pending = false;
}

fn clear_composer(state: &mut AppState) -> Reduction {
    if state.composer.buffer.is_empty()
        && state.composer.cursor == 0
        && state.composer.completion.is_none()
        && state.composer.history.position.is_none()
    {
        return Reduction::unchanged();
    }
    state.composer.buffer.clear();
    state.composer.cursor = 0;
    state.composer.completion = None;
    reset_history_navigation(state);
    mark_composer_changed(state)
}

fn mark_composer_changed(state: &mut AppState) -> Reduction {
    state.dirty.composer = true;
    Reduction::changed(Vec::new())
}

fn reduce_composer_insert(state: &mut AppState, text: &str) -> Reduction {
    if text.is_empty() {
        return Reduction::unchanged();
    }
    let truncated = insert_bounded(&mut state.composer.buffer, &mut state.composer.cursor, text);
    if truncated {
        state.notifications.push(AppNotice {
            code: AppNoticeCode::ComposerInputTruncated,
        });
        state.dirty.status_bar = true;
    }
    reset_history_navigation(state);
    refresh_completion(state);
    state.dirty.composer = true;
    Reduction::changed(Vec::new())
}

fn record_history(history: &mut ComposerHistory, text: &str) {
    if text.trim().is_empty() || history.entries.back().map(String::as_str) == Some(text) {
        return;
    }
    if history.entries.len() == COMPOSER_HISTORY_CAPACITY {
        history.entries.pop_front();
    }
    history.entries.push_back(text.to_owned());
    history.position = None;
    history.saved_draft = None;
}

fn reset_history_navigation(state: &mut AppState) {
    state.composer.history.position = None;
    state.composer.history.saved_draft = None;
}

fn browse_history(state: &mut AppState, direction: i32) -> Reduction {
    if state.composer.history.entries.is_empty() {
        return Reduction::unchanged();
    }
    let last = state.composer.history.entries.len() - 1;
    let target = match (state.composer.history.position, direction) {
        (None, value) if value < 0 => {
            state.composer.history.saved_draft = Some(state.composer.buffer.clone());
            Some(last)
        }
        (Some(position), value) if value < 0 => Some(position.saturating_sub(1)),
        (Some(position), _) if position < last => Some(position + 1),
        (Some(_), _) => None,
        (None, _) => return Reduction::unchanged(),
    };
    let next = target.map_or_else(
        || {
            state
                .composer
                .history
                .saved_draft
                .take()
                .unwrap_or_default()
        },
        |position| state.composer.history.entries[position].clone(),
    );
    if state.composer.history.position == target && state.composer.buffer == next {
        return Reduction::unchanged();
    }
    state.composer.history.position = target;
    state.composer.buffer = next;
    state.composer.cursor = state.composer.buffer.len();
    refresh_completion(state);
    mark_composer_changed(state)
}

fn refresh_completion(state: &mut AppState) {
    if state.composer.cursor != state.composer.buffer.len()
        || !state.composer.buffer.starts_with('/')
        || state.composer.buffer.chars().any(char::is_whitespace)
    {
        state.composer.completion = None;
        return;
    }
    let candidates = crate::input::ActionRegistry
        .slash_candidates(&state.composer.buffer)
        .into_iter()
        .map(|(command, _)| command)
        .collect::<Vec<_>>();
    state.composer.completion = (!candidates.is_empty()).then_some(CompletionState {
        candidates,
        selected: 0,
    });
}

fn move_completion(state: &mut AppState, direction: i32) -> Reduction {
    let Some(completion) = state.composer.completion.as_mut() else {
        return Reduction::unchanged();
    };
    let before = completion.selected;
    if direction < 0 {
        completion.selected = completion.selected.saturating_sub(1);
    } else {
        completion.selected = completion
            .selected
            .saturating_add(1)
            .min(completion.candidates.len().saturating_sub(1));
    }
    if completion.selected == before {
        Reduction::unchanged()
    } else {
        mark_composer_changed(state)
    }
}

fn accept_completion(state: &mut AppState) -> Reduction {
    let Some(command) = state
        .composer
        .completion
        .as_ref()
        .and_then(|completion| completion.candidates.get(completion.selected))
        .copied()
    else {
        return Reduction::unchanged();
    };
    let Some((_, slash)) = crate::input::ActionRegistry
        .slash_candidates("/")
        .into_iter()
        .find(|(candidate, _)| *candidate == command)
    else {
        return Reduction::unchanged();
    };
    state.composer.buffer = slash.to_owned();
    state.composer.cursor = slash.len();
    state.composer.completion = None;
    reset_history_navigation(state);
    mark_composer_changed(state)
}

fn matching_local_slash(buffer: &str) -> Option<LocalSlashCommand> {
    crate::input::ActionRegistry
        .slash_candidates(buffer)
        .into_iter()
        .find_map(|(command, slash)| (slash == buffer).then_some(command))
}

fn execute_local_slash(state: &mut AppState, command: LocalSlashCommand) -> Reduction {
    clear_composer(state);
    match command {
        LocalSlashCommand::NewSession => reduce_create_session(state),
        LocalSlashCommand::Reconnect => reduce_manual_reconnect(state),
        LocalSlashCommand::Help => {
            reduce_navigation(state, NavigationAction::OpenOverlay(OverlayKind::Help))
        }
        LocalSlashCommand::Sessions => {
            reduce_navigation(state, NavigationAction::OpenOverlay(OverlayKind::Sessions))
        }
        LocalSlashCommand::Context => {
            reduce_navigation(state, NavigationAction::OpenOverlay(OverlayKind::Context))
        }
        LocalSlashCommand::Clear => Reduction::changed(Vec::new()),
        LocalSlashCommand::Status => {
            reduce_operator(state, OperatorAction::Open(WorkViewKind::Status))
        }
        LocalSlashCommand::Tasks => {
            reduce_operator(state, OperatorAction::Open(WorkViewKind::Tasks))
        }
        LocalSlashCommand::Skills => {
            reduce_operator(state, OperatorAction::Open(WorkViewKind::Skills))
        }
        LocalSlashCommand::Mcp => reduce_operator(state, OperatorAction::Open(WorkViewKind::Mcp)),
        LocalSlashCommand::Channels => {
            reduce_operator(state, OperatorAction::Open(WorkViewKind::Channels))
        }
        LocalSlashCommand::Diagnostics => {
            reduce_operator(state, OperatorAction::Open(WorkViewKind::Diagnostics))
        }
    }
}

fn reduce_operator(state: &mut AppState, action: OperatorAction) -> Reduction {
    match action {
        OperatorAction::Open(WorkViewKind::Diagnostics) => {
            if operator_navigation_blocked(state) || !state.can_issue_effects(1) {
                return invalid_action(state);
            }
            state.route = Route::WorkView(WorkViewKind::Diagnostics);
            state.diagnostics_view.selected = 0;
            state.diagnostics_view.detail_open = false;
            let effect = state.issue_effect(EffectKind::FetchDiagnostics {
                session_id: state.session.selected_session_id.clone(),
                goal_id: None,
                channel_adapter_id: None,
                limit: 24,
            });
            state.diagnostics_view.data = LoadState::Loading {
                effect_id: effect.id,
            };
            state.dirty = DirtyRegions::ALL;
            Reduction::changed(vec![effect])
        }
        OperatorAction::Open(WorkViewKind::Status) => {
            if operator_navigation_blocked(state) {
                return Reduction::unchanged();
            }
            if !state.can_issue_effects(2) {
                return invalid_action(state);
            }
            if state.overlay.map(|overlay| overlay.kind) == Some(OverlayKind::Command) {
                state.overlay = None;
            }
            state.route = Route::WorkView(WorkViewKind::Status);
            let control_plane = state.issue_effect(EffectKind::FetchStatusSnapshot);
            let skill_catalog = state.issue_effect(EffectKind::FetchStatusSkillCatalog);
            state.status_view.control_plane = LoadState::Loading {
                effect_id: control_plane.id,
            };
            state.status_view.skill_catalog = LoadState::Loading {
                effect_id: skill_catalog.id,
            };
            state.dirty = DirtyRegions::ALL;
            Reduction::changed(vec![control_plane, skill_catalog])
        }
        OperatorAction::Open(WorkViewKind::Tasks) => {
            if operator_navigation_blocked(state) {
                return Reduction::unchanged();
            }
            if !state.can_issue_effects(1) {
                return invalid_action(state);
            }
            if state.overlay.map(|overlay| overlay.kind) == Some(OverlayKind::Command) {
                state.overlay = None;
            }
            state.route = Route::WorkView(WorkViewKind::Tasks);
            let effect = state.issue_effect(EffectKind::FetchTasks);
            state.tasks_view.data = LoadState::Loading {
                effect_id: effect.id,
            };
            state.tasks_view.detail_open = false;
            state.dirty = DirtyRegions::ALL;
            Reduction::changed(vec![effect])
        }
        OperatorAction::Open(WorkViewKind::Skills) => {
            if operator_navigation_blocked(state) || !state.can_issue_effects(1) {
                return invalid_action(state);
            }
            state.route = Route::WorkView(WorkViewKind::Skills);
            state.skills_view.selected = 0;
            state.skills_view.detail_open = false;
            let effect = fetch_first_skill_page(state, false);
            state.dirty = DirtyRegions::ALL;
            Reduction::changed(vec![effect])
        }
        OperatorAction::Open(WorkViewKind::Mcp) => {
            if operator_navigation_blocked(state) || !state.can_issue_effects(1) {
                return invalid_action(state);
            }
            state.route = Route::WorkView(WorkViewKind::Mcp);
            state.mcp_view.selected = 0;
            state.mcp_view.detail_open = false;
            let effect = state.issue_effect(EffectKind::FetchMcp);
            state.mcp_view.data = LoadState::Loading {
                effect_id: effect.id,
            };
            state.dirty = DirtyRegions::ALL;
            Reduction::changed(vec![effect])
        }
        OperatorAction::Open(WorkViewKind::Channels) => {
            if operator_navigation_blocked(state) || !state.can_issue_effects(1) {
                return invalid_action(state);
            }
            state.route = Route::WorkView(WorkViewKind::Channels);
            state.channels_view.selected = 0;
            state.channels_view.detail_open = false;
            state.channel_filter_mode = false;
            let effect = state.issue_effect(EffectKind::FetchChannels {
                filter: state.channel_filter.clone(),
            });
            state.channels_view.data = LoadState::Loading {
                effect_id: effect.id,
            };
            state.dirty = DirtyRegions::ALL;
            Reduction::changed(vec![effect])
        }
        OperatorAction::ReturnToChat => {
            if operator_navigation_blocked(state) {
                return invalid_action(state);
            }
            if state.route == Route::Chat {
                return Reduction::unchanged();
            }
            state.route = Route::Chat;
            state.dirty = DirtyRegions::ALL;
            Reduction::changed(Vec::new())
        }
        OperatorAction::Refresh if state.route == Route::WorkView(WorkViewKind::Status) => {
            let needed = usize::from(!matches!(
                state.status_view.control_plane,
                LoadState::Loading { .. }
            )) + usize::from(!matches!(
                state.status_view.skill_catalog,
                LoadState::Loading { .. }
            ));
            if needed == 0 {
                return Reduction::unchanged();
            }
            if !state.can_issue_effects(needed as u64) {
                return invalid_action(state);
            }
            let mut effects = Vec::with_capacity(needed);
            if !matches!(state.status_view.control_plane, LoadState::Loading { .. }) {
                let effect = state.issue_effect(EffectKind::FetchStatusSnapshot);
                state.status_view.control_plane = LoadState::Loading {
                    effect_id: effect.id,
                };
                effects.push(effect);
            }
            if !matches!(state.status_view.skill_catalog, LoadState::Loading { .. }) {
                let effect = state.issue_effect(EffectKind::FetchStatusSkillCatalog);
                state.status_view.skill_catalog = LoadState::Loading {
                    effect_id: effect.id,
                };
                effects.push(effect);
            }
            state.dirty.work_view = true;
            Reduction::changed(effects)
        }
        OperatorAction::Refresh if state.route == Route::WorkView(WorkViewKind::Tasks) => {
            issue_tasks_fetch(state)
        }
        OperatorAction::Refresh if state.route == Route::WorkView(WorkViewKind::Skills) => {
            issue_skills_fetch(state, true)
        }
        OperatorAction::Refresh if state.route == Route::WorkView(WorkViewKind::Mcp) => {
            issue_mcp_fetch(state)
        }
        OperatorAction::Refresh if state.route == Route::WorkView(WorkViewKind::Channels) => {
            issue_channels_fetch(state)
        }
        OperatorAction::Refresh if state.route == Route::WorkView(WorkViewKind::Diagnostics) => {
            issue_diagnostics_fetch(state)
        }
        OperatorAction::MovePrevious if state.route == Route::WorkView(WorkViewKind::Tasks) => {
            move_task_selection(state, -1)
        }
        OperatorAction::MoveNext if state.route == Route::WorkView(WorkViewKind::Tasks) => {
            move_task_selection(state, 1)
        }
        OperatorAction::Activate if state.route == Route::WorkView(WorkViewKind::Tasks) => {
            activate_task(state)
        }
        OperatorAction::MovePrevious if state.route == Route::WorkView(WorkViewKind::Skills) => {
            move_skill_selection(state, -1)
        }
        OperatorAction::MoveNext if state.route == Route::WorkView(WorkViewKind::Skills) => {
            move_skill_selection(state, 1)
        }
        OperatorAction::Activate if state.route == Route::WorkView(WorkViewKind::Skills) => {
            activate_skill(state)
        }
        OperatorAction::MovePrevious if state.route == Route::WorkView(WorkViewKind::Mcp) => {
            move_mcp_selection(state, -1)
        }
        OperatorAction::MoveNext if state.route == Route::WorkView(WorkViewKind::Mcp) => {
            move_mcp_selection(state, 1)
        }
        OperatorAction::Activate if state.route == Route::WorkView(WorkViewKind::Mcp) => {
            activate_mcp(state)
        }
        OperatorAction::MovePrevious if state.route == Route::WorkView(WorkViewKind::Channels) => {
            move_channels_selection(state, -1)
        }
        OperatorAction::MoveNext if state.route == Route::WorkView(WorkViewKind::Channels) => {
            move_channels_selection(state, 1)
        }
        OperatorAction::Activate if state.route == Route::WorkView(WorkViewKind::Channels) => {
            activate_channels(state)
        }
        OperatorAction::MovePrevious
            if state.route == Route::WorkView(WorkViewKind::Diagnostics) =>
        {
            move_diagnostics_selection(state, -1)
        }
        OperatorAction::MoveNext if state.route == Route::WorkView(WorkViewKind::Diagnostics) => {
            move_diagnostics_selection(state, 1)
        }
        OperatorAction::Activate if state.route == Route::WorkView(WorkViewKind::Diagnostics) => {
            toggle_diagnostics_detail(state)
        }
        OperatorAction::SetFilter(filter)
            if state.route == Route::WorkView(WorkViewKind::Channels) =>
        {
            let safe = zen_agent_presentation::redact_operator_text(&filter).0;
            let safe = safe
                .chars()
                .filter(|value| !value.is_control())
                .take(64)
                .collect::<String>();
            if safe == state.channel_filter {
                return Reduction::unchanged();
            }
            state.channel_filter = safe;
            state.channels_view.selected = 0;
            state.channels_view.detail_open = false;
            state.dirty.work_view = true;
            Reduction::changed(Vec::new())
        }
        OperatorAction::Escape
            if state.route == Route::WorkView(WorkViewKind::Tasks)
                && state.tasks_view.detail_open =>
        {
            state.tasks_view.detail_open = false;
            state.dirty.work_view = true;
            Reduction::changed(Vec::new())
        }
        OperatorAction::Escape
            if state.route == Route::WorkView(WorkViewKind::Skills)
                && state.skills_view.detail_open =>
        {
            state.skills_view.detail_open = false;
            state.dirty.work_view = true;
            Reduction::changed(Vec::new())
        }
        OperatorAction::Escape
            if state.route == Route::WorkView(WorkViewKind::Mcp) && state.mcp_view.detail_open =>
        {
            state.mcp_view.detail_open = false;
            state.dirty.work_view = true;
            Reduction::changed(Vec::new())
        }
        OperatorAction::Escape
            if state.route == Route::WorkView(WorkViewKind::Channels)
                && state.channels_view.detail_open =>
        {
            state.channels_view.detail_open = false;
            state.dirty.work_view = true;
            Reduction::changed(Vec::new())
        }
        OperatorAction::Escape
            if state.route == Route::WorkView(WorkViewKind::Diagnostics)
                && state.diagnostics_view.detail_open =>
        {
            state.diagnostics_view.detail_open = false;
            state.dirty.work_view = true;
            Reduction::changed(Vec::new())
        }
        OperatorAction::Escape => reduce_operator(state, OperatorAction::ReturnToChat),
        OperatorAction::RequestMutation(intent) => request_operator_mutation(state, intent),
        OperatorAction::RetryMutation => retry_operator_mutation(state),
        OperatorAction::CancelMutation => cancel_failed_operator_mutation(state),
        OperatorAction::Refresh
        | OperatorAction::MovePrevious
        | OperatorAction::MoveNext
        | OperatorAction::Activate
        | OperatorAction::SetFilter(_) => Reduction::unchanged(),
    }
}

fn operator_navigation_blocked(state: &AppState) -> bool {
    state.approval.is_some()
        || state.confirmation.is_some()
        || matches!(
            state.operator_mutation,
            OperatorMutationState::Submitting { .. }
        )
}

fn issue_tasks_fetch(state: &mut AppState) -> Reduction {
    if matches!(state.tasks_view.data, LoadState::Loading { .. }) {
        return Reduction::unchanged();
    }
    if !state.can_issue_effects(1) {
        return invalid_action(state);
    }
    let effect = state.issue_effect(EffectKind::FetchTasks);
    state.tasks_view.data = LoadState::Loading {
        effect_id: effect.id,
    };
    state.dirty.work_view = true;
    Reduction::changed(vec![effect])
}

fn issue_skills_fetch(state: &mut AppState, refresh_catalog: bool) -> Reduction {
    if matches!(state.skills_view.data, LoadState::Loading { .. })
        && state.pending_skill_page.is_none()
    {
        return Reduction::unchanged();
    }
    if !state.can_issue_effects(1) {
        return invalid_action(state);
    }
    Reduction::changed(vec![fetch_first_skill_page(state, refresh_catalog)])
}

fn clear_skill_pagination(state: &mut AppState) {
    state.skill_page_history.clear();
    state.skill_current_page_token = None;
    state.pending_skill_page = None;
    state.skill_detail_scroll = 0;
}

fn fetch_first_skill_page(state: &mut AppState, refresh_catalog: bool) -> Effect {
    if let LoadState::Loading { effect_id } = state.skills_view.data {
        state.retire_effect(effect_id);
    }
    clear_skill_pagination(state);
    let effect = state.issue_effect(EffectKind::FetchSkills { refresh_catalog });
    state.skills_view.data = LoadState::Loading {
        effect_id: effect.id,
    };
    state.dirty.work_view = true;
    effect
}

fn fetch_skill_page(state: &mut AppState, navigation: SkillPageNavigation) -> Reduction {
    let kind = match &navigation {
        SkillPageNavigation::Forward(page_token)
        | SkillPageNavigation::Backward(Some(page_token)) => EffectKind::FetchSkillUsagePage {
            page_token: page_token.clone(),
        },
        SkillPageNavigation::Backward(None) => EffectKind::FetchSkills {
            refresh_catalog: false,
        },
    };
    let effect = state.issue_effect(kind);
    let previous_data = std::mem::replace(
        &mut state.skills_view.data,
        LoadState::Loading {
            effect_id: effect.id,
        },
    );
    state.pending_skill_page = Some(PendingSkillPage {
        navigation,
        previous_data,
    });
    state.dirty.work_view = true;
    Reduction::changed(vec![effect])
}

fn skill_data(state: &AppState) -> Option<&SkillsViewData> {
    match &state.skills_view.data {
        LoadState::Ready(data) => Some(data),
        LoadState::Degraded { last_good, .. } => Some(last_good),
        _ => None,
    }
}

fn clamp_skills_selection(state: &mut AppState) {
    let len = skill_data(state).map_or(0, |data| data.rows.len());
    if len == 0 {
        state.skills_view.selected = 0;
        state.skills_view.detail_open = false;
    } else if state.skills_view.selected >= len {
        state.skills_view.selected = len - 1;
    }
}

fn move_skill_selection(state: &mut AppState, delta: i32) -> Reduction {
    let len = skill_data(state).map_or(0, |data| data.rows.len());
    if len == 0 {
        return Reduction::unchanged();
    }
    let next = if delta < 0 {
        state
            .skills_view
            .selected
            .saturating_sub(delta.unsigned_abs() as usize)
    } else {
        state
            .skills_view
            .selected
            .saturating_add(delta as usize)
            .min(len - 1)
    };
    if next == state.skills_view.selected {
        return Reduction::unchanged();
    }
    state.skills_view.selected = next;
    state.skills_view.detail_open = false;
    state.skill_detail_scroll = 0;
    state.dirty.work_view = true;
    Reduction::changed(vec![])
}

fn scroll_skill_details(state: &mut AppState, down: bool) -> Reduction {
    let max = skill_data(state).map_or(0, |data| {
        crate::views::skills::detail_scroll_limit(data, state)
    });
    let offset = state.skill_detail_scroll.min(max);
    let next = if down {
        offset.saturating_add(1).min(max)
    } else {
        offset.saturating_sub(1)
    };
    if next == state.skill_detail_scroll {
        return Reduction::unchanged();
    }
    state.skill_detail_scroll = next;
    state.dirty.work_view = true;
    Reduction::changed(vec![])
}

fn activate_skill(state: &mut AppState) -> Reduction {
    let pending = skill_data(state)
        .and_then(|data| data.rows.get(state.skills_view.selected))
        .and_then(|row| row.intents.first())
        .cloned();
    if skill_data(state)
        .and_then(|data| data.usage.as_ref())
        .is_some_and(|usage| usage.daily_use_ui_enabled)
    {
        if let Some(pending) = pending.as_ref() {
            match &pending.intent {
                OperatorMutation::Skill(SkillMutationIntent::Attach { skill_name, .. }) => {
                    return reduce_skill_review(
                        state,
                        SkillReviewAction::Prepare(skill_name.clone()),
                    )
                }
                OperatorMutation::Skill(SkillMutationIntent::Detach { .. }) => {
                    if !matches!(state.operator_mutation, OperatorMutationState::Idle) {
                        return Reduction::unchanged();
                    }
                    return submit_operator_mutation(state, pending.clone());
                }
                _ => {}
            }
        }
    }
    if !state.skills_view.detail_open {
        state.skills_view.detail_open = true;
        state.skill_detail_scroll = 0;
        state.dirty.work_view = true;
        return Reduction::changed(vec![]);
    }
    // Compatibility pages expose details only; writes use the daily skill UI.
    Reduction::unchanged()
}

fn issue_mcp_fetch(state: &mut AppState) -> Reduction {
    if matches!(state.mcp_view.data, LoadState::Loading { .. }) {
        return Reduction::unchanged();
    }
    if !state.can_issue_effects(1) {
        return invalid_action(state);
    }
    let effect = state.issue_effect(EffectKind::FetchMcp);
    state.mcp_view.data = LoadState::Loading {
        effect_id: effect.id,
    };
    state.dirty.work_view = true;
    Reduction::changed(vec![effect])
}

fn mcp_data(state: &AppState) -> Option<&McpViewData> {
    match &state.mcp_view.data {
        LoadState::Ready(data) => Some(data),
        LoadState::Degraded { last_good, .. } => Some(last_good),
        _ => None,
    }
}

fn clamp_mcp_selection(state: &mut AppState) {
    let len = mcp_data(state).map_or(0, |data| data.rows.len());
    if len == 0 {
        state.mcp_view.selected = 0;
        state.mcp_view.detail_open = false;
    } else if state.mcp_view.selected >= len {
        state.mcp_view.selected = len - 1;
    }
}

fn move_mcp_selection(state: &mut AppState, delta: i32) -> Reduction {
    let len = mcp_data(state).map_or(0, |data| data.rows.len());
    if len == 0 {
        return Reduction::unchanged();
    }
    let next = if delta < 0 {
        state
            .mcp_view
            .selected
            .saturating_sub(delta.unsigned_abs() as usize)
    } else {
        state
            .mcp_view
            .selected
            .saturating_add(delta as usize)
            .min(len - 1)
    };
    if next == state.mcp_view.selected {
        return Reduction::unchanged();
    }
    state.mcp_view.selected = next;
    state.mcp_view.detail_open = false;
    state.dirty.work_view = true;
    Reduction::changed(vec![])
}

fn activate_mcp(state: &mut AppState) -> Reduction {
    let pending = mcp_data(state)
        .and_then(|data| data.rows.get(state.mcp_view.selected))
        .and_then(|row| row.intents.first())
        .cloned();
    let Some(pending) = pending else {
        return Reduction::unchanged();
    };
    if !state.mcp_view.detail_open {
        state.mcp_view.detail_open = true;
        state.dirty.work_view = true;
        return Reduction::changed(vec![]);
    }
    request_operator_mutation(state, pending.intent)
}

fn issue_channels_fetch(state: &mut AppState) -> Reduction {
    if matches!(state.channels_view.data, LoadState::Loading { .. }) {
        return Reduction::unchanged();
    }
    if !state.can_issue_effects(1) {
        return invalid_action(state);
    }
    let effect = state.issue_effect(EffectKind::FetchChannels {
        filter: state.channel_filter.clone(),
    });
    state.channels_view.data = LoadState::Loading {
        effect_id: effect.id,
    };
    state.dirty.work_view = true;
    Reduction::changed(vec![effect])
}

fn channels_data(state: &AppState) -> Option<&ChannelsViewData> {
    match &state.channels_view.data {
        LoadState::Ready(data) => Some(data),
        LoadState::Degraded { last_good, .. } => Some(last_good),
        _ => None,
    }
}

fn visible_channel_count(state: &AppState) -> usize {
    channels_data(state).map_or(0, |data| {
        crate::views::channels::filtered_rows(data, &state.channel_filter).len()
    })
}

fn clamp_channels_selection(state: &mut AppState) {
    let len = visible_channel_count(state);
    if len == 0 {
        state.channels_view.selected = 0;
        state.channels_view.detail_open = false;
    } else if state.channels_view.selected >= len {
        state.channels_view.selected = len - 1;
    }
}

fn move_channels_selection(state: &mut AppState, delta: i32) -> Reduction {
    let len = visible_channel_count(state);
    if len == 0 {
        return Reduction::unchanged();
    }
    let next = if delta < 0 {
        state
            .channels_view
            .selected
            .saturating_sub(delta.unsigned_abs() as usize)
    } else {
        state
            .channels_view
            .selected
            .saturating_add(delta as usize)
            .min(len - 1)
    };
    if next == state.channels_view.selected {
        return Reduction::unchanged();
    }
    state.channels_view.selected = next;
    state.channels_view.detail_open = false;
    state.dirty.work_view = true;
    Reduction::changed(Vec::new())
}

fn activate_channels(state: &mut AppState) -> Reduction {
    let pending = channels_data(state)
        .and_then(|data| {
            crate::views::channels::filtered_rows(data, &state.channel_filter)
                .get(state.channels_view.selected)
                .copied()
        })
        .and_then(|row| row.intents.first())
        .cloned();
    let Some(pending) = pending else {
        return Reduction::unchanged();
    };
    if !state.channels_view.detail_open {
        state.channels_view.detail_open = true;
        state.dirty.work_view = true;
        return Reduction::changed(Vec::new());
    }
    request_operator_mutation(state, pending.intent)
}

fn request_selected_channel_intent(state: &mut AppState, summary_code: &str) -> Reduction {
    let pending = channels_data(state)
        .and_then(|data| {
            crate::views::channels::filtered_rows(data, &state.channel_filter)
                .get(state.channels_view.selected)
                .copied()
        })
        .and_then(|row| {
            row.intents
                .iter()
                .find(|intent| intent.summary_code == summary_code)
        })
        .cloned();
    pending.map_or_else(Reduction::unchanged, |pending| {
        request_operator_mutation(state, pending.intent)
    })
}

fn issue_diagnostics_fetch(state: &mut AppState) -> Reduction {
    if matches!(state.diagnostics_view.data, LoadState::Loading { .. }) {
        return Reduction::unchanged();
    }
    if !state.can_issue_effects(1) {
        return invalid_action(state);
    }
    let effect = state.issue_effect(EffectKind::FetchDiagnostics {
        session_id: state.session.selected_session_id.clone(),
        goal_id: None,
        channel_adapter_id: None,
        limit: 24,
    });
    state.diagnostics_view.data = LoadState::Loading {
        effect_id: effect.id,
    };
    state.dirty.work_view = true;
    Reduction::changed(vec![effect])
}

fn diagnostics_data(state: &AppState) -> Option<&DiagnosticsViewData> {
    match &state.diagnostics_view.data {
        LoadState::Ready(data) => Some(data),
        LoadState::Degraded { last_good, .. } => Some(last_good),
        _ => None,
    }
}

fn clamp_diagnostics_selection(state: &mut AppState) {
    let len = diagnostics_data(state).map_or(0, |data| data.blocks.len());
    if len == 0 {
        state.diagnostics_view.selected = 0;
        state.diagnostics_view.detail_open = false;
    } else if state.diagnostics_view.selected >= len {
        state.diagnostics_view.selected = len - 1;
    }
}

fn move_diagnostics_selection(state: &mut AppState, delta: i32) -> Reduction {
    let len = diagnostics_data(state).map_or(0, |data| data.blocks.len());
    if len == 0 {
        return Reduction::unchanged();
    }
    let next = if delta < 0 {
        state
            .diagnostics_view
            .selected
            .saturating_sub(delta.unsigned_abs() as usize)
    } else {
        state
            .diagnostics_view
            .selected
            .saturating_add(delta as usize)
            .min(len - 1)
    };
    if next == state.diagnostics_view.selected {
        return Reduction::unchanged();
    }
    state.diagnostics_view.selected = next;
    state.diagnostics_view.detail_open = false;
    state.dirty.work_view = true;
    Reduction::changed(Vec::new())
}

fn toggle_diagnostics_detail(state: &mut AppState) -> Reduction {
    if diagnostics_data(state).is_none_or(|data| data.blocks.is_empty()) {
        return Reduction::unchanged();
    }
    state.diagnostics_view.detail_open = !state.diagnostics_view.detail_open;
    state.dirty.work_view = true;
    Reduction::changed(Vec::new())
}

fn task_data(state: &AppState) -> Option<&Vec<zen_agent_presentation::TaskStatusBlock>> {
    match &state.tasks_view.data {
        LoadState::Ready(tasks) => Some(tasks),
        LoadState::Degraded { last_good, .. } => Some(last_good),
        _ => None,
    }
}

fn clamp_tasks_selection(state: &mut AppState) {
    let len = task_data(state).map_or(0, Vec::len);
    if len == 0 {
        state.tasks_view.selected = 0;
        state.tasks_view.detail_open = false;
    } else if state.tasks_view.selected >= len {
        state.tasks_view.selected = len - 1;
    }
}

fn move_task_selection(state: &mut AppState, delta: i32) -> Reduction {
    let len = task_data(state).map_or(0, Vec::len);
    if len == 0 {
        return Reduction::unchanged();
    }
    let next = if delta < 0 {
        state
            .tasks_view
            .selected
            .saturating_sub(delta.unsigned_abs() as usize)
    } else {
        state
            .tasks_view
            .selected
            .saturating_add(delta as usize)
            .min(len - 1)
    };
    if next == state.tasks_view.selected {
        return Reduction::unchanged();
    }
    state.tasks_view.selected = next;
    state.tasks_view.detail_open = false;
    state.dirty.work_view = true;
    Reduction::changed(Vec::new())
}

fn activate_task(state: &mut AppState) -> Reduction {
    let selected = task_data(state)
        .and_then(|tasks| tasks.get(state.tasks_view.selected))
        .cloned();
    let Some(task) = selected else {
        return Reduction::unchanged();
    };
    if !state.tasks_view.detail_open {
        state.tasks_view.detail_open = true;
        state.dirty.work_view = true;
        return Reduction::changed(Vec::new());
    }
    if !crate::views::tasks::is_cancelable(&task) {
        return invalid_action(state);
    }
    request_operator_mutation(
        state,
        OperatorMutation::Task(TaskMutationIntent::Cancel {
            task_id: task.task_id,
            reason: TaskOperatorReason::Cancel,
        }),
    )
}

fn request_operator_mutation(state: &mut AppState, intent: OperatorMutation) -> Reduction {
    if state.approval.is_some()
        || state.confirmation.is_some()
        || !matches!(state.operator_mutation, OperatorMutationState::Idle)
    {
        return invalid_action(state);
    }
    if matches!(
        &intent,
        OperatorMutation::Task(TaskMutationIntent::Cancel { task_id, .. }) if task_id.trim().is_empty()
    ) {
        return invalid_action(state);
    }
    if !valid_channel_intent(&intent) {
        return invalid_action(state);
    }
    let summary_code = match intent {
        OperatorMutation::Task(_) => "operator.task.cancel",
        OperatorMutation::Skill(_) => "operator.skill.mutation",
        OperatorMutation::Mcp(_) => "operator.mcp.set_enabled",
        OperatorMutation::Channel(_) => "operator.channel.mutation",
    };
    state.confirmation = Some(Confirmation::OperatorMutation(PendingOperatorMutation {
        intent,
        summary_code,
    }));
    state.overlay = Some(Overlay::new(OverlayKind::Confirmation, state.focus));
    state.dirty.overlay = true;
    state.dirty.status_bar = true;
    Reduction::changed(Vec::new())
}

fn valid_channel_intent(intent: &OperatorMutation) -> bool {
    match intent {
        OperatorMutation::Channel(ChannelMutationIntent::Approve {
            adapter_id,
            external_user_id,
            external_thread_id,
            workspace_id,
            ..
        })
        | OperatorMutation::Channel(ChannelMutationIntent::Reject {
            adapter_id,
            external_user_id,
            external_thread_id,
            workspace_id,
        }) => [
            adapter_id.as_str(),
            external_user_id.as_str(),
            external_thread_id.as_str(),
            workspace_id.as_str(),
        ]
        .iter()
        .all(|value| !value.trim().is_empty() && !value.chars().any(char::is_control)),
        OperatorMutation::Channel(ChannelMutationIntent::Reset {
            binding_kind,
            binding_id,
        }) => {
            matches!(binding_kind.as_str(), "identity" | "thread")
                && !binding_id.trim().is_empty()
                && !binding_id.chars().any(char::is_control)
        }
        _ => true,
    }
}

fn retry_operator_mutation(state: &mut AppState) -> Reduction {
    let OperatorMutationState::Failed { pending } = state.operator_mutation.clone() else {
        return Reduction::unchanged();
    };
    submit_operator_mutation(state, pending)
}

fn cancel_failed_operator_mutation(state: &mut AppState) -> Reduction {
    if !matches!(
        state.operator_mutation,
        OperatorMutationState::Failed { .. }
    ) {
        return Reduction::unchanged();
    }
    state.operator_mutation = OperatorMutationState::Idle;
    state.dirty.status_bar = true;
    Reduction::changed(Vec::new())
}

fn submit_operator_mutation(state: &mut AppState, pending: PendingOperatorMutation) -> Reduction {
    if !state.can_issue_effects(1) {
        return invalid_action(state);
    }
    let effect = state.issue_effect(EffectKind::ExecuteOperatorMutation {
        pending: pending.clone(),
    });
    state.operator_mutation = OperatorMutationState::Submitting {
        pending,
        effect_id: effect.id,
    };
    state.confirmation = None;
    state.overlay = None;
    state.dirty.overlay = true;
    state.dirty.status_bar = true;
    Reduction::changed(vec![effect])
}

fn reduce_modal_input(state: &mut AppState, action: &Action) -> Option<Reduction> {
    if state.confirmation.is_some() {
        return match action {
            Action::Confirmation(action) => Some(reduce_confirmation(state, *action)),
            Action::Navigation(NavigationAction::Activate) => {
                Some(reduce_confirmation(state, ConfirmationAction::Confirm))
            }
            Action::Navigation(
                NavigationAction::Escape
                | NavigationAction::CloseOverlay
                | NavigationAction::InterruptOrClear,
            ) => Some(reduce_confirmation(state, ConfirmationAction::Cancel)),
            Action::Terminal(_)
            | Action::Service(_)
            | Action::EffectCompleted(_)
            | Action::Tick(_) => None,
            _ => Some(Reduction::unchanged()),
        };
    }
    if state.approval.is_some() {
        return match action {
            Action::Approval(action) => Some(reduce_approval(state, *action)),
            Action::Navigation(NavigationAction::MovePrevious) => {
                Some(reduce_approval(state, ApprovalAction::MovePrevious))
            }
            Action::Navigation(NavigationAction::MoveNext) => {
                Some(reduce_approval(state, ApprovalAction::MoveNext))
            }
            Action::Composer(ComposerAction::MoveLeft) => {
                Some(reduce_approval(state, ApprovalAction::MoveScopePrevious))
            }
            Action::Composer(ComposerAction::MoveRight) => {
                Some(reduce_approval(state, ApprovalAction::MoveScopeNext))
            }
            Action::Navigation(NavigationAction::Activate) => {
                Some(reduce_approval(state, ApprovalAction::Submit))
            }
            Action::Pointer(PointerAction::PrimaryClick { column, row }) => {
                Some(activate_approval_click(state, *column, *row))
            }
            Action::Navigation(
                NavigationAction::Escape
                | NavigationAction::CloseOverlay
                | NavigationAction::InterruptOrClear,
            ) => Some(reduce_approval(state, ApprovalAction::Cancel)),
            Action::Session(SessionAction::Select(target)) => {
                Some(begin_abandon_confirmation(state, target.clone()))
            }
            Action::Session(SessionAction::Create) => Some(begin_create_confirmation(state)),
            Action::Terminal(_)
            | Action::Service(_)
            | Action::EffectCompleted(_)
            | Action::Tick(_) => None,
            _ => Some(Reduction::unchanged()),
        };
    }
    if matches!(
        state.overlay.map(|overlay| overlay.kind),
        Some(OverlayKind::Command | OverlayKind::Help)
    ) {
        return match action {
            Action::Operator(OperatorAction::Open(_)) => None,
            Action::Navigation(NavigationAction::Escape | NavigationAction::CloseOverlay) => {
                Some(close_overlay(state))
            }
            Action::Terminal(_)
            | Action::Service(_)
            | Action::EffectCompleted(_)
            | Action::Tick(_) => None,
            _ => Some(Reduction::unchanged()),
        };
    }
    None
}

fn install_pending_approval(
    state: &mut AppState,
    session_id: String,
    request_id: String,
    block: ApprovalBlock,
    legal_scopes: Vec<zen_agent_client::ApprovalScopeSnapshot>,
    reusable_approval_allowed: bool,
) {
    state.skill_review = None;
    state.dirty.work_view = true;
    state.approval_correlation = Some(ApprovalCorrelation {
        request_id,
        session_id,
    });
    state.context.approval = Some(block.clone());
    state.dirty.context = true;
    let selected = if approval_block_is_informed(&block) {
        ApprovalChoice::Approve
    } else {
        ApprovalChoice::Deny
    };
    let legal_scopes = normalized_approval_scopes(legal_scopes, reusable_approval_allowed);
    let selected_scope = if legal_scopes.contains(&zen_agent_client::ApprovalScopeSnapshot::Session)
        && block
            .fields
            .iter()
            .any(|field| field.key == "requested_scope" && field.value == "session")
    {
        zen_agent_client::ApprovalScopeSnapshot::Session
    } else {
        zen_agent_client::ApprovalScopeSnapshot::Once
    };
    let selected = if selected_scope == zen_agent_client::ApprovalScopeSnapshot::Session
        && session_program_envelope_is_informed(&block)
    {
        ApprovalChoice::Approve
    } else {
        selected
    };
    state.approval = Some(ApprovalUiState {
        block,
        selected,
        legal_scopes,
        selected_scope,
        posture: ApprovalPosture::AwaitingDecision,
    });
    state.confirmation = None;
    state.overlay = Some(Overlay::new(OverlayKind::Approval, state.focus));
    state.dirty.overlay = true;
    state.dirty.context = true;
    state.dirty.status_bar = true;
}

fn upgrade_pending_approval_block(state: &mut AppState, block: ApprovalBlock) {
    let Some(ui) = state.approval.as_mut() else {
        return;
    };
    if ui.posture != ApprovalPosture::AwaitingDecision || !approval_block_is_informed(&block) {
        return;
    }
    if approval_block_is_informed(&ui.block) {
        return;
    }
    ui.block = block.clone();
    ui.selected = ApprovalChoice::Approve;
    state.context.approval = Some(block);
    state.dirty.overlay = true;
    state.dirty.context = true;
    state.dirty.status_bar = true;
}

fn normalized_approval_scopes(
    scopes: Vec<zen_agent_client::ApprovalScopeSnapshot>,
    reusable_approval_allowed: bool,
) -> Vec<zen_agent_client::ApprovalScopeSnapshot> {
    let mut normalized = vec![zen_agent_client::ApprovalScopeSnapshot::Once];
    if !reusable_approval_allowed {
        return normalized;
    }
    for scope in scopes {
        if matches!(
            scope,
            zen_agent_client::ApprovalScopeSnapshot::Session
                | zen_agent_client::ApprovalScopeSnapshot::ExactRule
        ) && !normalized.contains(&scope)
        {
            normalized.push(scope);
        }
    }
    normalized
}

fn clear_resolved_approval(state: &mut AppState, request_id: &str) {
    if state
        .approval_correlation
        .as_ref()
        .is_none_or(|correlation| correlation.request_id != request_id)
    {
        return;
    }
    state.approval = None;
    state.skill_review = None;
    state.confirmation = None;
    state.approval_correlation = None;
    state.context.approval = None;
    if matches!(
        state.overlay.map(|overlay| overlay.kind),
        Some(OverlayKind::Approval | OverlayKind::Confirmation)
    ) {
        state.overlay = None;
    }
    state.dirty.overlay = true;
    state.dirty.context = true;
    state.dirty.status_bar = true;
}

fn reduce_approval(state: &mut AppState, action: ApprovalAction) -> Reduction {
    if action == ApprovalAction::Open {
        if state.approval.is_some() {
            return Reduction::unchanged();
        }
        let (Some(_), Some(block)) = (
            state.approval_correlation.as_ref(),
            state.context.approval.clone(),
        ) else {
            return Reduction::unchanged();
        };
        let selected = if approval_block_is_informed(&block) {
            ApprovalChoice::Approve
        } else {
            ApprovalChoice::Deny
        };
        state.approval = Some(ApprovalUiState::once_only(block, selected));
        state.overlay = Some(Overlay::new(OverlayKind::Approval, state.focus));
        state.dirty.overlay = true;
        return Reduction::changed(Vec::new());
    }
    let can_approve = crate::widgets::approval_can_approve(state);
    let Some(ui) = state.approval.as_mut() else {
        return Reduction::unchanged();
    };
    match action {
        ApprovalAction::Open => unreachable!("handled above"),
        ApprovalAction::MovePrevious if ui.posture == ApprovalPosture::AwaitingDecision => {
            ui.selected = match ui.selected {
                ApprovalChoice::Approve => ApprovalChoice::Approve,
                ApprovalChoice::Deny if can_approve => ApprovalChoice::Approve,
                ApprovalChoice::Deny => ApprovalChoice::Deny,
                ApprovalChoice::Cancel => ApprovalChoice::Deny,
            };
            state.dirty.overlay = true;
            Reduction::changed(Vec::new())
        }
        ApprovalAction::MoveNext if ui.posture == ApprovalPosture::AwaitingDecision => {
            ui.selected = match ui.selected {
                ApprovalChoice::Approve => ApprovalChoice::Deny,
                ApprovalChoice::Deny | ApprovalChoice::Cancel => ApprovalChoice::Cancel,
            };
            state.dirty.overlay = true;
            Reduction::changed(Vec::new())
        }
        ApprovalAction::MoveScopePrevious if ui.posture == ApprovalPosture::AwaitingDecision => {
            let selected = ui
                .legal_scopes
                .iter()
                .position(|scope| *scope == ui.selected_scope)
                .unwrap_or(0);
            ui.selected_scope = ui.legal_scopes[selected.saturating_sub(1)];
            state.dirty.overlay = true;
            Reduction::changed(Vec::new())
        }
        ApprovalAction::MoveScopeNext if ui.posture == ApprovalPosture::AwaitingDecision => {
            let selected = ui
                .legal_scopes
                .iter()
                .position(|scope| *scope == ui.selected_scope)
                .unwrap_or(0);
            let next = (selected + 1).min(ui.legal_scopes.len().saturating_sub(1));
            ui.selected_scope = ui.legal_scopes[next];
            state.dirty.overlay = true;
            Reduction::changed(Vec::new())
        }
        ApprovalAction::Submit if ui.posture == ApprovalPosture::AwaitingDecision => {
            match ui.selected {
                ApprovalChoice::Approve if can_approve => {
                    submit_approval_decision(state, ApprovalDecision::Approve)
                }
                ApprovalChoice::Approve => Reduction::unchanged(),
                ApprovalChoice::Deny => submit_approval_decision(state, ApprovalDecision::Deny),
                ApprovalChoice::Cancel => close_approval_locally(state),
            }
        }
        ApprovalAction::Retry => {
            let ApprovalPosture::Failed { decision } = ui.posture else {
                return Reduction::unchanged();
            };
            if decision == ApprovalDecision::Approve && !can_approve {
                return Reduction::unchanged();
            }
            submit_approval_decision(state, decision)
        }
        ApprovalAction::Cancel => close_approval_locally(state),
        ApprovalAction::MovePrevious
        | ApprovalAction::MoveNext
        | ApprovalAction::MoveScopePrevious
        | ApprovalAction::MoveScopeNext
        | ApprovalAction::Submit => Reduction::unchanged(),
    }
}

fn submit_approval_decision(state: &mut AppState, decision: ApprovalDecision) -> Reduction {
    let Some(correlation) = state.approval_correlation.clone() else {
        return Reduction::unchanged();
    };
    if !state.can_issue_effects(1) {
        return invalid_action(state);
    }
    let approval_scope = state
        .approval
        .as_ref()
        .map(|ui| ui.selected_scope)
        .filter(|_| decision == ApprovalDecision::Approve)
        .unwrap_or(zen_agent_client::ApprovalScopeSnapshot::Once);
    let effect = state.issue_effect(EffectKind::RespondApproval {
        session_id: correlation.session_id,
        approval_request_id: correlation.request_id,
        decision,
        approval_scope,
    });
    let Some(ui) = state.approval.as_mut() else {
        state.retire_effect(effect.id);
        return Reduction::unchanged();
    };
    ui.posture = ApprovalPosture::Submitting {
        effect_id: effect.id,
        decision,
    };
    state.dirty.overlay = true;
    state.dirty.status_bar = true;
    Reduction::changed(vec![effect])
}

fn close_approval_locally(state: &mut AppState) -> Reduction {
    state.approval = None;
    state.skill_review = None;
    if state.overlay.map(|overlay| overlay.kind) == Some(OverlayKind::Approval) {
        state.overlay = None;
    }
    state.dirty.overlay = true;
    state.dirty.status_bar = true;
    Reduction::changed(Vec::new())
}

fn begin_abandon_confirmation(state: &mut AppState, target_session_id: String) -> Reduction {
    if target_session_id.is_empty()
        || state.session.selected_session_id.as_deref() == Some(target_session_id.as_str())
    {
        return Reduction::unchanged();
    }
    state.confirmation = Some(Confirmation::AbandonApprovalAndSwitch { target_session_id });
    state.overlay = Some(Overlay::new(OverlayKind::Confirmation, state.focus));
    state.dirty.overlay = true;
    state.dirty.status_bar = true;
    Reduction::changed(Vec::new())
}

fn begin_create_confirmation(state: &mut AppState) -> Reduction {
    state.confirmation = Some(Confirmation::AbandonAndCreateSession);
    state.overlay = Some(Overlay::new(OverlayKind::Confirmation, state.focus));
    state.dirty.overlay = true;
    state.dirty.status_bar = true;
    Reduction::changed(Vec::new())
}

fn reduce_confirmation(state: &mut AppState, action: ConfirmationAction) -> Reduction {
    let Some(confirmation) = state.confirmation.take() else {
        return Reduction::unchanged();
    };
    if let Confirmation::OperatorMutation(pending) = confirmation {
        return match action {
            ConfirmationAction::Cancel => {
                state.overlay = None;
                state.dirty.overlay = true;
                state.dirty.status_bar = true;
                Reduction::changed(Vec::new())
            }
            ConfirmationAction::Confirm => submit_operator_mutation(state, pending),
        };
    }
    if confirmation == Confirmation::AbandonAndCreateSession {
        return match action {
            ConfirmationAction::Cancel => {
                if state.approval.is_some() {
                    state.overlay = Some(Overlay::new(OverlayKind::Approval, state.focus));
                } else {
                    state.overlay = None;
                }
                state.dirty.overlay = true;
                state.dirty.status_bar = true;
                Reduction::changed(Vec::new())
            }
            ConfirmationAction::Confirm => abandon_and_create_session(state),
        };
    }
    let Confirmation::AbandonApprovalAndSwitch { target_session_id } = confirmation else {
        unreachable!("operator confirmation handled above")
    };
    match action {
        ConfirmationAction::Cancel => {
            if state.approval.is_none() {
                if let Some(block) = state.context.approval.clone() {
                    let selected = if approval_block_is_informed(&block) {
                        ApprovalChoice::Approve
                    } else {
                        ApprovalChoice::Deny
                    };
                    state.approval = Some(ApprovalUiState::once_only(block, selected));
                }
            }
            state.overlay = Some(Overlay::new(OverlayKind::Approval, state.focus));
            state.dirty.overlay = true;
            Reduction::changed(Vec::new())
        }
        ConfirmationAction::Confirm => {
            state.approval = None;
            state.skill_review = None;
            state.approval_correlation = None;
            state.context.approval = None;
            state.overlay = None;
            reduce_session_select(state, target_session_id)
        }
    }
}

fn abandon_and_create_session(state: &mut AppState) -> Reduction {
    let cancelled_scope = state.effect_scope();
    let effect_count = if cancelled_scope == EffectScope::root() {
        1
    } else {
        2
    };
    if !state.can_issue_effects(effect_count) || state.session.generation == u64::MAX {
        return invalid_action(state);
    }
    state.session.generation += 1;
    state.session.selected_session_id = None;
    state.session.active_effects.clear();
    state.session.loading = SessionLoading::Idle;
    state.session.recovery = RecoveryState::Watching;
    state.conversation = ConversationState::default();
    state.composer.submission = SubmissionState::Idle;
    clear_interrupt_posture(state);
    state.approval = None;
    state.skill_review = None;
    clear_skill_pagination(state);
    state.skills_view = WorkViewState::default();
    state.approval_correlation = None;
    state.context.approval = None;
    state.operator_mutation = OperatorMutationState::Idle;
    state.overlay = None;
    let mut effects = Vec::with_capacity(effect_count as usize);
    if cancelled_scope != EffectScope::root() {
        effects.push(state.issue_root_effect(EffectKind::CancelScope { cancelled_scope }));
    }
    let create = state.issue_root_effect(EffectKind::CreateSession);
    state.session.creation = SessionCreationState::Creating { pending: None };
    effects.push(create);
    state.dirty = DirtyRegions::ALL;
    Reduction::changed(effects)
}

fn insert_bounded(buffer: &mut String, cursor: &mut usize, text: &str) -> bool {
    let remaining = MAX_COMPOSER_BYTES.saturating_sub(buffer.len());
    let mut end = text.len().min(remaining);
    while !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    buffer.insert_str(*cursor, &text[..end]);
    *cursor += end;
    end != text.len()
}

fn previous_char_boundary(buffer: &str, cursor: usize) -> usize {
    buffer[..cursor]
        .char_indices()
        .next_back()
        .map_or(cursor, |(index, _)| index)
}

fn next_char_boundary(buffer: &str, cursor: usize) -> usize {
    buffer[cursor..]
        .chars()
        .next()
        .map_or(cursor, |character| cursor + character.len_utf8())
}

fn move_session_highlight(state: &mut AppState, direction: i32) -> Reduction {
    let len = state.session.summaries.len();
    if len == 0 {
        return Reduction::unchanged();
    }
    let current = state.session.highlighted_index.unwrap_or(0);
    let next = if direction < 0 {
        current.checked_sub(1).unwrap_or(len - 1)
    } else {
        (current + 1) % len
    };
    if state.session.highlighted_index == Some(next) {
        return Reduction::unchanged();
    }
    state.session.highlighted_index = Some(next);
    state.dirty.sessions = true;
    Reduction::changed(Vec::new())
}

fn activate_session_and_return_to_chat(state: &mut AppState) -> Reduction {
    let selected = activate_highlighted_session(state);
    if state
        .overlay
        .is_some_and(|overlay| overlay.kind == OverlayKind::Sessions)
    {
        let closed = close_overlay(state);
        return Reduction {
            state_changed: selected.state_changed || closed.state_changed,
            effects: selected.effects,
        };
    }
    selected
}

fn activate_highlighted_session(state: &mut AppState) -> Reduction {
    let Some(index) = state.session.highlighted_index else {
        return Reduction::unchanged();
    };
    let Some(session_id) = state
        .session
        .summaries
        .get(index)
        .map(|summary| summary.session_id.clone())
    else {
        return invalid_action(state);
    };
    reduce_session_select(state, session_id)
}

fn scroll_conversation(state: &mut AppState, delta: i32) -> Reduction {
    let before = state.conversation.scrollback.viewport.clone();
    state.conversation.scrollback.scroll_by_rows(delta);
    if state.conversation.scrollback.viewport == before {
        return Reduction::unchanged();
    }
    state.dirty.conversation = true;
    state.dirty.status_bar = true;
    Reduction::changed(Vec::new())
}

fn scroll_context(state: &mut AppState, delta: i32) -> Reduction {
    let offset = state.context.scroll_offset;
    let max = context_scroll_limit(state).unwrap_or(0);
    let offset_at_limit = offset.min(max);
    let next = if delta >= 0 {
        offset_at_limit.saturating_sub(u16::try_from(delta.unsigned_abs()).unwrap_or(u16::MAX))
    } else {
        offset_at_limit
            .saturating_add(u16::try_from(delta.unsigned_abs()).unwrap_or(u16::MAX))
            .min(max)
    };
    if next == offset {
        return Reduction::unchanged();
    }
    state.context.scroll_offset = next;
    state.dirty.context = true;
    Reduction::changed(Vec::new())
}

fn context_scroll_limit(state: &AppState) -> Option<u16> {
    let layout = crate::layout::ChatLayout::compute(
        ratatui::layout::Rect::new(0, 0, state.terminal_columns, state.terminal_rows),
        &crate::layout::LayoutContext {
            overlay: state.overlay.map(|overlay| overlay.kind),
        },
    );
    layout
        .context
        .map(|area| crate::widgets::context_max_scroll_offset(state, area))
}

fn clamp_context_scroll(state: &mut AppState) -> bool {
    if state.context.scroll_offset == 0 {
        return false;
    }
    let Some(max) = context_scroll_limit(state) else {
        return false;
    };
    let clamped = state.context.scroll_offset.min(max);
    if clamped == state.context.scroll_offset {
        return false;
    }
    state.context.scroll_offset = clamped;
    state.dirty.context = true;
    true
}

fn selected_summary_index(state: &AppState) -> Option<usize> {
    let selected = state.session.selected_session_id.as_deref()?;
    state
        .session
        .summaries
        .iter()
        .position(|summary| summary.session_id == selected)
}

fn reduce_pointer(state: &mut AppState, action: PointerAction) -> Reduction {
    match action {
        PointerAction::PrimaryClick { column, row } if state.approval.is_some() => {
            activate_approval_click(state, column, row)
        }
        PointerAction::PrimaryClick { .. } => Reduction::unchanged(),
    }
}

fn activate_approval_click(state: &mut AppState, column: u16, row: u16) -> Reduction {
    let Some(choice) = crate::widgets::approval_choice_at(state, column, row) else {
        return Reduction::unchanged();
    };
    if let Some(approval) = state.approval.as_mut() {
        approval.selected = choice;
    }
    reduce_approval(state, ApprovalAction::Submit)
}

fn reduce_terminal_resize(state: &mut AppState, width: u16, height: u16) -> Reduction {
    state.terminal_columns = width;
    state.terminal_rows = height;
    if state.approval.is_some() {
        if !crate::widgets::approval_can_approve(state) {
            if let Some(approval) = state.approval.as_mut() {
                if approval.selected == ApprovalChoice::Approve {
                    approval.selected = ApprovalChoice::Deny;
                }
            }
        }
        state.dirty.overlay = true;
    }
    let layout = crate::layout::ChatLayout::compute(
        ratatui::layout::Rect::new(0, 0, width, height),
        &crate::layout::LayoutContext {
            overlay: state.overlay.map(|overlay| overlay.kind),
        },
    );
    let (inner_width, inner_height) = layout
        .conversation
        .map(|area| (area.width.saturating_sub(2), area.height.saturating_sub(2)))
        .unwrap_or((0, 0));
    if inner_width == 0 || inner_height == 0 {
        return Reduction::unchanged();
    }
    if !state
        .conversation
        .scrollback
        .resize(inner_width, inner_height)
    {
        return Reduction::unchanged();
    }
    state.dirty.conversation = true;
    state.dirty.status_bar = true;
    Reduction::changed(Vec::new())
}

fn invalid_action(state: &mut AppState) -> Reduction {
    state.notifications.push(AppNotice {
        code: AppNoticeCode::InvalidAction,
    });
    state.dirty.status_bar = true;
    Reduction::changed(Vec::new())
}

#[cfg(test)]
mod approval_scope_tests {
    use super::normalized_approval_scopes;
    use zen_agent_client::ApprovalScopeSnapshot;

    #[test]
    fn approval_scopes_are_once_first_and_unknown_values_are_removed() {
        assert_eq!(
            normalized_approval_scopes(
                vec![
                    ApprovalScopeSnapshot::ExactRule,
                    ApprovalScopeSnapshot::Unknown(77),
                    ApprovalScopeSnapshot::Session,
                ],
                true,
            ),
            vec![
                ApprovalScopeSnapshot::Once,
                ApprovalScopeSnapshot::ExactRule,
                ApprovalScopeSnapshot::Session,
            ]
        );
        assert_eq!(
            normalized_approval_scopes(vec![ApprovalScopeSnapshot::ExactRule], false),
            vec![ApprovalScopeSnapshot::Once]
        );
    }
}

fn reduce_skill_review(state: &mut AppState, action: SkillReviewAction) -> Reduction {
    match action {
        SkillReviewAction::Prepare(skill_name) => {
            if state.skill_review.is_some()
                || state.approval.is_some()
                || state.confirmation.is_some()
                || !matches!(state.operator_mutation, OperatorMutationState::Idle)
                || !state.can_issue_effects(1)
            {
                return Reduction::unchanged();
            }
            let allowed = skill_data(state)
                .and_then(|data| data.usage.as_ref())
                .is_some_and(|usage| {
                    usage.daily_use_ui_enabled
                        && Some(usage.session_id.as_str())
                            == state.session.selected_session_id.as_deref()
                        && usage.items.iter().any(|item| {
                            item.skill_name == skill_name
                                && item.primary_action == zen_agent_client::SkillUsageAction::Use
                        })
                });
            if !allowed || state.session.selected_session_id.is_none() {
                return Reduction::unchanged();
            }
            let effect = state.issue_effect(EffectKind::PrepareSkillUse {
                skill_name: skill_name.clone(),
            });
            state.skill_review = Some(SkillReviewState {
                scope: effect.scope.clone(),
                skill_name,
                snapshot: None,
                in_flight: Some(effect.id),
                submitting: false,
                scroll: 0,
            });
            state.skill_use_result = None;
            state.dirty.work_view = true;
            Reduction::changed(vec![effect])
        }
        SkillReviewAction::Cancel => {
            if state
                .skill_review
                .as_ref()
                .is_some_and(|review| review.submitting)
            {
                return Reduction::unchanged();
            }
            if state.skill_review.take().is_none() {
                return Reduction::unchanged();
            }
            state.dirty.work_view = true;
            Reduction::changed(vec![])
        }
        SkillReviewAction::Confirm | SkillReviewAction::Reject => {
            let Some(review) = state.skill_review.as_ref() else {
                return Reduction::unchanged();
            };
            let Some(snapshot) = review.snapshot.as_ref() else {
                return Reduction::unchanged();
            };
            let allowed = review_can_confirm(
                review.scope == state.effect_scope(),
                review.in_flight.is_some(),
                snapshot.proposal_id.is_some(),
                snapshot.confirmation_available(),
                state.approval.is_some() || state.confirmation.is_some(),
            );
            if !allowed || !state.can_issue_effects(1) {
                return Reduction::unchanged();
            }
            let request = zen_agent_client::ConfirmSkillUseRequest {
                session_id: snapshot.session_id.clone(),
                skill_name: snapshot.skill_name.clone(),
                proposal_id: snapshot.proposal_id.clone().expect("checked"),
                expected_revision: snapshot.expected_revision,
                operator_source: "operator_tui".into(),
            };
            let kind = if action == SkillReviewAction::Confirm {
                EffectKind::ConfirmSkillUse { request }
            } else {
                EffectKind::RejectSkillReview {
                    request: zen_agent_client::ResolveSkillAttachmentProposalRequest {
                        session_id: request.session_id,
                        proposal_id: request.proposal_id,
                        decision: "reject".into(),
                        expected_revision: request.expected_revision,
                        operator_source: request.operator_source,
                    },
                }
            };
            let effect = state.issue_effect(kind);
            let review = state.skill_review.as_mut().expect("checked");
            review.in_flight = Some(effect.id);
            review.submitting = true;
            state.dirty.work_view = true;
            Reduction::changed(vec![effect])
        }
    }
}
fn reduce_skill_review_input(state: &mut AppState, action: &Action) -> Option<Reduction> {
    if state.skill_review.is_none() || state.approval.is_some() || state.confirmation.is_some() {
        return None;
    }
    match action {
        Action::Navigation(NavigationAction::Activate)
        | Action::Operator(OperatorAction::Activate) => {
            Some(reduce_skill_review(state, SkillReviewAction::Confirm))
        }
        Action::Navigation(
            NavigationAction::Escape
            | NavigationAction::CloseOverlay
            | NavigationAction::InterruptOrClear,
        )
        | Action::Operator(OperatorAction::Escape) => {
            Some(reduce_skill_review(state, SkillReviewAction::Cancel))
        }
        Action::Composer(ComposerAction::InsertText(text)) if text == "y" => {
            Some(reduce_skill_review(state, SkillReviewAction::Confirm))
        }
        Action::Composer(ComposerAction::InsertText(text)) if text == "n" => {
            Some(reduce_skill_review(state, SkillReviewAction::Cancel))
        }
        Action::Composer(ComposerAction::InsertText(text)) if text == "x" => {
            Some(reduce_skill_review(state, SkillReviewAction::Reject))
        }
        Action::Navigation(NavigationAction::MoveNext | NavigationAction::MovePrevious) => {
            let max = crate::views::skills::skill_review_scroll_limit(state);
            let review = state.skill_review.as_mut().expect("checked");
            let offset = review.scroll.min(max);
            let next = if matches!(action, Action::Navigation(NavigationAction::MoveNext)) {
                offset.saturating_add(1).min(max)
            } else {
                offset.saturating_sub(1)
            };
            if next == review.scroll {
                return Some(Reduction::unchanged());
            }
            review.scroll = next;
            state.dirty.work_view = true;
            Some(Reduction::changed(vec![]))
        }
        _ => None,
    }
}
