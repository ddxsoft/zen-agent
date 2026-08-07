use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use zen_agent_client::{RuntimeEventSnapshot, SessionDiagnosticsSnapshot, SessionListItemSnapshot};
use zen_agent_tui::dashboard::{
    handle_dashboard_key, render_dashboard_to_string, render_dashboard_with_panels_to_string,
    DashboardPanels, DashboardState, DashboardTab,
};
use zen_agent_tui::ui::{
    render_interactive_chat_to_string, render_session_diagnostics_to_string, InteractiveChatState,
};

const RAW_PAYLOAD_SENTINEL: &str = "ZEN_RAW_PAYLOAD_SENTINEL_v0_18_0";

fn assert_frame(name: &str, actual: &str, expected: &str) {
    assert_eq!(
        actual, expected,
        "frame mismatch: {name} (len actual={} expected={})",
        actual.len(),
        expected.len()
    );
}

fn session_list_item(
    id: &str,
    state: &str,
    last_activity_at: &str,
    summary: &str,
) -> SessionListItemSnapshot {
    SessionListItemSnapshot {
        session_id: id.to_owned(),
        lifecycle_state: state.to_owned(),
        workspace_id: "bootstrap".to_owned(),
        authorization_root: PathBuf::from("bootstrap"),
        working_directory: PathBuf::from("bootstrap"),
        runtime_event_count: 1,
        last_event_type: Some(summary.to_owned()),
        last_activity_at: last_activity_at.to_owned(),
        title_summary: summary.to_owned(),
    }
}

fn runtime_event(event_type: &str, payload_json: &str) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 7,
        event_type: event_type.to_owned(),
        payload_json: payload_json.to_owned(),
        recorded_at: "2026-08-07T00:00:00Z".to_owned(),
        requested_after_sequence_no: 0,
        latest_sequence_no: 7,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    }
}

#[test]
fn dashboard_default_status_120x32_is_byte_stable() {
    let state = DashboardState::new(
        "http://127.0.0.1:9".to_owned(),
        DashboardTab::Status,
        None,
    );
    let actual = render_dashboard_to_string(&state, 120, 32);
    assert_frame(
        "dashboard_status_120x32",
        &actual,
        include_str!("fixtures/tui_contract/dashboard_status_120x32.frame.txt"),
    );
}

#[test]
fn dashboard_default_status_80x24_is_byte_stable() {
    let state = DashboardState::new(
        "http://127.0.0.1:9".to_owned(),
        DashboardTab::Status,
        None,
    );
    let actual = render_dashboard_to_string(&state, 80, 24);
    assert_frame(
        "dashboard_status_80x24",
        &actual,
        include_str!("fixtures/tui_contract/dashboard_status_80x24.frame.txt"),
    );
}

#[test]
fn dashboard_default_status_60x16_is_byte_stable() {
    let state = DashboardState::new(
        "http://127.0.0.1:9".to_owned(),
        DashboardTab::Status,
        None,
    );
    let actual = render_dashboard_to_string(&state, 60, 16);
    assert_frame(
        "dashboard_status_60x16",
        &actual,
        include_str!("fixtures/tui_contract/dashboard_status_60x16.frame.txt"),
    );
}

#[test]
fn interactive_chat_empty_120x32_is_byte_stable() {
    let state = InteractiveChatState::for_session("session-1".to_owned());
    let actual = render_interactive_chat_to_string(&state, 120, 32);
    assert_frame(
        "interactive_chat_empty_120x32",
        &actual,
        include_str!("fixtures/tui_contract/interactive_chat_empty_120x32.frame.txt"),
    );
}

#[test]
fn interactive_chat_streaming_120x32_is_byte_stable() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    state.transcript_lines = vec!["user: hello".to_owned()];
    state.assistant_stream_text = "streaming reply".to_owned();
    let actual = render_interactive_chat_to_string(&state, 120, 32);
    assert_frame(
        "interactive_chat_streaming_120x32",
        &actual,
        include_str!("fixtures/tui_contract/interactive_chat_streaming_120x32.frame.txt"),
    );
}

