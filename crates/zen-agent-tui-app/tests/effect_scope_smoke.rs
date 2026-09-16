use tokio::sync::mpsc::error::TrySendError;
use zen_agent_tui_app::app::{
    reduce, Action, AppNoticeCode, AppState, ApprovalDecision, ServiceAction, SessionAction,
    SessionLoading, WatchMode, WorkViewKind,
};
use zen_agent_tui_app::effect::{
    Effect, EffectCompletion, EffectExecutor, EffectFailureCode, EffectId, EffectKind,
    EffectResult, EffectScope, COMPLETION_CHANNEL_CAPACITY,
};

fn completion(id: u64) -> EffectCompletion {
    EffectCompletion {
        id: EffectId(id),
        scope: EffectScope::root(),
        result: EffectResult::ScopeCancelled,
    }
}

#[test]
fn every_effect_exposes_mandatory_identity_and_scope() {
    let scope = EffectScope {
        generation: 7,
        session_id: Some("session-7".to_owned()),
    };
    let effect = Effect::new(
        EffectId(11),
        scope.clone(),
        EffectKind::LoadSession {
            session_id: "session-7".to_owned(),
        },
    );

    assert_eq!(effect.id, EffectId(11));
    assert_eq!(effect.scope, scope);
    assert!(matches!(
        effect.kind,
        EffectKind::LoadSession { session_id } if session_id == "session-7"
    ));
}

#[test]
fn approval_effect_carries_exact_scope_session_request_and_decision() {
    let scope = EffectScope {
        generation: 7,
        session_id: Some("session-7".to_owned()),
    };
    let effect = Effect::new(
        EffectId(12),
        scope.clone(),
        EffectKind::RespondApproval {
            session_id: "session-7".to_owned(),
            approval_request_id: "approval-7".to_owned(),
            decision: ApprovalDecision::Deny,
            approval_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
        },
    );

    assert_eq!(effect.scope, scope);
    assert!(matches!(
        effect.kind,
        EffectKind::RespondApproval {
            session_id,
            approval_request_id,
            decision: ApprovalDecision::Deny,
            ..
        } if session_id == "session-7" && approval_request_id == "approval-7"
    ));
}

#[test]
fn completion_carries_the_same_identity_and_scope_contract() {
    let completion = EffectCompletion {
        id: EffectId(12),
        scope: EffectScope::root(),
        result: EffectResult::Failed(EffectFailureCode::ConnectFailed),
    };

    assert_eq!(completion.id, EffectId(12));
    assert_eq!(completion.scope, EffectScope::root());
    assert_eq!(
        completion.result,
        EffectResult::Failed(EffectFailureCode::ConnectFailed)
    );
}

#[test]
fn app_state_scope_tracks_generation_and_selected_session() {
    let mut state = AppState::default();
    assert_eq!(state.effect_scope(), EffectScope::root());

    state.session.generation = 4;
    state.session.selected_session_id = Some("session-4".to_owned());

    assert_eq!(
        state.effect_scope(),
        EffectScope {
            generation: 4,
            session_id: Some("session-4".to_owned()),
        }
    );
}

#[test]
fn session_effect_with_root_shaped_scope_is_not_misclassified_as_root_lifecycle() {
    let mut state = AppState::default();
    let opened = reduce(
        &mut state,
        Action::Operator(zen_agent_tui_app::app::OperatorAction::Open(
            WorkViewKind::Status,
        )),
    );
    let control = opened.effects[0].clone();
    assert_eq!(control.scope, EffectScope::root());

    let completed = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: control.id,
            scope: control.scope,
            result: EffectResult::StatusSnapshotFetched(Vec::new()),
        }),
    );

    assert!(completed.state_changed);
    assert!(matches!(
        state.status_view.control_plane,
        zen_agent_tui_app::app::LoadState::Ready(_)
    ));
}

#[test]
fn completion_channel_capacity_is_exactly_128_and_never_unbounded() {
    assert_eq!(COMPLETION_CHANNEL_CAPACITY, 128);
    let (executor, _receiver) = EffectExecutor::new();

    for id in 1..=128 {
        executor
            .try_complete(completion(id))
            .expect("first 128 completions must fit");
    }

    assert!(matches!(
        executor.try_complete(completion(129)),
        Err(TrySendError::Full(_))
    ));
}

#[tokio::test]
async fn async_completion_waits_for_capacity_instead_of_dropping() {
    let (executor, mut receiver) = EffectExecutor::new();
    for id in 1..=128 {
        executor.try_complete(completion(id)).unwrap();
    }

    let waiting_executor = executor.clone();
    let waiting = tokio::spawn(async move { waiting_executor.complete(completion(129)).await });
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished());

    receiver.recv().await.expect("one slot must drain");
    waiting
        .await
        .unwrap()
        .expect("backpressured send must finish");
}

#[test]
fn old_scope_completion_is_a_strict_noop_after_session_switch() {
    let mut state = AppState::default();
    let first = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let old_load = first.effects[1].clone();

    reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-2".to_owned())),
    );
    let before = state.clone();
    let reduction = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: old_load.id,
            scope: old_load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 0,
                pending_approval: None,
            },
        }),
    );

    assert_eq!(state, before);
    assert!(!reduction.state_changed);
    assert!(reduction.effects.is_empty());
}

#[test]
fn old_scope_runtime_service_actions_are_strict_noops_after_session_switch() {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let old_scope = state.effect_scope();
    reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-2".to_owned())),
    );

    let before_gap = state.clone();
    let gap = reduce(
        &mut state,
        Action::Service(ServiceAction::SequenceGap {
            scope: old_scope.clone(),
            session_id: "session-1".to_owned(),
            expected: 1,
            observed: 3,
        }),
    );
    assert_eq!(state, before_gap);
    assert!(!gap.state_changed);
    assert!(gap.effects.is_empty());

    let before_mode = state.clone();
    let mode = reduce(
        &mut state,
        Action::Service(ServiceAction::WatchModeChanged {
            scope: old_scope,
            mode: WatchMode::Poll,
        }),
    );
    assert_eq!(state, before_mode);
    assert!(!mode.state_changed);
    assert!(mode.effects.is_empty());
}

#[test]
fn matching_load_completion_retires_identity_and_updates_selected_projection() {
    let mut state = AppState::default();
    let reduction = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let load = reduction.effects[1].clone();

    let completed = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 0,
                pending_approval: None,
            },
        }),
    );

    assert!(completed.state_changed);
    assert_eq!(state.session.loading, SessionLoading::Idle);
    assert_eq!(completed.effects.len(), 1);
    assert!(matches!(
        &completed.effects[0].kind,
        EffectKind::WatchEvents {
            session_id,
            after_sequence: 0
        } if session_id == "session-1"
    ));
    let after_first = state.clone();
    let current_scope = state.effect_scope();

    let duplicate = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: current_scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 0,
                pending_approval: None,
            },
        }),
    );
    assert_eq!(state, after_first);
    assert!(!duplicate.state_changed);
}

#[test]
fn matching_failure_retires_identity_and_emits_only_typed_notice() {
    let mut state = AppState::default();
    let reduction = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let load = reduction.effects[1].clone();

    let completed = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::Failed(EffectFailureCode::LoadSessionFailed),
        }),
    );

    assert!(completed.state_changed);
    assert_eq!(state.session.loading, SessionLoading::Idle);
    assert_eq!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::EffectFailed(
            EffectFailureCode::LoadSessionFailed
        ))
    );
}
