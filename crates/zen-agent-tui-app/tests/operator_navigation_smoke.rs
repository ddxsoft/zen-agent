use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use zen_agent_presentation::{BlockId, BlockMeta, CollapsePosture, Sensitivity, StatusBlock};
use zen_agent_tui_app::app::{
    reduce, Action, AppState, ChannelMutationIntent, ChannelsViewData, ComposerAction,
    Confirmation, DiagnosticsViewData, McpMutationIntent, McpOperatorReason, McpViewData,
    NavigationAction, OperatorAction, OperatorMutation, OperatorMutationState, OperatorRow,
    PendingOperatorMutation, Route, SkillMutationIntent, SkillsViewData, TaskMutationIntent,
    TaskOperatorReason, WorkViewKind,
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

    let diagnostics = reduce(
        &mut state,
        Action::Operator(zen_agent_tui_app::app::OperatorAction::Open(
            WorkViewKind::Diagnostics,
        )),
    );
    assert_eq!(state.route, Route::WorkView(WorkViewKind::Diagnostics));
    assert!(matches!(
        diagnostics.effects.as_slice(),
        [zen_agent_tui_app::effect::Effect {
            kind: EffectKind::FetchDiagnostics { .. },
            ..
        }]
    ));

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

#[test]
fn tasks_selection_detail_and_cancel_reuse_confirmation_lifecycle() {
    let mut state = AppState::default();
    let opened = reduce(
        &mut state,
        Action::Operator(OperatorAction::Open(WorkViewKind::Tasks)),
    );
    assert!(matches!(
        opened.effects.as_slice(),
        [zen_agent_tui_app::effect::Effect {
            kind: EffectKind::FetchTasks,
            ..
        }]
    ));
    let fetch = opened.effects[0].clone();
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: fetch.id,
            scope: fetch.scope,
            result: EffectResult::TasksFetched(vec![task_block("task-1", "RUNNING")]),
        }),
    );

    reduce(&mut state, Action::Operator(OperatorAction::Activate));
    assert!(state.tasks_view.detail_open);
    let requested = reduce(&mut state, Action::Operator(OperatorAction::Activate));
    assert!(requested.effects.is_empty());
    let pending = match state.confirmation.as_ref() {
        Some(Confirmation::OperatorMutation(pending)) => pending.clone(),
        other => panic!("expected operator confirmation, got {other:?}"),
    };
    assert_eq!(
        pending.intent,
        OperatorMutation::Task(TaskMutationIntent::Cancel {
            task_id: "task-1".to_owned(),
            reason: TaskOperatorReason::Cancel,
        })
    );

    let submitted = reduce(
        &mut state,
        Action::Confirmation(zen_agent_tui_app::app::ConfirmationAction::Confirm),
    );
    assert!(matches!(
        submitted.effects.as_slice(),
        [zen_agent_tui_app::effect::Effect {
            kind: EffectKind::ExecuteOperatorMutation { .. },
            ..
        }]
    ));
    assert!(matches!(
        state.operator_mutation,
        OperatorMutationState::Submitting { .. }
    ));
    let blocked_route_change = reduce(&mut state, Action::Operator(OperatorAction::ReturnToChat));
    assert!(blocked_route_change.effects.is_empty());
    assert_eq!(state.route, Route::WorkView(WorkViewKind::Tasks));
    let duplicate = reduce(&mut state, Action::Operator(OperatorAction::RetryMutation));
    assert!(duplicate.effects.is_empty());

    let mutation = submitted.effects[0].clone();
    let completed = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: mutation.id,
            scope: mutation.scope,
            result: EffectResult::OperatorMutationApplied {
                intent: pending.intent,
            },
        }),
    );
    assert!(matches!(
        state.operator_mutation,
        OperatorMutationState::Idle
    ));
    assert!(matches!(
        completed.effects.as_slice(),
        [zen_agent_tui_app::effect::Effect {
            kind: EffectKind::FetchTasks,
            ..
        }]
    ));
}

fn task_block(task_id: &str, state: &str) -> zen_agent_presentation::TaskStatusBlock {
    zen_agent_presentation::TaskStatusBlock {
        meta: BlockMeta {
            id: BlockId(format!("task-{task_id}")),
            revision: 1,
            stream_key: None,
            sequence_no: None,
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Expanded,
        },
        task_id: task_id.to_owned(),
        state: state.to_owned(),
        fields: vec![],
    }
}

