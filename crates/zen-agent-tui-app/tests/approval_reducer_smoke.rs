use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;
use zen_agent_client::snapshots::RuntimeEventSnapshot;
use zen_agent_client::ApprovalScopeSnapshot;
use zen_agent_presentation::{
    ApprovalBlock, BlockId, BlockMeta, CollapsePosture, PresentationField, Sensitivity,
};
use zen_agent_tui_app::app::{
    reduce, Action, AppNoticeCode, AppState, ApprovalAction, ApprovalChoice, ApprovalDecision,
    ApprovalEventKind, ApprovalEventUpdate, ApprovalPosture, ComposerAction, ConfirmationAction,
    NavigationAction, OverlayKind, ProjectedServiceBatch, ServiceAction, SessionAction,
    SubmitDisposition, TerminalAction, WatchMode,
};
use zen_agent_tui_app::effect::{EffectCompletion, EffectKind, EffectResult, LoadedApproval};
use zen_agent_tui_app::input::ActionRegistry;
use zen_agent_tui_app::layout::{ChatLayout, LayoutContext};
use zen_agent_tui_app::runtime::{
    classify_safe_runtime_event, ScopedServiceBatch, SequenceOutcome, SequenceProcessor,
};
use zen_agent_tui_app::terminal::{BorderSet, TerminalCapabilities};
use zen_agent_tui_app::theme::{ColorDepth, Theme};
use zen_agent_tui_app::widgets::{render_shell_regions, RenderContext};

const REQUEST_ID: &str = "approval-request-raw-42";
const SECRET: &str = "api_key=secret-must-not-render";

fn meta(id: &str) -> BlockMeta {
    BlockMeta {
        id: BlockId(id.to_owned()),
        revision: 1,
        stream_key: None,
        sequence_no: Some(1),
        occurred_at: None,
        sensitivity: Sensitivity::OperatorSafe,
        collapse: CollapsePosture::Expanded,
    }
}

fn safe_approval() -> ApprovalBlock {
    ApprovalBlock {
        meta: meta("approval"),
        request_digest: "safe-digest".to_owned(),
        state: "PENDING".to_owned(),
        summary: "action=shell | target=cargo test".to_owned(),
        reason_code: Some("workspace command".to_owned()),
        fields: vec![PresentationField {
            key: "target",
            value: "cargo test".to_owned(),
        }],
    }
}

fn thin_approval() -> ApprovalBlock {
    ApprovalBlock {
        meta: meta("approval-thin"),
        request_digest: "thin-submit-digest".to_owned(),
        state: "PENDING".to_owned(),
        summary: "action= | target=".to_owned(),
        reason_code: None,
        fields: vec![
            PresentationField {
                key: "action",
                value: String::new(),
            },
            PresentationField {
                key: "target_kind",
                value: "action".to_owned(),
            },
            PresentationField {
                key: "target",
                value: String::new(),
            },
        ],
    }
}

fn selected_state() -> AppState {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 100,
            height: 28,
        }),
    );
    state.session.selected_session_id = Some("session-1".to_owned());
    state
}

fn required_runtime_event() -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 1,
        event_type: "ApprovalRequired".to_owned(),
        payload_json: format!(
            r#"{{"approval_request_id":"{REQUEST_ID}","task_id":"task-1","session_id":"session-1","approval_state":"PENDING","requested_action":"native.shell.run","reason":"review","command":"cargo test","path":null,"workspace_root":"E:/taiyi-soft/zen-agent","authorization_root":"E:/taiyi-soft/zen-agent","working_directory":"E:/taiyi-soft/zen-agent","sandbox_profile_name":"WORKSPACE_SHELL","estimated_tool_units":1,"risk_reason":"workspace command","pattern_key":"","operator_explanation":"{SECRET}"}}"#
        ),
        recorded_at: "2026-08-09T00:00:00Z".to_owned(),
        requested_after_sequence_no: 0,
        latest_sequence_no: 1,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    }
}

fn apply_required(state: &mut AppState) {
    let scope = state.effect_scope();
    let mut processor = SequenceProcessor::new(scope.clone(), 0);
    let event = classify_safe_runtime_event(&required_runtime_event());
    let SequenceOutcome::Applied(batch) = processor.push(ScopedServiceBatch {
        effect_id: zen_agent_tui_app::effect::EffectId(1),
        scope,
        session_id: "session-1".to_owned(),
        effective_mode: WatchMode::Stream,
        notice_code: None,
        events: vec![event],
    }) else {
        panic!("required approval should project");
    };
    reduce(state, Action::Service(ServiceAction::EventsApplied(batch)));
}

