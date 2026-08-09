use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use zen_agent_presentation::{BlockId, BlockMeta, CollapsePosture, Sensitivity, StatusBlock};
use zen_agent_tui_app::app::{
    reduce, Action, AppState, ComposerAction, NavigationAction, Route, WorkViewKind,
};
use zen_agent_tui_app::effect::EffectKind;
use zen_agent_tui_app::effect::{EffectCompletion, EffectFailureCode, EffectResult};
use zen_agent_tui_app::input::{map_key_event, ActionRegistry};
use zen_agent_tui_app::runtime::RuntimeInput;

#[test]
fn status_route_issues_two_independent_fetches_and_returns_to_chat() {
    let mut state = AppState::default();

    let opened = reduce(
        &mut state,
        Action::Operator(zen_agent_tui_app::app::OperatorAction::Open(
            WorkViewKind::Status,
        )),
    );

    assert_eq!(state.route, Route::WorkView(WorkViewKind::Status));
    assert!(state.dirty.work_view);
    assert!(matches!(
        opened.effects.as_slice(),
        [
            zen_agent_tui_app::effect::Effect {
                kind: EffectKind::FetchStatusSnapshot,
                ..
            },
            zen_agent_tui_app::effect::Effect {
                kind: EffectKind::FetchStatusSkillCatalog,
                ..
            }
        ]
    ));

    let duplicate = reduce(
        &mut state,
        Action::Operator(zen_agent_tui_app::app::OperatorAction::Refresh),
    );
    assert!(duplicate.effects.is_empty());

    let blocked = reduce(
        &mut state,
        Action::Operator(zen_agent_tui_app::app::OperatorAction::Open(
            WorkViewKind::Diagnostics,
        )),
    );
    assert_eq!(state.route, Route::WorkView(WorkViewKind::Status));
    assert!(blocked.effects.is_empty());

    reduce(
        &mut state,
        Action::Operator(zen_agent_tui_app::app::OperatorAction::ReturnToChat),
    );
    assert_eq!(state.route, Route::Chat);
}

#[test]
fn alt_one_and_status_slash_open_status_without_leaking_composer_text() {
    let registry = ActionRegistry;
    let mapped = map_key_event(
        &registry,
        KeyEvent::new(KeyCode::Char('1'), KeyModifiers::ALT),
    );
    assert_eq!(
        mapped,
        Some(RuntimeInput::Action(Action::Operator(
            zen_agent_tui_app::app::OperatorAction::Open(WorkViewKind::Status)
        )))
    );
    assert!(registry.command_rows().contains(&("Alt+1", "Status")));
    assert!(registry
        .slash_candidates("/status")
        .iter()
        .any(|(_, slash)| *slash == "/status"));

    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("/status".to_owned())),
    );
    reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: vec![] }),
    );
    assert_eq!(state.route, Route::WorkView(WorkViewKind::Status));
    assert!(state.composer.buffer.is_empty());

    reduce(&mut state, Action::Navigation(NavigationAction::Escape));
    assert_eq!(state.route, Route::Chat);
}

#[test]
fn status_completions_are_independent_and_reject_duplicates() {
    let mut state = AppState::default();
    let opened = reduce(
        &mut state,
        Action::Operator(zen_agent_tui_app::app::OperatorAction::Open(
            WorkViewKind::Status,
        )),
    );
    let control = opened.effects[0].clone();
    let catalog = opened.effects[1].clone();
    let block = StatusBlock {
        meta: BlockMeta {
            id: BlockId("status-test".to_owned()),
            revision: 1,
            stream_key: None,
            sequence_no: None,
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Expanded,
        },
        category: "status",
        state: "SERVING".to_owned(),
        summary: "safe".to_owned(),
        fields: vec![],
        reason_codes: vec![],
    };

    let first = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: control.id,
            scope: control.scope.clone(),
            result: EffectResult::StatusSnapshotFetched(vec![block.clone()]),
        }),
    );
    assert!(first.state_changed);
    assert!(matches!(
        state.status_view.control_plane,
        zen_agent_tui_app::app::LoadState::Ready(_)
    ));
    assert!(matches!(
        state.status_view.skill_catalog,
        zen_agent_tui_app::app::LoadState::Loading { .. }
    ));

    let duplicate = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: control.id,
            scope: control.scope,
            result: EffectResult::StatusSnapshotFetched(vec![]),
        }),
    );
    assert!(!duplicate.state_changed);

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: catalog.id,
            scope: catalog.scope,
            result: EffectResult::Failed(EffectFailureCode::OperatorFetchFailed),
        }),
    );
    assert!(matches!(
        state.status_view.skill_catalog,
        zen_agent_tui_app::app::LoadState::Failed(EffectFailureCode::OperatorFetchFailed)
    ));
}