#[test]
fn failed_task_cancel_retries_same_typed_intent_and_can_be_cleared() {
    let mut state = AppState::default();
    let fetch = reduce(
        &mut state,
        Action::Operator(OperatorAction::Open(WorkViewKind::Tasks)),
    )
    .effects
    .remove(0);
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: fetch.id,
            scope: fetch.scope,
            result: EffectResult::TasksFetched(vec![task_block("task-retry", "RUNNING")]),
        }),
    );
    reduce(&mut state, Action::Operator(OperatorAction::Activate));
    reduce(&mut state, Action::Operator(OperatorAction::Activate));
    let first = reduce(
        &mut state,
        Action::Confirmation(zen_agent_tui_app::app::ConfirmationAction::Confirm),
    )
    .effects
    .remove(0);
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: first.id,
            scope: first.scope,
            result: EffectResult::Failed(EffectFailureCode::OperatorMutationFailed),
        }),
    );
    let failed_pending = match &state.operator_mutation {
        OperatorMutationState::Failed { pending } => pending.clone(),
        other => panic!("expected failed mutation, got {other:?}"),
    };

    let retried = reduce(&mut state, Action::Operator(OperatorAction::RetryMutation));
    assert!(matches!(
        retried.effects.as_slice(),
        [zen_agent_tui_app::effect::Effect {
            kind: EffectKind::ExecuteOperatorMutation { pending },
            ..
        }] if *pending == failed_pending
    ));
    let retry = retried.effects[0].clone();
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: retry.id,
            scope: retry.scope,
            result: EffectResult::Failed(EffectFailureCode::OperatorMutationFailed),
        }),
    );
    reduce(&mut state, Action::Operator(OperatorAction::CancelMutation));
    assert!(matches!(
        state.operator_mutation,
        OperatorMutationState::Idle
    ));
}

#[test]
fn skills_route_preserves_snapshot_identity_through_confirmation() {
    let mut state = AppState::default();
    state.session.selected_session_id = Some("session-skill".to_owned());
    let opened = reduce(
        &mut state,
        Action::Operator(OperatorAction::Open(WorkViewKind::Skills)),
    );
    assert!(matches!(
        opened.effects.as_slice(),
        [zen_agent_tui_app::effect::Effect {
            kind: EffectKind::FetchSkills {
                refresh_catalog: false
            },
            ..
        }]
    ));
    let fetch = opened.effects[0].clone();
    let intent = OperatorMutation::Skill(SkillMutationIntent::Attach {
        session_id: "session-skill".to_owned(),
        skill_name: "skill.demo".to_owned(),
        expected_revision: 7,
    });
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: fetch.id,
            scope: fetch.scope,
            result: EffectResult::SkillsFetched(SkillsViewData {
                usage: None,
                summary: vec![status_block("skills_summary", "1 skill")],
                rows: vec![OperatorRow {
                    block: status_block("skill", "skill.demo"),
                    intents: vec![PendingOperatorMutation {
                        intent: intent.clone(),
                        summary_code: "operator.skill.attach",
                    }],
                }],
            }),
        }),
    );
    reduce(&mut state, Action::Operator(OperatorAction::Activate));
    assert!(state.skills_view.detail_open);
    reduce(&mut state, Action::Operator(OperatorAction::Activate));
    let pending = match state.confirmation.as_ref() {
        Some(Confirmation::OperatorMutation(pending)) => pending,
        other => panic!("expected skill confirmation, got {other:?}"),
    };
    assert_eq!(pending.intent, intent);

    let duplicate = reduce(&mut state, Action::Operator(OperatorAction::Activate));
    assert!(duplicate.effects.is_empty());
    let submitted = reduce(
        &mut state,
        Action::Confirmation(zen_agent_tui_app::app::ConfirmationAction::Confirm),
    );
    assert!(matches!(
        submitted.effects.as_slice(),
        [zen_agent_tui_app::effect::Effect {
            kind: EffectKind::ExecuteOperatorMutation { pending },
            ..
        }] if pending.intent == intent
    ));
}

fn status_block(category: &'static str, summary: &str) -> StatusBlock {
    StatusBlock {
        meta: BlockMeta {
            id: BlockId(format!("{category}-{summary}")),
            revision: 1,
            stream_key: None,
            sequence_no: None,
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Expanded,
        },
        category,
        state: "ready".to_owned(),
        summary: summary.to_owned(),
        fields: vec![],
        reason_codes: vec![],
    }
}

#[test]
fn alt_three_and_skills_slash_open_skills() {
    let registry = ActionRegistry;
    assert_eq!(
        map_key_event(
            &registry,
            KeyEvent::new(KeyCode::Char('3'), KeyModifiers::ALT),
        ),
        Some(RuntimeInput::Action(Action::Operator(
            OperatorAction::Open(WorkViewKind::Skills)
        )))
    );
    assert!(registry.command_rows().contains(&("Alt+3", "Skills")));
    assert!(registry
        .slash_candidates("/skills")
        .iter()
        .any(|(_, slash)| *slash == "/skills"));
}

