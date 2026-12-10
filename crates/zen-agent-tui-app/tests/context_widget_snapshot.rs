use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;
use zen_agent_client::snapshots::RuntimeEventSnapshot;
use zen_agent_presentation::{
    ApprovalBlock, BlockId, BlockMeta, CollapsePosture, ErrorBlock, PresentationField, Sensitivity,
    TaskStatusBlock, ToolCallBlock,
};
use zen_agent_tui_app::app::{
    reduce, Action, AppState, ComposerAction, ConversationBlock, FocusTarget, Overlay, OverlayKind,
    ProjectedServiceBatch, ServiceAction, SkillSummary, WatchMode,
};
use zen_agent_tui_app::effect::{EffectId, EffectScope};
use zen_agent_tui_app::input::ActionRegistry;
use zen_agent_tui_app::layout::{ChatLayout, LayoutContext};
use zen_agent_tui_app::runtime::{
    classify_safe_runtime_event, ScopedServiceBatch, SequenceOutcome, SequenceProcessor,
};
use zen_agent_tui_app::terminal::{BorderSet, TerminalCapabilities};
use zen_agent_tui_app::theme::{ColorDepth, Theme};
use zen_agent_tui_app::widgets::{render_shell_regions, RenderContext};

const SECRET: &str = "api_key=sentinel";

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

fn selected_state() -> AppState {
    let mut state = AppState::default();
    state.session.selected_session_id = Some("session-1".to_owned());
    state
}

fn safe_batch(scope: EffectScope, sequence: u64) -> ProjectedServiceBatch {
    let error = ErrorBlock {
        meta: meta("error"),
        code: "SAFE_ERROR".to_owned(),
    };
    ProjectedServiceBatch {
        scope,
        session_id: "session-1".to_owned(),
        through_sequence: sequence,
        conversation: vec![ConversationBlock::Error(error.clone())],
        stream_postures: Vec::new(),
        task: Some(TaskStatusBlock {
            meta: meta("task"),
            task_id: "task-1".to_owned(),
            state: "running".to_owned(),
            fields: Vec::new(),
        }),
        tool: Some(ToolCallBlock {
            meta: meta("tool"),
            tool_name: "shell".to_owned(),
            state: "running".to_owned(),
            summary: "safe".to_owned(),
        }),
        approval: Some(ApprovalBlock {
            meta: meta("approval"),
            request_digest: "digest".to_owned(),
            state: "pending".to_owned(),
            summary: "review".to_owned(),
            reason_code: None,
            fields: Vec::new(),
        }),
        error: Some(error),
        execution_todo: None,
        approval_event: None,
    }
}

#[test]
fn service_batch_projects_task_tool_approval_and_latest_error() {
    let mut state = selected_state();
    let scope = state.effect_scope();
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(safe_batch(scope, 1))),
    );

    assert_eq!(
        state
            .context
            .task
            .as_ref()
            .map(|item| item.task_id.as_str()),
        Some("task-1")
    );
    assert_eq!(
        state
            .context
            .tool
            .as_ref()
            .map(|item| item.tool_name.as_str()),
        Some("shell")
    );
    assert_eq!(
        state
            .context
            .approval
            .as_ref()
            .map(|item| item.summary.as_str()),
        Some("review")
    );
    assert_eq!(
        state.context.error.as_ref().map(|item| item.code.as_str()),
        Some("SAFE_ERROR")
    );
}

#[test]
fn configured_skills_project_as_bounded_safe_rows() {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Composer(ComposerAction::ConfigureSkills(vec![
            "skill.one".to_owned(),
            "skill.two".to_owned(),
        ])),
    );

    assert_eq!(
        state.context.skills,
        vec![
            SkillSummary {
                name: "skill.one".to_owned(),
                state: "configured".to_owned()
            },
            SkillSummary {
                name: "skill.two".to_owned(),
                state: "configured".to_owned()
            },
        ]
    );
}

fn context_rows(mut state: AppState, width: u16) -> Vec<String> {
    if width < 120 {
        state.overlay = Some(Overlay::new(OverlayKind::Context, FocusTarget::Composer));
    }
    let overlay = state.overlay.map(|item| item.kind);
    let layout = ChatLayout::compute(Rect::new(0, 0, width, 28), &LayoutContext { overlay });
    let area = layout.context.expect("context area");
    let registry = ActionRegistry;
    let render_context = RenderContext {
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
    let backend = TestBackend::new(width, 28);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal
        .draw(|frame| render_shell_regions(frame, &state, &layout, &render_context))
        .expect("draw");
    let buffer = terminal.backend().buffer();
    (area.y + 1..area.bottom().saturating_sub(1))
        .filter_map(|y| {
            let row = (area.x + 1..area.right().saturating_sub(1))
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>();
            let row = row.trim_end().to_owned();
            (!row.is_empty()).then_some(row)
        })
        .collect()
}

fn representative_context_state() -> AppState {
    let mut state = selected_state();
    let scope = state.effect_scope();
    reduce(
        &mut state,
        Action::Composer(ComposerAction::ConfigureSkills(vec!["skill".to_owned()])),
    );
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(safe_batch(scope, 1))),
    );
    state
}

