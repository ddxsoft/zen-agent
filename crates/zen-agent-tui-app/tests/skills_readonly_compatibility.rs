use zen_agent_presentation::{BlockId, BlockMeta, CollapsePosture, Sensitivity, StatusBlock};
use zen_agent_tui_app::app::*;
use zen_agent_tui_app::effect::EffectKind;

fn compatibility_state() -> AppState {
    let mut state = AppState::default();
    state.session.selected_session_id = Some("session-1".into());
    state.route = Route::WorkView(WorkViewKind::Skills);
    state.skills_view.data = LoadState::Ready(SkillsViewData {
        usage: None,
        summary: vec![],
        // A cached old-page action must not reactivate its writable UI.
        rows: vec![OperatorRow {
            block: StatusBlock {
                meta: BlockMeta {
                    id: BlockId("skill.demo".into()),
                    revision: 1,
                    stream_key: None,
                    sequence_no: None,
                    occurred_at: None,
                    sensitivity: Sensitivity::OperatorSafe,
                    collapse: CollapsePosture::Expanded,
                },
                category: "skill",
                state: "attached".into(),
                summary: "demo".into(),
                fields: vec![],
                reason_codes: vec![],
            },
            intents: vec![PendingOperatorMutation {
                intent: OperatorMutation::Skill(SkillMutationIntent::Detach {
                    session_id: "session-1".into(),
                    skill_name: "skill.demo".into(),
                    expected_revision: 3,
                }),
                summary_code: "operator.skill.detach",
            }],
        }],
    });
    state
}

#[test]
fn compatibility_enter_only_opens_details_even_with_cached_write_intents() {
    let mut state = compatibility_state();
    for _ in 0..3 {
        let result = reduce(&mut state, Action::Operator(OperatorAction::Activate));
        assert!(result.effects.is_empty());
        assert!(
            state.confirmation.is_none(),
            "the legacy writable page must be removed"
        );
        assert!(state.skill_review.is_none());
    }
    assert!(state.skills_view.detail_open);
}

#[test]
fn compatibility_x_never_submits_removal() {
    let mut state = compatibility_state();
    let result = reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("x".into())),
    );
    assert!(result.effects.is_empty());
    assert!(state.confirmation.is_none());
}

fn with_usage(state: &mut AppState, enabled: bool, use_skill: bool) {
    use zen_agent_client::*;
    if let LoadState::Ready(data) = &mut state.skills_view.data {
        data.usage = Some(SessionSkillUsageSnapshot {
            session_id: "session-1".into(),
            revision: Some(3),
            daily_use_ui_enabled: enabled,
            catalog_available: true,
            selection_available: true,
            sources_available: true,
            evidence_available: true,
            last_turn_id: None,
            items: vec![SkillUsageItemSnapshot {
                skill_name: "skill.demo".into(),
                display_name: "demo".into(),
                purpose: "safe".into(),
                admission: SkillUsageAdmission::Ready,
                selection: SkillUsageSelection::None,
                last_turn: SkillUsageLastTurn::NoTurn,
                last_turn_reason_codes: vec![],
                sources: vec![],
                reason_codes: vec![],
                missing_requirement_names: vec![],
                primary_action: if use_skill {
                    SkillUsageAction::Use
                } else {
                    SkillUsageAction::Remove
                },
                removal_available: !use_skill,
                capabilities: SkillActionCapabilities::default(),
                reasons: vec![],
                truncated: false,
                omitted_count: 0,
            }],
            next_page_token: None,
            generated_at_unix_secs: 0,
            truncated: false,
            omitted_count: 0,
        });
        if use_skill {
            data.rows[0].intents[0].intent = OperatorMutation::Skill(SkillMutationIntent::Attach {
                session_id: "session-1".into(),
                skill_name: "skill.demo".into(),
                expected_revision: 3,
            });
        }
    }
}

#[test]
fn explicitly_disabled_daily_ui_is_read_only() {
    let mut state = compatibility_state();
    with_usage(&mut state, false, false);
    for action in [
        Action::Operator(OperatorAction::Activate),
        Action::Operator(OperatorAction::Activate),
        Action::Composer(ComposerAction::InsertText("x".into())),
    ] {
        assert!(reduce(&mut state, action).effects.is_empty());
        assert!(state.confirmation.is_none());
    }
}

#[test]
fn daily_ui_enter_prepares_review_instead_of_direct_attachment() {
    let mut state = compatibility_state();
    with_usage(&mut state, true, true);
    let result = reduce(&mut state, Action::Operator(OperatorAction::Activate));
    assert_eq!(result.effects.len(), 1);
    assert!(
        matches!(&result.effects[0].kind, EffectKind::PrepareSkillUse { skill_name } if skill_name == "skill.demo")
    );
    assert!(state.skill_review.is_some());
    assert!(state.confirmation.is_none());
}