#[test]
fn interactive_chat_approval_overlay_120x24_is_byte_stable() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    state.apply_runtime_event(&RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 2,
        event_type: "ApprovalRequired".to_owned(),
        payload_json: r#"{"approval_request_id":"approval-1","task_id":"task-1","requested_action":"native.fs.write","reason":"requires approval","command":null,"path":"guess_number.py","workspace_root":"E:/work","sandbox_profile_name":"WORKSPACE_WRITE","estimated_tool_units":1,"risk_reason":"writes file","pattern_key":"native.fs.write:guess_number.py","operator_explanation":"file write requires approval"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 2,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    let actual = render_interactive_chat_to_string(&state, 120, 24);
    assert_frame(
        "interactive_chat_approval_overlay_120x24",
        &actual,
        include_str!("fixtures/tui_contract/interactive_chat_approval_overlay_120x24.frame.txt"),
    );
}

#[test]
fn dashboard_chat_sidebar_open_120x32_is_byte_stable() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:9".to_owned(),
        DashboardTab::Chat,
        Some("session-1".to_owned()),
    );
    let mut panels = DashboardPanels::operator_m5(Some("session-1".to_owned()), Vec::new());
    panels.apply_chat_session_list(vec![
        session_list_item(
            "session-2",
            "IDLE",
            "2026-07-09T00:02:00Z",
            "AssistantTurnCompleted",
        ),
        session_list_item(
            "session-1",
            "IDLE",
            "2026-07-09T00:01:00Z",
            "SessionStarted",
        ),
    ]);
    let _ = handle_dashboard_key(
        &mut state,
        &mut panels,
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
    );
    let _ = handle_dashboard_key(
        &mut state,
        &mut panels,
        KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
    );
    let actual = render_dashboard_with_panels_to_string(&state, &panels, 120, 32);
    assert_frame(
        "dashboard_chat_sidebar_open_120x32",
        &actual,
        include_str!("fixtures/tui_contract/dashboard_chat_sidebar_open_120x32.frame.txt"),
    );
}

