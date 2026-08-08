use zen_agent_tui_app::app::AppState;
use zen_agent_tui_app::effect::{
    Effect, EffectCompletion, EffectFailureCode, EffectId, EffectKind, EffectResult, EffectScope,
};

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