fn rendered_text(state: &AppState) -> String {
    rendered_text_at(state, 100, 28)
}

fn rendered_text_at(state: &AppState, width: u16, height: u16) -> String {
    let layout = ChatLayout::compute(
        Rect::new(0, 0, width, height),
        &LayoutContext {
            overlay: state.overlay.map(|overlay| overlay.kind),
        },
    );
    let registry = ActionRegistry;
    let context = RenderContext {
        capabilities: TerminalCapabilities {
            stdout_is_terminal: true,
            unicode: false,
            border_set: BorderSet::Ascii,
            color_depth: ColorDepth::NoColor,
        },
        theme: Theme::default_dark(),
        registry: &registry,
        workspace_label: "workspace",
        endpoint_label: "endpoint",
    };
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
    terminal
        .draw(|frame| render_shell_regions(frame, state, &layout, &context))
        .expect("draw");
    terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect()
}

#[test]
fn shell_approve_requires_entire_command_visible_after_resize() {
    let mut state = selected_state();
    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 80,
            height: 24,
        }),
    );
    apply_required(&mut state);
    let command = format!(
        "printf '{}' | python3 guess_number.py ENDMARKER",
        "1\\n".repeat(15)
    );
    let approval = state.approval.as_mut().expect("approval overlay");
    approval.block.meta.sensitivity = Sensitivity::RestrictedOmitted;
    approval.block.summary = format!(
        "action=native.shell.run | target=bound sandbox operation {}",
        "a".repeat(120)
    );
    approval.block.fields = vec![
        PresentationField {
            key: "action",
            value: "native.shell.run".to_owned(),
        },
        PresentationField {
            key: "command_reviewable",
            value: "true".to_owned(),
        },
        PresentationField {
            key: "command",
            value: command,
        },
    ];
    approval
        .block
        .fields
        .extend((0..20).map(|index| PresentationField {
            key: "detail",
            value: format!("field-{index}"),
        }));

    let visible = rendered_text_at(&state, 80, 24);
    assert!(
        visible.contains("command: printf"),
        "command start: {visible}"
    );
    assert!(visible.contains("ENDMARKER"), "command end: {visible}");
    assert!(visible.contains("Approve"), "approve choice: {visible}");

    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 40,
            height: 10,
        }),
    );
    let clipped = rendered_text_at(&state, 40, 10);
    assert!(!clipped.contains("Approve"), "small overlay: {clipped}");
    state.approval.as_mut().expect("approval overlay").selected = ApprovalChoice::Approve;
    let submitted = reduce(&mut state, Action::Approval(ApprovalAction::Submit));
    assert!(
        submitted.effects.is_empty(),
        "clipped command must not approve"
    );
}

#[test]
fn approval_choices_stay_visible_when_details_overflow() {
    let mut state = AppState::default();
    let selected = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let load = selected
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
        .expect("load effect");
    let mut block = safe_approval();
    block.fields.extend((0..40).map(|index| PresentationField {
        key: "detail",
        value: format!("field-{index}"),
    }));
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 0,
                pending_approval: Some(LoadedApproval {
                    approval_request_id: REQUEST_ID.to_owned(),
                    block,
                    legal_scopes: vec![ApprovalScopeSnapshot::Once],
                    reusable_approval_allowed: false,
                }),
            },
        }),
    );
    let layout = ChatLayout::compute(
        Rect::new(0, 0, 80, 16),
        &LayoutContext {
            overlay: state.overlay.map(|overlay| overlay.kind),
        },
    );
    let registry = ActionRegistry;
    let context = RenderContext {
        capabilities: TerminalCapabilities {
            stdout_is_terminal: true,
            unicode: false,
            border_set: BorderSet::Ascii,
            color_depth: ColorDepth::NoColor,
        },
        theme: Theme::default_dark(),
        registry: &registry,
        workspace_label: "workspace",
        endpoint_label: "endpoint",
    };
    let mut terminal = Terminal::new(TestBackend::new(80, 16)).expect("terminal");
    terminal
        .draw(|frame| render_shell_regions(frame, &state, &layout, &context))
        .expect("draw");
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(
        text.contains("Approve") && text.contains("Deny") && text.contains("Cancel"),
        "choice row must stay on screen when approval details overflow, got {text}"
    );
}

