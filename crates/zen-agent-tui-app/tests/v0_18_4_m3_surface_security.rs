use std::fs;
use std::path::{Path, PathBuf};

use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;
use zen_agent_client::RuntimeToolCompletionSnapshot;
use zen_agent_presentation::{
    project_runtime_tool_completion, PresentationBlock, ProjectionSession,
};
use zen_agent_tui_app::app::{
    AppState, ConnectionState, ConversationBlock, FocusTarget, Route, SessionSummary,
};
use zen_agent_tui_app::input::ActionRegistry;
use zen_agent_tui_app::layout::{ChatLayout, LayoutContext};
use zen_agent_tui_app::terminal::{BorderSet, TerminalCapabilities};
use zen_agent_tui_app::theme::{ColorDepth, Theme};
use zen_agent_tui_app::widgets::{render_shell_regions, RenderContext};

const SENTINELS: [&str; 5] = [
    "M3_RAW_TOOL_SECRET",
    "M3_API_SECRET",
    "M3_BEARER_SECRET",
    "M3_UNKNOWN_PAYLOAD",
    "M3_COPY_EXPORT_SECRET",
];

fn assert_safe(surface: &str) {
    for sentinel in SENTINELS {
        assert!(!surface.contains(sentinel), "secret leaked: {sentinel}");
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

fn render_frame(state: &AppState) -> String {
    let layout = ChatLayout::compute(Rect::new(0, 0, 100, 30), &LayoutContext { overlay: None });
    let mut prepared = state.clone();
    let (width, height) = layout
        .conversation
        .map(|area| (area.width.saturating_sub(2), area.height.saturating_sub(2)))
        .unwrap_or_default();
    prepared
        .conversation
        .scrollback
        .set_render_profile(Theme::default_dark().id(), capabilities().color_depth);
    prepared.conversation.scrollback.resize(width, height);
    let registry = ActionRegistry;
    let context = RenderContext {
        capabilities: capabilities(),
        theme: Theme::default_dark(),
        registry: &registry,
        workspace_label: "current",
        endpoint_label: "local service",
    };
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| render_shell_regions(frame, &prepared, &layout, &context))
        .expect("draw frame");
    let buffer = terminal.backend().buffer();
    let width = usize::from(buffer.area.width);
    buffer
        .content()
        .chunks(width)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn completed_tool_result_is_safe_in_state_frame_and_copy_export() {
    let completion = RuntimeToolCompletionSnapshot {
        tool_call_id: "tool-1".to_owned(),
        task_id: "task-1".to_owned(),
        tool_name: "native.fs.read".to_owned(),
        outcome: "SUCCEEDED".to_owned(),
        output_text: concat!(
            "M3_RAW_TOOL_SECRET api_key=M3_API_SECRET ",
            "Bearer M3_BEARER_SECRET M3_UNKNOWN_PAYLOAD ",
            "M3_COPY_EXPORT_SECRET \u{001b}[31m\u{0000}"
        )
        .to_owned(),
    };
    let mut projection = ProjectionSession::new("m3-surface-security");
    let document = project_runtime_tool_completion(&completion, &mut projection);
    let tool = document
        .blocks
        .into_iter()
        .find_map(|block| match block {
            PresentationBlock::ToolResult(block) => Some(ConversationBlock::ToolResult(block)),
            _ => None,
        })
        .expect("tool result block");

    let mut state = AppState::default();
    state.route = Route::Chat;
    state.focus = FocusTarget::Conversation;
    state.connection = ConnectionState::Connected;
    state.session.selected_session_id = Some("session-1".to_owned());
    state.session.summaries = vec![SessionSummary {
        session_id: "session-1".to_owned(),
        title: "safe title".to_owned(),
    }];
    state
        .conversation
        .scrollback
        .replace_all(vec![tool.clone()]);

    assert_safe(&format!("{state:?}"));
    assert_safe(&render_frame(&state));
    assert_safe(tool.safe_text());
}

fn append_rust_sources(root: &Path, output: &mut Vec<(PathBuf, String)>) {
    for entry in fs::read_dir(root).expect("read source directory") {
        let path = entry.expect("source entry").path();
        if path.is_dir() {
            append_rust_sources(&path, output);
        } else if path.extension().and_then(|value| value.to_str()) == Some("rs") {
            let source = fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
            output.push((path, source));
        }
    }
}

#[test]
fn production_source_rejects_raw_payload_legacy_and_dependency_inversion() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let cli_output = fs::read_to_string(workspace.join("bins/zen-agent-cli/src/output/mod.rs"))
        .expect("CLI output source");
    for forbidden in [
        "tool_result_legacy",
        "event.payload_json.clone()",
        "format_runtime_event_line_legacy",
    ] {
        assert!(!cli_output.contains(forbidden), "CLI contains {forbidden}");
    }

    let mut tui_sources = Vec::new();
    append_rust_sources(
        &workspace.join("crates/zen-agent-tui-app/src"),
        &mut tui_sources,
    );
    assert!(!tui_sources.is_empty());
    for (path, source) in &tui_sources {
        for forbidden in [
            "zen_agent_service",
            "zen_agent_adapters",
            "zen_agent_proto",
            "zen_agent_cli::",
            "tool_result_legacy",
            "raw_tool_result",
            "payload_json",
            "std::process::Command",
            "tokio::process::Command",
        ] {
            assert!(
                !source.contains(forbidden),
                "{} contains {forbidden}",
                path.display()
            );
        }
    }

    let cli_manifest =
        fs::read_to_string(workspace.join("bins/zen-agent-cli/Cargo.toml")).expect("CLI manifest");
    let tui_manifest =
        fs::read_to_string(workspace.join("bins/zen-agent-tui/Cargo.toml")).expect("TUI manifest");
    assert!(cli_manifest.contains("zen-agent-tui ="));
    assert!(!tui_manifest.contains("zen-agent-cli ="));
    assert!(!tui_manifest.contains("zen-agent-service ="));
    assert!(!tui_manifest.contains("zen-agent-adapters ="));
}