#[test]
fn mcp_selection_uses_projected_server_id_for_confirmation() {
    let mut state = AppState::default();
    let opened = reduce(
        &mut state,
        Action::Operator(OperatorAction::Open(WorkViewKind::Mcp)),
    );
    assert!(matches!(opened.effects[0].kind, EffectKind::FetchMcp));
    let intent = OperatorMutation::Mcp(McpMutationIntent::SetEnabled {
        server_id: "mcp.safe".to_owned(),
        enabled: false,
        reason: McpOperatorReason::Disable,
    });
    let fetch = opened.effects[0].clone();
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: fetch.id,
            scope: fetch.scope,
            result: EffectResult::McpFetched(McpViewData {
                rows: vec![OperatorRow {
                    block: status_block("mcp_server", "mcp.safe"),
                    intents: vec![PendingOperatorMutation {
                        intent: intent.clone(),
                        summary_code: "operator.mcp.disable",
                    }],
                }],
            }),
        }),
    );
    reduce(&mut state, Action::Operator(OperatorAction::Activate));
    reduce(&mut state, Action::Operator(OperatorAction::Activate));
    assert!(
        matches!(state.confirmation.as_ref(), Some(Confirmation::OperatorMutation(pending)) if pending.intent == intent)
    );
}

#[test]
fn alt_four_and_mcp_slash_open_mcp() {
    let registry = ActionRegistry;
    assert_eq!(
        map_key_event(
            &registry,
            KeyEvent::new(KeyCode::Char('4'), KeyModifiers::ALT)
        ),
        Some(RuntimeInput::Action(Action::Operator(
            OperatorAction::Open(WorkViewKind::Mcp)
        )))
    );
    assert!(registry.command_rows().contains(&("Alt+4", "MCP")));
    assert!(registry
        .slash_candidates("/mcp")
        .iter()
        .any(|(_, slash)| *slash == "/mcp"));
}

#[test]
fn channels_filter_preserves_selected_typed_intent_and_rejects_missing_ids() {
    let mut state = AppState::default();
    let opened = reduce(
        &mut state,
        Action::Operator(OperatorAction::Open(WorkViewKind::Channels)),
    );
    assert!(matches!(
        opened.effects.as_slice(),
        [zen_agent_tui_app::effect::Effect {
            kind: EffectKind::FetchChannels { filter },
            ..
        }] if filter.is_empty()
    ));
    let fetch = opened.effects[0].clone();
    let intent = OperatorMutation::Channel(ChannelMutationIntent::Approve {
        adapter_id: "feishu".to_owned(),
        external_user_id: "user-typed".to_owned(),
        external_thread_id: "thread-typed".to_owned(),
        workspace_id: "workspace-typed".to_owned(),
        session_id: Some("session-typed".to_owned()),
    });
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: fetch.id,
            scope: fetch.scope,
            result: EffectResult::ChannelsFetched(ChannelsViewData {
                rows: vec![OperatorRow {
                    block: status_block("channel_binding", "feishu user-typed thread-typed"),
                    intents: vec![PendingOperatorMutation {
                        intent: intent.clone(),
                        summary_code: "operator.channel.approve",
                    }],
                }],
            }),
        }),
    );
    reduce(
        &mut state,
        Action::Operator(OperatorAction::SetFilter("feishu".to_owned())),
    );
    reduce(&mut state, Action::Operator(OperatorAction::Activate));
    reduce(&mut state, Action::Operator(OperatorAction::Activate));
    assert!(matches!(
        state.confirmation.as_ref(),
        Some(Confirmation::OperatorMutation(pending)) if pending.intent == intent
    ));

    reduce(
        &mut state,
        Action::Confirmation(zen_agent_tui_app::app::ConfirmationAction::Cancel),
    );
    let invalid = reduce(
        &mut state,
        Action::Operator(OperatorAction::RequestMutation(OperatorMutation::Channel(
            ChannelMutationIntent::Reset {
                binding_kind: "identity".to_owned(),
                binding_id: String::new(),
            },
        ))),
    );
    assert!(invalid.effects.is_empty());
    assert!(state.confirmation.is_none());
}

#[test]
fn alt_five_and_channels_slash_open_channels() {
    let registry = ActionRegistry;
    assert_eq!(
        map_key_event(
            &registry,
            KeyEvent::new(KeyCode::Char('5'), KeyModifiers::ALT)
        ),
        Some(RuntimeInput::Action(Action::Operator(
            OperatorAction::Open(WorkViewKind::Channels)
        )))
    );
    assert!(registry.command_rows().contains(&("Alt+5", "Channels")));
    assert!(registry
        .slash_candidates("/channels")
        .iter()
        .any(|(_, slash)| *slash == "/channels"));
}