#[test]
fn approval_required_opens_typed_overlay_with_safe_fields_only() {
    let mut state = selected_state();
    apply_required(&mut state);

    assert_eq!(
        state.overlay.map(|overlay| overlay.kind),
        Some(OverlayKind::Approval)
    );
    assert!(matches!(
        state.approval.as_ref().map(|ui| ui.posture),
        Some(ApprovalPosture::AwaitingDecision)
    ));
    let frame = rendered_text(&state);
    assert!(frame.contains("Approval required"));
    assert!(frame.contains("cargo test"));
    assert!(frame.contains("workspace command"));
    assert!(!frame.contains(REQUEST_ID));
    assert!(!frame.contains(SECRET));
}

#[test]
fn loaded_pending_approval_restores_typed_overlay() {
    let mut state = AppState::default();
    let selected = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let load = selected
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
        .expect("load effect");

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 0,
                pending_approval: Some(LoadedApproval {
                    approval_request_id: REQUEST_ID.to_owned(),
                    block: safe_approval(),
                    legal_scopes: vec![ApprovalScopeSnapshot::Once],
                    reusable_approval_allowed: false,
                }),
            },
        }),
    );

    assert_eq!(
        state.overlay.map(|overlay| overlay.kind),
        Some(OverlayKind::Approval)
    );
    assert_eq!(
        state.approval.as_ref().map(|ui| &ui.block),
        Some(&safe_approval())
    );
}

#[test]
fn session_program_approval_defaults_to_session_without_relaxing_shell_once_review() {
    let mut state = AppState::default();
    let load = reduce(&mut state, Action::Session(SessionAction::Select("session-1".into())))
        .effects.into_iter().find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. })).unwrap();
    let mut block = safe_approval();
    block.fields = [
        ("action", "native.shell.run"), ("operation_family", "session_container_program"),
        ("backend", "docker"), ("risks", "process_execute"),
        ("requested_scope", "session"), ("reusable_scope", "session envelope: native.shell.run"),
    ].into_iter().map(|(key, value)| PresentationField { key, value: value.into() }).collect();
    reduce(&mut state, Action::EffectCompleted(EffectCompletion {
        id: load.id, scope: load.scope,
        result: EffectResult::SessionLoaded {
            session_id: "session-1".into(), blocks: vec![], applied_sequence: 0,
            pending_approval: Some(LoadedApproval {
                approval_request_id: REQUEST_ID.into(), block,
                legal_scopes: vec![ApprovalScopeSnapshot::Once, ApprovalScopeSnapshot::Session],
                reusable_approval_allowed: true,
            }),
        },
    }));
    assert_eq!(state.approval.as_ref().unwrap().selected_scope, ApprovalScopeSnapshot::Session);
    reduce(&mut state, Action::Approval(ApprovalAction::MoveScopePrevious));
    assert!(reduce(&mut state, Action::Approval(ApprovalAction::Submit)).effects.is_empty());
    reduce(&mut state, Action::Approval(ApprovalAction::MoveScopeNext));
    let submitted = reduce(&mut state, Action::Approval(ApprovalAction::Submit));
    assert!(matches!(submitted.effects[0].kind,
        EffectKind::RespondApproval { approval_scope: ApprovalScopeSnapshot::Session, .. }));
}

