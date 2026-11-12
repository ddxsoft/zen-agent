use zen_agent_tui_app::app::{
    reduce, Action, AppState, RecoveryState, ServiceAction, SessionAction, WatchMode,
};
use zen_agent_tui_app::effect::{
    Effect, EffectCompletion, EffectFailureCode, EffectKind, EffectResult,
};

fn complete(state: &mut AppState, effect: Effect, result: EffectResult) -> Vec<Effect> {
    reduce(
        state,
        Action::EffectCompleted(EffectCompletion {
            id: effect.id,
            scope: effect.scope,
            result,
        }),
    )
    .effects
}

fn loaded(mode: WatchMode) -> (AppState, Effect) {
    let mut state = AppState::default();
    reduce(&mut state, Action::Bootstrap { watch_mode: mode });
    let load = reduce(
        &mut state,
        Action::Session(SessionAction::Select("s".into())),
    )
    .effects
    .into_iter()
    .find(|e| matches!(e.kind, EffectKind::LoadSession { .. }))
    .unwrap();
    let watch = complete(
        &mut state,
        load,
        EffectResult::SessionLoaded {
            session_id: "s".into(),
            blocks: vec![],
            applied_sequence: 0,
            pending_approval: None,
        },
    )
    .into_iter()
    .find(|e| matches!(e.kind, EffectKind::WatchEvents { .. }))
    .unwrap();
    (state, watch)
}

#[test]
fn explicit_poll_never_enters_stream_recovery_and_survives_resync() {
    let (mut state, _) = loaded(WatchMode::Poll);
    for _ in 0..2 {
        let scope = state.effect_scope();
        assert!(reduce(
            &mut state,
            Action::Service(ServiceAction::WatchModeChanged {
                scope,
                mode: WatchMode::Poll
            })
        )
        .effects
        .is_empty());
        assert_eq!(state.session.recovery, RecoveryState::Watching);
    }
    let scope = state.effect_scope();
    let resync = reduce(
        &mut state,
        Action::Service(ServiceAction::SequenceGap {
            scope,
            session_id: "s".into(),
            expected: 1,
            observed: 2,
        }),
    )
    .effects
    .remove(0);
    complete(
        &mut state,
        resync,
        EffectResult::SessionResynced {
            session_id: "s".into(),
            blocks: vec![],
            applied_sequence: 2,
        },
    );
    assert_eq!(state.session.watch_mode, WatchMode::Poll);
}

#[test]
fn successful_resync_does_not_reset_repeated_stream_fallback_budget() {
    let (mut state, _) = loaded(WatchMode::Stream);
    for attempt in 1..=5 {
        let scope = state.effect_scope();
        let reconnect = reduce(
            &mut state,
            Action::Service(ServiceAction::WatchModeChanged {
                scope,
                mode: WatchMode::Poll,
            }),
        )
        .effects
        .remove(0);
        assert!(matches!(reconnect.kind, EffectKind::Reconnect {attempt:a,..} if a==attempt));
        let resync = complete(
            &mut state,
            reconnect,
            EffectResult::Reconnected {
                session_id: "s".into(),
                after_sequence: 0,
            },
        )
        .remove(0);
        complete(
            &mut state,
            resync,
            EffectResult::SessionResynced {
                session_id: "s".into(),
                blocks: vec![],
                applied_sequence: 0,
            },
        );
    }
    let scope = state.effect_scope();
    assert!(reduce(
        &mut state,
        Action::Service(ServiceAction::WatchModeChanged {
            scope,
            mode: WatchMode::Poll
        })
    )
    .effects
    .is_empty());
    assert_eq!(state.session.recovery, RecoveryState::Exhausted);
}

#[test]
fn confirmed_explicit_poll_resets_prior_recovery_budget() {
    let (mut state, _) = loaded(WatchMode::Poll);
    state.session.recovery_attempt = 3;
    let scope = state.effect_scope();
    let outcome = reduce(
        &mut state,
        Action::Service(ServiceAction::WatchModeChanged {
            scope,
            mode: WatchMode::Poll,
        }),
    );
    assert!(outcome.effects.is_empty());
    assert_eq!(state.session.watch_mode, WatchMode::Poll);
    assert_eq!(state.session.recovery_attempt, 0);
}

#[test]
fn resync_failure_advances_retry_budget_and_manual_reconnect_works() {
    let (mut state, watch) = loaded(WatchMode::Stream);
    let mut reconnect = complete(
        &mut state,
        watch,
        EffectResult::WatchFailed {
            session_id: "s".into(),
        },
    )
    .remove(0);
    for attempt in 1..=5 {
        assert!(matches!(reconnect.kind, EffectKind::Reconnect {attempt:a,..} if a==attempt));
        let resync = complete(
            &mut state,
            reconnect,
            EffectResult::Reconnected {
                session_id: "s".into(),
                after_sequence: 0,
            },
        )
        .remove(0);
        let next = complete(
            &mut state,
            resync,
            EffectResult::Failed(EffectFailureCode::ResyncFailed),
        );
        assert_ne!(
            state.session.recovery,
            RecoveryState::Resyncing,
            "failed resync has no active recovery"
        );
        if state.session.recovery == RecoveryState::Exhausted {
            break;
        }
        reconnect = next
            .into_iter()
            .find(|e| matches!(e.kind, EffectKind::Reconnect { .. }))
            .unwrap();
    }
    assert_eq!(state.session.recovery, RecoveryState::Exhausted);
    let retried = reduce(&mut state, Action::Session(SessionAction::Reconnect));
    assert!(retried
        .effects
        .iter()
        .any(|e| matches!(e.kind, EffectKind::Reconnect { attempt: 1, .. })));
}

#[test]
fn authentication_failure_stops_recovery_until_manual_retry() {
    for code in [
        EffectFailureCode::AuthenticationRequired,
        EffectFailureCode::CredentialStorageUnavailable,
    ] {
        let (mut state, watch) = loaded(WatchMode::Stream);
        let effects = complete(&mut state, watch, EffectResult::Failed(code));
        assert!(!effects.iter().any(|effect| matches!(
            effect.kind,
            EffectKind::Reconnect { .. }
                | EffectKind::ResyncSession { .. }
                | EffectKind::WatchEvents { .. }
        )));
        assert_eq!(state.session.recovery, RecoveryState::Exhausted);
        assert!(
            matches!(state.notifications.back().unwrap().code, zen_agent_tui_app::app::AppNoticeCode::EffectFailed(actual) if actual == code)
        );
        let effects = reduce(&mut state, Action::Session(SessionAction::Reconnect)).effects;
        assert!(effects
            .iter()
            .any(|effect| matches!(effect.kind, EffectKind::Reconnect { .. })));
    }
}