#[test]
fn channels_keyboard_filter_and_review_shortcuts_keep_projected_ids() {
    let mut state = AppState::default();
    let fetch = reduce(
        &mut state,
        Action::Operator(OperatorAction::Open(WorkViewKind::Channels)),
    )
    .effects
    .remove(0);
    let reject = OperatorMutation::Channel(ChannelMutationIntent::Reject {
        adapter_id: "feishu".to_owned(),
        external_user_id: "user-row".to_owned(),
        external_thread_id: "thread-row".to_owned(),
        workspace_id: "workspace-row".to_owned(),
    });
    let reset = OperatorMutation::Channel(ChannelMutationIntent::Reset {
        binding_kind: "identity".to_owned(),
        binding_id: "identity-row".to_owned(),
    });
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: fetch.id,
            scope: fetch.scope,
            result: EffectResult::ChannelsFetched(ChannelsViewData {
                rows: vec![OperatorRow {
                    block: status_block("channel_binding", "feishu user-row thread-row"),
                    intents: vec![
                        PendingOperatorMutation {
                            intent: OperatorMutation::Channel(ChannelMutationIntent::Approve {
                                adapter_id: "feishu".to_owned(),
                                external_user_id: "user-row".to_owned(),
                                external_thread_id: "thread-row".to_owned(),
                                workspace_id: "workspace-row".to_owned(),
                                session_id: None,
                            }),
                            summary_code: "operator.channel.approve",
                        },
                        PendingOperatorMutation {
                            intent: reject.clone(),
                            summary_code: "operator.channel.reject",
                        },
                        PendingOperatorMutation {
                            intent: reset.clone(),
                            summary_code: "operator.channel.reset",
                        },
                    ],
                }],
            }),
        }),
    );

    reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("/".to_owned())),
    );
    reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("feishu".to_owned())),
    );
    assert_eq!(state.channel_filter, "feishu");
    reduce(&mut state, Action::Navigation(NavigationAction::Activate));
    reduce(&mut state, Action::Navigation(NavigationAction::Activate));
    reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("r".to_owned())),
    );
    assert!(matches!(
        state.confirmation.as_ref(),
        Some(Confirmation::OperatorMutation(pending)) if pending.intent == reject
    ));
    reduce(
        &mut state,
        Action::Confirmation(zen_agent_tui_app::app::ConfirmationAction::Cancel),
    );
    reduce(
        &mut state,
        Action::Composer(ComposerAction::InsertText("R".to_owned())),
    );
    assert!(matches!(
        state.confirmation.as_ref(),
        Some(Confirmation::OperatorMutation(pending)) if pending.intent == reset
    ));
}

#[test]
fn diagnostics_route_uses_e1_safe_fetch_and_rejects_duplicate_completion() {
    let mut state = AppState::default();
    state.session.selected_session_id = Some("session-diagnostics".to_owned());
    let opened = reduce(
        &mut state,
        Action::Operator(OperatorAction::Open(WorkViewKind::Diagnostics)),
    );
    assert_eq!(state.route, Route::WorkView(WorkViewKind::Diagnostics));
    assert!(matches!(
        opened.effects.as_slice(),
        [zen_agent_tui_app::effect::Effect {
            kind: EffectKind::FetchDiagnostics {
                session_id: Some(session_id),
                goal_id: None,
                channel_adapter_id: None,
                limit: 24,
            },
            ..
        }] if session_id == "session-diagnostics"
    ));
    let fetch = opened.effects[0].clone();
    let block = zen_agent_presentation::DiagnosticsBlock {
        meta: status_block("diagnostics", "safe").meta,
        codes: vec!["provider.timeout".to_owned()],
        fields: vec![zen_agent_presentation::PresentationField {
            key: "scope_kind",
            value: "session".to_owned(),
        }],
    };
    let first = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: fetch.id,
            scope: fetch.scope.clone(),
            result: EffectResult::DiagnosticsFetched(DiagnosticsViewData {
                blocks: vec![block],
            }),
        }),
    );
    assert!(first.state_changed);
    let duplicate = reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: fetch.id,
            scope: fetch.scope,
            result: EffectResult::DiagnosticsFetched(DiagnosticsViewData::default()),
        }),
    );
    assert!(!duplicate.state_changed);
}

#[test]
fn alt_six_and_diagnostics_slash_open_diagnostics_after_e1() {
    let registry = ActionRegistry;
    assert_eq!(
        map_key_event(
            &registry,
            KeyEvent::new(KeyCode::Char('6'), KeyModifiers::ALT)
        ),
        Some(RuntimeInput::Action(Action::Operator(
            OperatorAction::Open(WorkViewKind::Diagnostics)
        )))
    );
    assert!(registry.command_rows().contains(&("Alt+6", "Diagnostics")));
    assert!(registry
        .slash_candidates("/diagnostics")
        .iter()
        .any(|(_, slash)| *slash == "/diagnostics"));
}