#[test]
fn scoped_approval_starts_once_navigates_only_legal_reuse_and_submits_selected_scope() {
    let mut state = AppState::default();
    let selected = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let load = selected
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
        .expect("load effect");
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 0,
                pending_approval: Some(LoadedApproval {
                    approval_request_id: REQUEST_ID.to_owned(),
                    block: safe_approval(),
                    legal_scopes: vec![
                        ApprovalScopeSnapshot::Once,
                        ApprovalScopeSnapshot::ExactRule,
                        ApprovalScopeSnapshot::Unknown(91),
                    ],
                    reusable_approval_allowed: true,
                }),
            },
        }),
    );

    let approval = state.approval.as_ref().expect("approval overlay");
    assert_eq!(approval.selected_scope, ApprovalScopeSnapshot::Once);
    assert_eq!(
        approval.legal_scopes,
        vec![
            ApprovalScopeSnapshot::Once,
            ApprovalScopeSnapshot::ExactRule
        ]
    );

    let duplicate_watch = ProjectedServiceBatch {
        scope: state.effect_scope(),
        session_id: "session-1".to_owned(),
        through_sequence: 1,
        conversation: Vec::new(),
        stream_postures: Vec::new(),
        task: None,
        tool: None,
        approval: Some(safe_approval()),
        error: None,
        execution_todo: None,
        approval_event: Some(ApprovalEventUpdate {
            request_id: REQUEST_ID.to_owned(),
            kind: ApprovalEventKind::Required,
        }),
    };
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(duplicate_watch)),
    );
    assert_eq!(
        state.approval.as_ref().unwrap().legal_scopes,
        vec![
            ApprovalScopeSnapshot::Once,
            ApprovalScopeSnapshot::ExactRule
        ]
    );

    reduce(&mut state, Action::Approval(ApprovalAction::MoveScopeNext));
    assert_eq!(
        state.approval.as_ref().unwrap().selected_scope,
        ApprovalScopeSnapshot::ExactRule
    );
    let submitted = reduce(&mut state, Action::Approval(ApprovalAction::Submit));
    assert!(matches!(
        &submitted.effects[0].kind,
        EffectKind::RespondApproval {
            approval_scope: ApprovalScopeSnapshot::ExactRule,
            ..
        }
    ));
    let frame = rendered_text(&state);
    assert!(frame.contains("scope: exact_rule"));
    assert!(!frame.contains("unknown(91)"));

    let effect = submitted.effects.into_iter().next().unwrap();
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: effect.id,
            scope: effect.scope,
            result: EffectResult::ApprovalResponded {
                session_id: "session-1".to_owned(),
                approval_request_id: REQUEST_ID.to_owned(),
                decision: ApprovalDecision::Approve,
                effective_scope: ApprovalScopeSnapshot::ExactRule,
                blocks: Vec::new(),
                applied_sequence: 1,
            },
        }),
    );
    assert_eq!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::ApprovalExactRuleApplied)
    );
}

#[test]
fn remote_high_risk_or_unknown_metadata_keeps_tui_once_only() {
    let mut state = AppState::default();
    let selected = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let load = selected
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
        .expect("load effect");
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 0,
                pending_approval: Some(LoadedApproval {
                    approval_request_id: REQUEST_ID.to_owned(),
                    block: safe_approval(),
                    legal_scopes: vec![
                        ApprovalScopeSnapshot::Once,
                        ApprovalScopeSnapshot::Session,
                        ApprovalScopeSnapshot::Unknown(92),
                    ],
                    reusable_approval_allowed: false,
                }),
            },
        }),
    );

    reduce(&mut state, Action::Approval(ApprovalAction::MoveScopeNext));
    let approval = state.approval.as_ref().unwrap();
    assert_eq!(approval.legal_scopes, vec![ApprovalScopeSnapshot::Once]);
    assert_eq!(approval.selected_scope, ApprovalScopeSnapshot::Once);
}

#[test]
fn approval_overlay_captures_navigation_and_composer_input() {
    let mut state = selected_state();
    apply_required(&mut state);
    let composer_before = state.composer.clone();
    let viewport_before = state.conversation.scrollback.viewport.clone();

    for action in [
        Action::Composer(ComposerAction::Paste("blocked".to_owned())),
        Action::Chat(zen_agent_tui_app::app::ChatAction::ScrollBy(8)),
        Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Context)),
    ] {
        let reduction = reduce(&mut state, action);
        assert!(!reduction.state_changed);
        assert!(reduction.effects.is_empty());
        assert_eq!(state.composer, composer_before);
        assert_eq!(state.conversation.scrollback.viewport, viewport_before);
        assert_eq!(
            state.overlay.map(|overlay| overlay.kind),
            Some(OverlayKind::Approval)
        );
    }
}

#[test]
fn pending_submit_rejects_duplicate_decision() {
    let mut state = selected_state();
    apply_required(&mut state);

    let first = reduce(&mut state, Action::Approval(ApprovalAction::Submit));
    let second = reduce(&mut state, Action::Approval(ApprovalAction::Submit));

    assert_eq!(first.effects.len(), 1);
    assert!(matches!(
        &first.effects[0].kind,
        EffectKind::RespondApproval { approval_request_id, decision, .. }
            if approval_request_id == REQUEST_ID && *decision == ApprovalDecision::Approve
    ));
    assert!(second.effects.is_empty());
}