#[test]
fn daily_ui_enter_and_x_remove_once() {
    for action in [
        Action::Operator(OperatorAction::Activate),
        Action::Composer(ComposerAction::InsertText("x".into())),
    ] {
        let mut state = compatibility_state();
        with_usage(&mut state, true, false);
        let result = reduce(&mut state, action.clone());
        assert_eq!(result.effects.len(), 1);
        assert!(
            matches!(&result.effects[0].kind, EffectKind::ExecuteOperatorMutation { pending }
            if matches!(&pending.intent, OperatorMutation::Skill(SkillMutationIntent::Detach { expected_revision: 3, .. })))
        );
        assert!(state.confirmation.is_none());
        assert!(reduce(&mut state, action).effects.is_empty());
    }
}

#[test]
fn skills_view_supports_bidirectional_pagination() {
    let mut state = compatibility_state();
    with_usage(&mut state, true, true);
    if let LoadState::Ready(data) = &mut state.skills_view.data {
        data.usage.as_mut().unwrap().next_page_token = Some("page-2".into());
    }
    let next1 = reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("p".into())),
    );
    assert!(matches!(
        next1.effects.as_slice(),
        [e] if matches!(&e.kind, EffectKind::FetchSkillUsagePage { page_token } if page_token == "page-2")
    ));
    state.skills_view.data = LoadState::Ready(SkillsViewData {
        usage: Some(zen_agent_client::SessionSkillUsageSnapshot {
            session_id: "session-1".into(),
            revision: Some(3),
            daily_use_ui_enabled: true,
            catalog_available: true,
            selection_available: true,
            sources_available: true,
            evidence_available: true,
            last_turn_id: None,
            items: vec![],
            next_page_token: Some("page-3".into()),
            generated_at_unix_secs: 0,
            truncated: false,
            omitted_count: 0,
        }),
        summary: vec![],
        rows: vec![],
    });
    let next2 = reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("]".into())),
    );
    assert!(matches!(
        next2.effects.as_slice(),
        [e] if matches!(&e.kind, EffectKind::FetchSkillUsagePage { page_token } if page_token == "page-3")
    ));
    let prev = reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("P".into())),
    );
    assert!(matches!(
        prev.effects.as_slice(),
        [e] if matches!(&e.kind, EffectKind::FetchSkillUsagePage { page_token } if page_token == "page-2")
    ));
    assert_eq!(state.skill_current_page_token.as_deref(), Some("page-2"));
}

#[test]
fn skills_detail_scrolls_independently_and_clamps_to_visible_height() {
    let mut state = compatibility_state();
    let LoadState::Ready(data) = &mut state.skills_view.data else {
        panic!("skill fixture must be ready");
    };
    data.rows[0].block.fields = (0..20)
        .map(|index| zen_agent_presentation::PresentationField {
            key: "detail",
            value: format!("detail {index}"),
        })
        .collect();
    data.rows = vec![data.rows[0].clone(); 24];
    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 80,
            height: 12,
        }),
    );

    let down = Action::Composer(ComposerAction::InsertText("J".into()));
    let up = Action::Composer(ComposerAction::InsertText("K".into()));
    assert!(reduce(&mut state, down.clone()).effects.is_empty());
    assert_eq!(state.skill_detail_scroll, 0);

    reduce(&mut state, Action::Operator(OperatorAction::Activate));
    for _ in 0..40 {
        assert!(reduce(&mut state, down.clone()).effects.is_empty());
    }
    assert_eq!(state.skill_detail_scroll, 19);
    assert_eq!(state.skills_view.selected, 0);

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 12)).unwrap();
    terminal
        .draw(|frame| {
            zen_agent_tui_app::preview::render_runtime_preview(
                frame,
                &state,
                zen_agent_tui_app::terminal::TerminalCapabilities {
                    stdout_is_terminal: true,
                    unicode: false,
                    border_set: zen_agent_tui_app::terminal::BorderSet::Ascii,
                    color_depth: zen_agent_tui_app::theme::ColorDepth::NoColor,
                },
                "localhost",
            )
        })
        .unwrap();
    let rendered = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(rendered.contains("> attached | demo"));
    assert!(rendered.contains("detail: detail 19"));

    reduce(&mut state, up);
    assert_eq!(state.skill_detail_scroll, 18);

    reduce(&mut state, Action::Operator(OperatorAction::MoveNext));
    assert_eq!(state.skills_view.selected, 1);
    assert_eq!(state.skill_detail_scroll, 0);
}

#[test]
fn skill_review_scroll_clamps_to_wrapped_rows() {
    let mut state = compatibility_state();
    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 32,
            height: 8,
        }),
    );
    state.skill_review = Some(SkillReviewState {
        scope: state.effect_scope(),
        skill_name: "skill.long-name.".repeat(10),
        snapshot: None,
        in_flight: None,
        submitting: false,
        scroll: 0,
    });
    let down = Action::Navigation(NavigationAction::MoveNext);
    for _ in 0..50 {
        reduce(&mut state, down.clone());
    }
    let bottom = state.skill_review.as_ref().unwrap().scroll;
    assert!(bottom > 0 && bottom < 50);
    reduce(&mut state, down);
    assert_eq!(state.skill_review.as_ref().unwrap().scroll, bottom);
    reduce(
        &mut state,
        Action::Navigation(NavigationAction::MovePrevious),
    );
    assert_eq!(state.skill_review.as_ref().unwrap().scroll, bottom - 1);
}