#[test]
fn wide_medium_compact_context_snapshots_use_same_rows() {
    let state = representative_context_state();
    let wide = context_rows(state.clone(), 140);
    let medium = context_rows(state.clone(), 100);
    let compact = context_rows(state, 70);

    assert_eq!(wide, medium);
    assert_eq!(medium, compact);
    assert_eq!(
        compact,
        vec![
            "task: task-1 [running]",
            "tool: shell [running] safe",
            "skill: skill [configured]",
            "approval: [pending] review",
            "error: SAFE_ERROR",
        ]
    );
}

#[test]
fn context_shows_task_and_approval_details_without_truncating_long_values() {
    let mut state = representative_context_state();
    state.context.task.as_mut().expect("task").fields = vec![PresentationField {
        key: "from_state",
        value: "EXECUTING".to_owned(),
    }];
    let approval = state.context.approval.as_mut().expect("approval");
    approval.reason_code = Some("SHELL_COMMAND".to_owned());
    approval.fields = vec![PresentationField {
        key: "command",
        value: "python3 guess_number.py --verbose --deterministic".to_owned(),
    }];

    let rendered = context_rows(state, 140)
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(rendered.contains("from_state: EXECUTING"));
    assert!(rendered.contains("reason: SHELL_COMMAND"));
    assert!(rendered.contains("python3 guess_number.py --verbose --deterministic"));
}

#[test]
fn context_scroll_offset_reveals_details_below_the_visible_rows() {
    let mut state = representative_context_state();
    state.context.task.as_mut().expect("task").fields = (0..30)
        .map(|index| PresentationField {
            key: "reason",
            value: format!("VALUE_{index}"),
        })
        .collect();
    state.context.scroll_offset = 1;

    let rendered = context_rows(state, 140).join(" ");
    assert!(!rendered.contains("task: task-1 [running]"));
    assert!(rendered.contains("reason: VALUE_0"));
}

#[test]
fn context_scroll_offset_cannot_scroll_past_all_content() {
    let mut state = representative_context_state();
    state.context.scroll_offset = u16::MAX;

    let rendered = context_rows(state, 140).join(" ");
    assert!(rendered.contains("task: task-1 [running]"));
}

#[test]
fn context_scroll_reaches_the_last_word_wrapped_detail() {
    let mut state = representative_context_state();
    state.context.task.as_mut().expect("task").fields = (0..30)
        .map(|index| PresentationField {
            key: "reason",
            value: format!("abcdefghijklmnopqr stuvwxyzabcdefghij qrstuvwxyzabcdefgh item_{index}"),
        })
        .collect();
    state.context.scroll_offset = u16::MAX;

    let rendered = context_rows(state, 140).join(" ");
    assert!(rendered.contains("item_29"));
}

#[test]
fn stale_batch_cannot_change_context() {
    let mut state = representative_context_state();
    let before = state.clone();
    let stale_scope = EffectScope {
        generation: state.session.generation + 1,
        session_id: Some("session-1".to_owned()),
    };

    let reduction = reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(safe_batch(stale_scope, 2))),
    );

    assert_eq!(state, before);
    assert!(!reduction.state_changed);
}

#[test]
fn context_output_omits_payload_json_and_secret_sentinels() {
    let scope = EffectScope {
        generation: 0,
        session_id: Some("session-1".to_owned()),
    };
    let mut processor = SequenceProcessor::new(scope.clone(), 0);
    let event = classify_safe_runtime_event(&RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 1,
        event_type: "AssistantTurnFailed".to_owned(),
        payload_json: format!(r#"{{"payload_json":"{SECRET}"}}"#),
        recorded_at: "2026-08-09T00:00:00Z".to_owned(),
        requested_after_sequence_no: 0,
        latest_sequence_no: 1,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: true,
    });
    let SequenceOutcome::Applied(batch) = processor.push(ScopedServiceBatch {
        effect_id: EffectId(1),
        scope,
        session_id: "session-1".to_owned(),
        effective_mode: WatchMode::Stream,
        notice_code: None,
        events: vec![event],
    }) else {
        panic!("safe batch should apply");
    };
    assert!(batch
        .conversation
        .iter()
        .all(|block| !block.safe_text().contains(SECRET)));
    assert!(matches!(
        batch.error,
        Some(ErrorBlock { ref code, .. }) if code == "assistant_turn_failed:service_failure"
    ));

    let mut state = selected_state();
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(batch)),
    );
    let frame = context_rows(state, 140)
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(!frame.contains("payload_json"));
    assert!(!frame.contains(SECRET));
    assert!(frame.contains("error: assistant_turn_failed:"));
}