#[test]
fn cancel_closes_overlay_without_sending_decision() {
    let mut state = selected_state();
    apply_required(&mut state);

    let cancelled = reduce(&mut state, Action::Approval(ApprovalAction::Cancel));
    assert!(cancelled.effects.is_empty());
    assert!(state.approval.is_none());
    assert!(state.overlay.is_none());

    reduce(&mut state, Action::Approval(ApprovalAction::Open));
    assert!(
        state.approval.is_some(),
        "retained correlation can reopen overlay"
    );
}

#[test]
fn session_switch_requires_explicit_abandon_confirmation() {
    let mut state = selected_state();
    apply_required(&mut state);
    let generation = state.session.generation;

    let requested = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-2".to_owned())),
    );
    assert!(requested.effects.is_empty());
    assert_eq!(
        state.session.selected_session_id.as_deref(),
        Some("session-1")
    );
    assert_eq!(state.session.generation, generation);
    assert_eq!(
        state.overlay.map(|overlay| overlay.kind),
        Some(OverlayKind::Confirmation)
    );

    let confirmed = reduce(
        &mut state,
        Action::Confirmation(ConfirmationAction::Confirm),
    );
    assert_eq!(
        state.session.selected_session_id.as_deref(),
        Some("session-2")
    );
    assert_eq!(state.session.generation, generation + 1);
    assert_eq!(confirmed.effects.len(), 2);
}

#[test]
fn confirmation_cancel_restores_approval_layer() {
    let mut state = selected_state();
    apply_required(&mut state);
    reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-2".to_owned())),
    );

    let cancelled = reduce(&mut state, Action::Confirmation(ConfirmationAction::Cancel));

    assert!(cancelled.effects.is_empty());
    assert_eq!(
        state.session.selected_session_id.as_deref(),
        Some("session-1")
    );
    assert_eq!(
        state.overlay.map(|overlay| overlay.kind),
        Some(OverlayKind::Approval)
    );
    assert!(state.approval.is_some());
}

fn resolved_batch(state: &AppState, request_id: &str, sequence: u64) -> ProjectedServiceBatch {
    ProjectedServiceBatch {
        scope: state.effect_scope(),
        session_id: "session-1".to_owned(),
        through_sequence: sequence,
        conversation: Vec::new(),
        stream_postures: Vec::new(),
        task: None,
        tool: None,
        approval: None,
        error: None,
        execution_todo: None,
        approval_event: Some(ApprovalEventUpdate {
            request_id: request_id.to_owned(),
            kind: ApprovalEventKind::Resolved,
        }),
    }
}

#[test]
fn resolved_event_clears_matching_pending_approval_only() {
    let mut state = selected_state();
    apply_required(&mut state);
    let approval_before = state.approval.clone();

    let wrong = resolved_batch(&state, "other-request", 2);
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(wrong)),
    );
    assert_eq!(state.approval, approval_before);

    let matching = resolved_batch(&state, REQUEST_ID, 3);
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(matching)),
    );
    assert!(state.approval.is_none());
    assert!(state.overlay.is_none());
    assert!(state.validate().is_ok());
}

#[test]
fn waiting_approval_reconcile_installs_live_approval_overlay() {
    let mut state = selected_state();
    state.composer.buffer = "项目如何配置mcp".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    let submit = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    )
    .effects
    .into_iter()
    .next()
    .expect("submit");

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: submit.id,
            scope: submit.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 7,
                disposition: SubmitDisposition::WaitingApproval,
                pending_approval: Some(LoadedApproval {
                    approval_request_id: REQUEST_ID.to_owned(),
                    block: safe_approval(),
                    legal_scopes: vec![ApprovalScopeSnapshot::Once],
                    reusable_approval_allowed: false,
                }),
            },
        }),
    );

    assert_eq!(
        state.overlay.map(|overlay| overlay.kind),
        Some(OverlayKind::Approval)
    );
    assert_eq!(
        state
            .approval
            .as_ref()
            .map(|approval| approval.block.request_digest.as_str()),
        Some("safe-digest")
    );
    assert_eq!(
        state.approval.as_ref().map(|approval| approval.posture),
        Some(ApprovalPosture::AwaitingDecision)
    );
    assert_ne!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::ApprovalRequiresLegacy)
    );
    let text = rendered_text(&state);
    assert!(
        text.contains("Approval required"),
        "live submit must render the approval layer, got {text}"
    );
    assert!(state.validate().is_ok());
}

