use std::fs;
use std::path::Path;

use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;
use zen_agent_client::snapshots::{
    ApprovalRequestSnapshot, SessionDiagnosticsSnapshot, ToolCallSnapshot,
};
use zen_agent_presentation::{
    project_approval, project_safe_session_diagnostics, project_tool_result_shadow, ApprovalBlock,
    PresentationBlock, ProjectionSession,
};
use zen_agent_tui_app::app::{
    AppState, ApprovalChoice, ApprovalPosture, ApprovalUiState, ConnectionState, ConversationBlock,
    FocusTarget, Overlay, OverlayKind, Route, SessionSummary,
};
use zen_agent_tui_app::input::ActionRegistry;
use zen_agent_tui_app::layout::{ChatLayout, LayoutContext};
use zen_agent_tui_app::terminal::{BorderSet, TerminalCapabilities};
use zen_agent_tui_app::theme::{ColorDepth, Theme};
use zen_agent_tui_app::widgets::{render_shell_regions, safe_endpoint_label, RenderContext};

const SENTINELS: [&str; 6] = [
    "M6_PROVIDER_MESSAGE_SECRET",
    "M6_PROVIDER_NOTE_SECRET",
    "M6_TOOL_PAYLOAD_SECRET",
    "M6_APPROVAL_COMMAND_SECRET",
    "M6_COPY_RAW_SECRET",
    "M6_ENDPOINT_SECRET",
];

fn assert_omitted(surface: &str) {
    for sentinel in SENTINELS {
        assert!(
            !surface.contains(sentinel),
            "secret reached safe surface: {sentinel}"
        );
    }
    assert!(!surface.contains('\u{0000}'));
    assert!(!surface.contains('\u{001b}'));
}

fn capabilities() -> TerminalCapabilities {
    TerminalCapabilities {
        stdout_is_terminal: true,
        unicode: true,
        border_set: BorderSet::Unicode,
        color_depth: ColorDepth::Ansi16,
    }
}

fn render_frame(state: &AppState, endpoint_label: &str) -> String {
    let layout = ChatLayout::compute(
        Rect::new(0, 0, 120, 36),
        &LayoutContext {
            overlay: state.overlay.map(|overlay| overlay.kind),
        },
    );
    let mut prepared = state.clone();
    let (inner_width, inner_height) = layout
        .conversation
        .map(|area| (area.width.saturating_sub(2), area.height.saturating_sub(2)))
        .unwrap_or((0, 0));
    prepared
        .conversation
        .scrollback
        .set_render_profile(Theme::default_dark().id(), capabilities().color_depth);
    prepared
        .conversation
        .scrollback
        .resize(inner_width, inner_height);
    let registry = ActionRegistry;
    let context = RenderContext {
        capabilities: capabilities(),
        theme: Theme::default_dark(),
        registry: &registry,
        workspace_label: "current",
        endpoint_label,
    };
    let backend = TestBackend::new(120, 36);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| render_shell_regions(frame, &prepared, &layout, &context))
        .expect("draw");
    let buffer = terminal.backend().buffer();
    let width = usize::from(buffer.area.width);
    buffer
        .content()
        .chunks(width)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn approval_snapshot(command: &str) -> ApprovalRequestSnapshot {
    ApprovalRequestSnapshot {
        approval_request_id: "approval-1".to_owned(),
        task_id: "task-1".to_owned(),
        approval_state: "PENDING".to_owned(),
        requested_action: "run_tool".to_owned(),
        reason: "operator review".to_owned(),
        resolution_note: String::new(),
        command: Some(command.to_owned()),
        path: None,
        workspace_root: Some("/workspace".to_owned()),
        authorization_root: Some("/workspace".to_owned()),
        working_directory: Some("/workspace".to_owned()),
        sandbox_profile_name: "workspace_write".to_owned(),
        estimated_tool_units: 1,
        risk_reason: "low".to_owned(),
        pattern_key: String::new(),
        operator_explanation: String::new(),
        remembered_decision_state: String::new(),
        sandbox_approval: None,
    }
}