#[test]
fn session_diagnostics_unknown_event_120x30_is_byte_stable() {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.session.session_id = "session-1".to_owned();
    snapshot.session.lifecycle_state = "IDLE".to_owned();
    snapshot.runtime_events = vec![runtime_event(
        "TotallyUnknownEventType",
        &format!(r#"{{"marker":"{RAW_PAYLOAD_SENTINEL}"}}"#),
    )];
    let actual = render_session_diagnostics_to_string(&snapshot, 120, 30);
    let provenance = if actual.contains(RAW_PAYLOAD_SENTINEL) {
        "RAW_FORWARDED"
    } else {
        "OMITTED_OR_TRANSFORMED"
    };
    eprintln!("TUI_UNKNOWN_EVENT_PAYLOAD_PROVENANCE={provenance}");
    assert_frame(
        "session_diagnostics_unknown_event_120x30",
        &actual,
        include_str!("fixtures/tui_contract/session_diagnostics_unknown_event_120x30.frame.txt"),
    );
}

#[test]
fn session_diagnostics_malformed_payload_120x30_is_byte_stable() {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.session.session_id = "session-1".to_owned();
    snapshot.session.lifecycle_state = "IDLE".to_owned();
    snapshot.runtime_events = vec![runtime_event("AssistantDelta", "{")];
    let actual = render_session_diagnostics_to_string(&snapshot, 120, 30);
    assert_frame(
        "session_diagnostics_malformed_payload_120x30",
        &actual,
        include_str!(
            "fixtures/tui_contract/session_diagnostics_malformed_payload_120x30.frame.txt"
        ),
    );
}

mod boundary {
    use quote::ToTokens;
    use syn::visit::Visit;
    use syn::{Expr, ExprCall, ImplItemFn, ItemFn};

    #[derive(Default)]
    struct PayloadParseVisitor {
        relative_path: String,
        enclosing: String,
        hits: Vec<String>,
    }

    impl<'ast> Visit<'ast> for PayloadParseVisitor {
        fn visit_item_fn(&mut self, node: &'ast ItemFn) {
            let previous = std::mem::replace(&mut self.enclosing, node.sig.ident.to_string());
            syn::visit::visit_item_fn(self, node);
            self.enclosing = previous;
        }

        fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
            let previous = std::mem::replace(&mut self.enclosing, node.sig.ident.to_string());
            syn::visit::visit_impl_item_fn(self, node);
            self.enclosing = previous;
        }

        fn visit_expr_call(&mut self, node: &'ast ExprCall) {
            let (is_serde_json, callee) = match node.func.as_ref() {
                Expr::Path(path) => {
                    let first = path.path.segments.first().map(|s| s.ident.to_string());
                    let last = path.path.segments.last().map(|s| s.ident.to_string());
                    (first.as_deref() == Some("serde_json"), last.unwrap_or_default())
                }
                _ => (false, String::new()),
            };
            let args = node.args.to_token_stream().to_string();
            let direct_json_parse =
                is_serde_json && matches!(callee.as_str(), "from_str" | "from_slice");
            if direct_json_parse && args.contains("payload_json") {
                self.hits.push(format!(
                    "{} :: {} :: serde_json::{callee}",
                    self.relative_path, self.enclosing
                ));
            }
            syn::visit::visit_expr_call(self, node);
        }
    }

    fn scan_payload_parses(relative_path: &str) -> Vec<String> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(relative_path);
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
        let file = syn::parse_file(&source)
            .unwrap_or_else(|err| panic!("parse {relative_path}: {err}"));
        let mut visitor = PayloadParseVisitor {
            relative_path: relative_path.to_owned(),
            enclosing: String::new(),
            hits: Vec::new(),
        };
        visitor.visit_file(&file);
        visitor.hits
    }

    fn normalize_lines(raw: &str) -> Vec<String> {
        raw.lines()
            .map(str::trim_end)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn tui_root_responsibilities_match_v0_17_1_baseline() {
        let fixture = include_str!("fixtures/boundary/v0.17.1-tui-responsibilities.txt");
        let lines = normalize_lines(fixture);
        assert!(!lines.is_empty());
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for line in lines {
            let parts: Vec<_> = line.splitn(3, " :: ").collect();
            assert_eq!(parts.len(), 3, "bad responsibility line: {line}");
            let source = std::fs::read_to_string(root.join(parts[0]))
                .unwrap_or_else(|err| panic!("{}: {err}", parts[0]));
            for symbol in parts[2].split(',') {
                let symbol = symbol.trim();
                assert!(
                    source.contains(symbol),
                    "missing `{symbol}` in {}",
                    parts[0]
                );
            }
        }
    }

    #[test]
    fn tui_payload_json_direct_parse_allowlist_has_no_new_locations() {
        let mut observed = Vec::new();
        observed.extend(scan_payload_parses("src/lib.rs"));
        observed.extend(scan_payload_parses("src/ui.rs"));
        observed.extend(scan_payload_parses("src/dashboard/mod.rs"));
        observed.sort();
        let expected = normalize_lines(include_str!(
            "fixtures/boundary/v0.17.1-payload-json-parse-locations.txt"
        ));
        if std::env::var("ZEN_BOUNDARY_WRITE_FIXTURES").ok().as_deref() == Some("1") {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/boundary/v0.17.1-payload-json-parse-locations.txt");
            std::fs::write(&path, format!("{}\n", observed.join("\n")))
                .expect("write payload parse fixture");
            eprintln!("wrote {}", path.display());
            return;
        }
        assert_eq!(
            observed, expected,
            "payload_json parse allowlist drifted; investigate before approving new locations"
        );
    }
}