#[test]
fn stored_shell_approval_without_command_cannot_be_approved() {
    let mut state = selected_state();
    let scope = state.effect_scope();
    let mut processor = SequenceProcessor::new(scope.clone(), 0);
    let event = classify_safe_runtime_event(&RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 1,
        event_type: "ApprovalRequired".to_owned(),
        payload_json: format!(
            r#"{{"approval_request_id":"{REQUEST_ID}","task_id":"task-1","session_id":"session-1","approval_state":"PENDING","requested_action":"","reason":"sandbox.opaque_shell","command":null,"path":null,"workspace_root":null,"sandbox_profile_name":"docker","estimated_tool_units":0,"risk_reason":"sandbox.opaque_shell","pattern_key":"","operator_explanation":"native.shell.run"}}"#
        ),
        recorded_at: "2026-09-27T07:20:10Z".to_owned(),
        requested_after_sequence_no: 0,
        latest_sequence_no: 1,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    let SequenceOutcome::Applied(batch) = processor.push(ScopedServiceBatch {
        effect_id: zen_agent_tui_app::effect::EffectId(1),
        scope,
        session_id: "session-1".to_owned(),
        effective_mode: WatchMode::Stream,
        notice_code: None,
        events: vec![event],
    }) else {
        panic!("stored shell approval should project");
    };
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(batch)),
    );
    let text = rendered_text(&state);
    assert!(
        text.contains("native.shell.run"),
        "tool name should remain visible: {text}"
    );
    assert!(
        !text.contains("Approve"),
        "missing command must disable approval: {text}"
    );
    assert_eq!(
        state.approval.as_ref().map(|approval| approval.selected),
        Some(ApprovalChoice::Deny)
    );
    state.approval.as_mut().expect("approval overlay").selected = ApprovalChoice::Approve;
    let submitted = reduce(&mut state, Action::Approval(ApprovalAction::Submit));
    assert!(submitted.effects.is_empty());
}

#[test]
fn uninformed_waiting_approval_defaults_to_deny_and_rejects_approve() {
    let mut state = selected_state();
    state.composer.buffer = "项目如何配置mcp".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    let submit = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    )
    .effects
    .into_iter()
    .next()
    .expect("submit");

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: submit.id,
            scope: submit.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 7,
                disposition: SubmitDisposition::WaitingApproval,
                pending_approval: Some(LoadedApproval {
                    approval_request_id: REQUEST_ID.to_owned(),
                    block: thin_approval(),
                    legal_scopes: vec![ApprovalScopeSnapshot::Once],
                    reusable_approval_allowed: false,
                }),
            },
        }),
    );

    assert_eq!(
        state.approval.as_ref().map(|approval| approval.selected),
        Some(ApprovalChoice::Deny)
    );
    let text = rendered_text(&state);
    assert!(
        !text.contains("Approve"),
        "uninformed overlay must not offer Approve, got {text}"
    );

    state.approval.as_mut().expect("overlay").selected = ApprovalChoice::Approve;
    let submitted = reduce(&mut state, Action::Approval(ApprovalAction::Submit));
    assert!(
        submitted.effects.is_empty(),
        "Approve must stay disabled without action/target"
    );
    assert_eq!(
        state.approval.as_ref().map(|approval| approval.posture),
        Some(ApprovalPosture::AwaitingDecision)
    );
    assert!(state.validate().is_ok());
}