#[test]
fn table_driven_sentinels_are_omitted_from_state_frame_and_copy_export() {
    let mut diagnostics = SessionDiagnosticsSnapshot::empty_for_test();
    diagnostics.session.session_id = "session-m6".to_owned();
    diagnostics.session.lifecycle_state = "RUNNING".to_owned();
    diagnostics.session.workspace_id = "workspace-m6".to_owned();
    diagnostics.latest_provider_error_category = Some("http_500".to_owned());
    diagnostics.latest_provider_error_message = Some(SENTINELS[0].to_owned());
    diagnostics.latest_provider_error_note = Some(SENTINELS[1].to_owned());

    let tool_snapshot = ToolCallSnapshot {
        tool_call_id: "tool-1".to_owned(),
        task_id: "task-1".to_owned(),
        tool_name: "shell".to_owned(),
        lifecycle_state: "COMPLETED".to_owned(),
        output_json: format!("prefix-{}-{}", SENTINELS[2], SENTINELS[4]),
    };
    let approval = approval_snapshot(SENTINELS[3]);

    let mut projection = ProjectionSession::new("m6:security");
    let diagnostics_doc = project_safe_session_diagnostics(&diagnostics, &mut projection);
    let tool_doc = project_tool_result_shadow(&tool_snapshot, &mut projection);
    let approval_doc = project_approval(&approval, &mut projection);

    let tool_block = tool_doc
        .blocks
        .into_iter()
        .find_map(|block| match block {
            PresentationBlock::ToolResult(block) => Some(ConversationBlock::ToolResult(block)),
            _ => None,
        })
        .expect("tool result block");
    let approval_typed: ApprovalBlock = approval_doc
        .blocks
        .into_iter()
        .find_map(|block| match block {
            PresentationBlock::Approval(block) => Some(block),
            _ => None,
        })
        .expect("approval block");
    let diagnostics_block = diagnostics_doc
        .blocks
        .iter()
        .find_map(|block| match block {
            PresentationBlock::Diagnostics(block) => {
                Some(ConversationBlock::Diagnostics(block.clone()))
            }
            _ => None,
        })
        .expect("diagnostics block");

    let endpoint_label =
        safe_endpoint_label(&format!("https://api.example.com/?token={}", SENTINELS[5]));

    let mut state = AppState::default();
    state.route = Route::Chat;
    state.focus = FocusTarget::Conversation;
    state.connection = ConnectionState::Connected;
    state.session.selected_session_id = Some("session-m6".to_owned());
    state.session.summaries = vec![SessionSummary {
        session_id: "session-m6".to_owned(),
        title: "safe title".to_owned(),
    }];
    state.overlay = Some(Overlay::new(OverlayKind::Approval, FocusTarget::Composer));
    state.conversation.scrollback.replace_all(vec![
        tool_block.clone(),
        ConversationBlock::Approval(approval_typed.clone()),
        diagnostics_block,
    ]);
    state.approval = Some(ApprovalUiState {
        block: approval_typed.clone(),
        selected: ApprovalChoice::Deny,
        legal_scopes: vec![zen_agent_client::ApprovalScopeSnapshot::Once],
        selected_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
        posture: ApprovalPosture::AwaitingDecision,
    });

    let serialized_state = format!("{state:?}");
    assert_omitted(&serialized_state);

    let frame = render_frame(&state, &endpoint_label);
    assert_omitted(&frame);

    let diagnostics_surface = format!("{diagnostics_doc:?}");
    let copy_export = format!(
        "{}\n{}\n{}\n{diagnostics_surface}",
        tool_block.safe_text(),
        approval_typed.summary,
        endpoint_label
    );
    assert_omitted(&copy_export);

    println!("M6_SECURITY surface=state_frame_copy_export sentinels=6 result=PASS");
}

#[test]
fn source_tree_rejects_forbidden_runtime_and_raw_payload_boundaries() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in fs::read_dir(dir).expect("read src tree") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().and_then(|value| value.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
    walk(&crate_root, &mut files);
    assert!(!files.is_empty());

    let forbidden = [
        "zen_agent_service",
        "zen_agent_app",
        "zen_agent_adapters",
        "zen_agent_proto",
        "payload_json",
        "latest_provider_error_message",
        "raw_tool_result",
        "std::process::Command",
    ];
    for path in &files {
        let relative = path
            .strip_prefix(&crate_root)
            .expect("src-relative")
            .to_string_lossy()
            .replace('\\', "/");
        let source = fs::read_to_string(path).expect("read source");
        for needle in forbidden {
            assert!(
                !source.contains(needle),
                "{relative} contains forbidden {needle}"
            );
        }
        if relative.starts_with("views/") || relative.starts_with("widgets/") {
            assert!(
                !source.contains("zen_agent_client"),
                "{relative} must not import zen_agent_client"
            );
        }
    }

    let executor = fs::read_to_string(crate_root.join("effect/executor.rs")).expect("executor");
    assert!(
        executor.contains("zen_agent_client"),
        "executor remains the typed client boundary"
    );
    println!(
        "M6_SECURITY surface=source_boundary files={} result=PASS",
        files.len()
    );
}