#[test]
fn waiting_approval_reconcile_keeps_watch_overlay_for_same_request() {
    let mut state = selected_state();
    state.composer.buffer = "项目如何配置mcp".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    let submit = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    )
    .effects
    .into_iter()
    .next()
    .expect("submit");
    apply_required(&mut state);
    let watch = state.approval.as_ref().expect("watch overlay");
    let watch_digest = watch.block.request_digest.clone();
    let watch_summary = watch.block.summary.clone();
    state.approval.as_mut().expect("watch overlay").selected = ApprovalChoice::Deny;

    let mut thin = safe_approval();
    thin.request_digest = "thin-submit-digest".to_owned();
    thin.summary = "action= | target=".to_owned();
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: submit.id,
            scope: submit.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 7,
                disposition: SubmitDisposition::WaitingApproval,
                pending_approval: Some(LoadedApproval {
                    approval_request_id: REQUEST_ID.to_owned(),
                    block: thin,
                    legal_scopes: vec![ApprovalScopeSnapshot::Once, ApprovalScopeSnapshot::Session],
                    reusable_approval_allowed: true,
                }),
            },
        }),
    );

    let approval = state.approval.as_ref().expect("overlay kept");
    assert_eq!(approval.block.request_digest, watch_digest);
    assert_eq!(approval.block.summary, watch_summary);
    assert_ne!(approval.block.request_digest, "thin-submit-digest");
    assert_eq!(approval.selected, ApprovalChoice::Deny);
    assert_eq!(
        approval.legal_scopes,
        vec![ApprovalScopeSnapshot::Once, ApprovalScopeSnapshot::Session]
    );
    assert_eq!(
        state.overlay.map(|overlay| overlay.kind),
        Some(OverlayKind::Approval)
    );
    assert!(state.validate().is_ok());
}

#[test]
fn waiting_approval_reconcile_without_pending_keeps_watch_overlay_and_skips_legacy_notice() {
    let mut state = selected_state();
    state.composer.buffer = "项目如何配置mcp".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    let submit = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    )
    .effects
    .into_iter()
    .next()
    .expect("submit");
    apply_required(&mut state);

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: submit.id,
            scope: submit.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 7,
                disposition: SubmitDisposition::WaitingApproval,
                pending_approval: None,
            },
        }),
    );

    assert!(state.approval.is_some());
    assert_eq!(
        state.overlay.map(|overlay| overlay.kind),
        Some(OverlayKind::Approval)
    );
    assert_ne!(
        state.notifications.back().map(|notice| notice.code),
        Some(AppNoticeCode::ApprovalRequiresLegacy)
    );
    assert!(state.validate().is_ok());
}

#[test]
fn thin_submit_overlay_upgrades_when_informed_approval_event_arrives() {
    let mut state = selected_state();
    state.composer.buffer = "请运行测试guess_number.py".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    let submit = reduce(
        &mut state,
        Action::Composer(ComposerAction::Submit { skills: Vec::new() }),
    )
    .effects
    .into_iter()
    .next()
    .expect("submit");

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: submit.id,
            scope: submit.scope,
            result: EffectResult::SubmitReconciled {
                session_id: "session-1".to_owned(),
                blocks: Vec::new(),
                applied_sequence: 7,
                disposition: SubmitDisposition::WaitingApproval,
                pending_approval: Some(LoadedApproval {
                    approval_request_id: REQUEST_ID.to_owned(),
                    block: thin_approval(),
                    legal_scopes: vec![ApprovalScopeSnapshot::Once],
                    reusable_approval_allowed: false,
                }),
            },
        }),
    );
    assert!(
        !rendered_text(&state).contains("Approve"),
        "thin submit overlay must start without Approve"
    );

    apply_required(&mut state);
    let text = rendered_text(&state);
    assert!(
        text.contains("Approve") && text.contains("native.shell.run"),
        "informed ApprovalRequired must upgrade the thin overlay, got {text}"
    );
    assert_eq!(
        state.approval.as_ref().map(|approval| approval.selected),
        Some(ApprovalChoice::Approve)
    );
    let submitted = reduce(&mut state, Action::Approval(ApprovalAction::Submit));
    assert!(
        submitted
            .effects
            .iter()
            .any(|effect| matches!(effect.kind, EffectKind::RespondApproval { .. })),
        "upgraded overlay must submit Approve"
    );
}

#[test]
fn daily_skill_review_is_cleared_when_tool_approval_arrives() {
    use zen_agent_tui_app::app::{SkillReviewAction, SkillReviewState};
    let mut state = selected_state();
    state.skill_review = Some(SkillReviewState {
        scope: state.effect_scope(),
        skill_name: "skill.demo".into(),
        snapshot: None,
        in_flight: None,
        submitting: false,
        scroll: 0,
    });
    apply_required(&mut state);
    assert!(state.approval.is_some());
    assert!(state.skill_review.is_none());
    assert!(
        reduce(&mut state, Action::SkillReview(SkillReviewAction::Confirm))
            .effects
            .is_empty()
    );
}
