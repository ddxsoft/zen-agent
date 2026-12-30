mod support;

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

#[derive(Debug, Clone)]
struct CapturedCli {
    exit_code: i32,
    stdout: String,
    stderr: String,
}

#[derive(Debug, Clone)]
struct CliContractCase {
    name: &'static str,
    args: &'static [&'static str],
    stdin: &'static str,
    expected_exit_code: i32,
    expected_stdout: &'static str,
    expected_stderr: &'static str,
    normalize: NormalizeRule,
}

#[derive(Debug, Clone, Copy)]
enum NormalizeRule {
    Exact,
    ReplaceEndpointPort,
}

fn run_zen(args: &[&str], stdin: &str) -> CapturedCli {
    let mut command = Command::new(env!("CARGO_BIN_EXE_zen"));
    command.args(args);
    run_command(command, stdin)
}

fn run_command(mut command: Command, stdin: &str) -> CapturedCli {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn zen");
    {
        let mut handle = child.stdin.take().expect("stdin");
        handle.write_all(stdin.as_bytes()).expect("write stdin");
    }
    let output: Output = child.wait_with_output().expect("wait zen");
    CapturedCli {
        exit_code: output.status.code().unwrap_or(1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn run_zen_with_args(args: &[String], stdin: &str) -> CapturedCli {
    let mut command = Command::new(env!("CARGO_BIN_EXE_zen"));
    command.args(args);
    run_command(command, stdin)
}

fn replace_loopback_ports(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if input[i..].starts_with("127.0.0.1:") {
            out.push_str("127.0.0.1:<PORT>");
            i += "127.0.0.1:".len();
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            continue;
        }
        let ch = input[i..].chars().next().expect("char");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn normalize(text: &str, rule: NormalizeRule) -> String {
    match rule {
        NormalizeRule::Exact => text.to_owned(),
        NormalizeRule::ReplaceEndpointPort => replace_loopback_ports(text),
    }
}

fn assert_case(case: &CliContractCase) {
    let captured = run_zen(case.args, case.stdin);
    assert_eq!(
        captured.exit_code, case.expected_exit_code,
        "{} exit",
        case.name
    );
    assert_eq!(
        normalize(&captured.stdout, case.normalize),
        case.expected_stdout,
        "{} stdout",
        case.name
    );
    assert_eq!(
        normalize(&captured.stderr, case.normalize),
        case.expected_stderr,
        "{} stderr",
        case.name
    );
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli_contract")
}

fn runtime_event(event_type: &str, payload_json: &str) -> zen_agent_client::RuntimeEventSnapshot {
    zen_agent_client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 7,
        event_type: event_type.to_owned(),
        payload_json: payload_json.to_owned(),
        recorded_at: "2026-08-07T00:00:00Z".to_owned(),
        requested_after_sequence_no: 6,
        latest_sequence_no: 7,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    }
}

#[test]
fn subagent_review_shows_real_scope_without_internal_fields() {
    for preset in ["web_research", "readonly", "unknown"] {
        let payload = serde_json::json!({
            "plan_id": "00000000-0000-4000-8000-000000000001",
            "operator_preview": {
                "preset":preset, "title":"inspect\nsource", "model":"demo", "provider":"fixture",
                "task_summary":"Check release notes", "context_chars":42,
                "child_wall_clock_secs":90, "parent_deadline_us":1700000300000000_i64,
                "tools":["native.web.search"], "research_provider":"tavily",
                "research":{"include_domains":["example.org"],"exclude_domains":["private.example.org"],
                            "allow_advanced":false, "outbound":["search_queries","public_urls"],
                            "web_config_digest":"never-print-this"},
                "research_budget":{"web_units":3,"search_batches":1,"extract_batches":1,"continuations":2},
                "expires_at_us":1700000000000000_i64,
                "limit":{"model_steps":6,"input_tokens":6000,"output_tokens":1000}
            }
        });
        let event = runtime_event("subagent.spawn.requested", &payload.to_string());
        let line = zen_agent_cli::format_runtime_event_line(&event);
        assert!(line.contains(&format!("({preset})")), "{line}");
        assert!(!line.contains("never-print-this") && !line.contains('\n'));
        for field in ["Check release notes", "context_chars=42", "provider=fixture", "model=demo",
                      "approval_expires=", "execution<=90s", "parent_deadline="] {
            assert!(line.contains(field), "{line}");
        }
        if preset == "web_research" {
            for field in ["tavily","include=example.org","exclude=private.example.org",
                          "web_units=3","native.web.search","steps=6","advanced=false",
                          "search_batches=1","extract_batches=1","continuations=2",
                          "outbound=search_queries,public_urls"] {
                assert!(line.contains(field), "{line}");
            }
        } else {
            assert!(!line.contains("outbound=") && !line.contains("web_units="));
        }
    }
}

#[test]
fn subagent_review_is_visible_during_json_stream_without_writing_stdout() {
    use zen_agent_cli::output::{ColorMode, OutputMode, OutputSink};
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let event = zen_agent_cli::dispatch::CommandEvent {
        event_type: "chat.event",
        session_id: None,
        data: serde_json::json!({"event_type":"subagent.spawn.requested","rendered":"review plan 123"}),
    };
    OutputSink::new(&mut stdout, &mut stderr, OutputMode::Json, ColorMode::Never, false)
        .write_event(&event).unwrap();
    assert!(stdout.is_empty());
    assert_eq!(stderr, b"review plan 123\n");
}

fn assert_line_fixture(name: &str, actual: &str, relative: &str) {
    let expected = std::fs::read_to_string(fixture_dir().join(relative))
        .unwrap_or_else(|err| panic!("read fixture {relative}: {err}"));
    assert_eq!(
        actual,
        expected.trim_end_matches(['\r', '\n']),
        "{name} line fixture mismatch"
    );
}

fn assert_text_fixture(name: &str, actual: &str, relative: &str) {
    let expected = std::fs::read_to_string(fixture_dir().join(relative))
        .unwrap_or_else(|err| panic!("read fixture {relative}: {err}"));
    assert_eq!(actual, expected, "{name} text fixture mismatch");
}

#[test]
fn cli_root_help_is_byte_stable() {
    let case = CliContractCase {
        name: "root_help",
        args: &["--help"],
        stdin: "",
        expected_exit_code: 0,
        expected_stdout: include_str!("fixtures/cli_contract/root_help.stdout"),
        expected_stderr: "",
        normalize: NormalizeRule::Exact,
    };
    assert_case(&case);
}

#[test]
fn cli_status_help_is_byte_stable() {
    let case = CliContractCase {
        name: "status_help",
        args: &["ops", "status", "--help"],
        stdin: "",
        expected_exit_code: 0,
        expected_stdout: include_str!("fixtures/cli_contract/status_help.stdout"),
        expected_stderr: "",
        normalize: NormalizeRule::Exact,
    };
    assert_case(&case);
}

#[test]
fn cli_chat_help_is_byte_stable() {
    let case = CliContractCase {
        name: "chat_help",
        args: &["chat", "--help"],
        stdin: "",
        expected_exit_code: 0,
        expected_stdout: include_str!("fixtures/cli_contract/chat_help.stdout"),
        expected_stderr: "",
        normalize: NormalizeRule::Exact,
    };
    assert_case(&case);
}

#[test]
fn cli_unreachable_endpoint_exit_and_stderr_stable() {
    let captured = run_zen(&["--endpoint", "http://127.0.0.1:1", "ops", "status"], "");
    assert_ne!(captured.exit_code, 0, "unreachable status must fail");
    let stdout = normalize(&captured.stdout, NormalizeRule::ReplaceEndpointPort);
    let stderr = normalize(&captured.stderr, NormalizeRule::ReplaceEndpointPort);
    assert_text_fixture(
        "unreachable_status_stdout",
        &stdout,
        "unreachable_status.stdout",
    );
    assert_text_fixture(
        "unreachable_status_stderr",
        &stderr,
        "unreachable_status.stderr",
    );
    assert_eq!(
        captured.exit_code,
        include_str!("fixtures/cli_contract/unreachable_status.exit")
            .trim()
            .parse::<i32>()
            .expect("exit fixture")
    );
}

#[test]
fn cli_format_runtime_event_assistant_delta_exact() {
    let event = runtime_event(
        "AssistantDelta",
        r#"{"task_id":"t1","turn_id":"","delta_text":"hello-delta","delta_index":0,"is_final_delta":false}"#,
    );
    let line = zen_agent_cli::format_runtime_event_line(&event);
    assert_line_fixture("assistant_delta", &line, "assistant_delta.line.txt");
}

#[test]
fn cli_format_runtime_event_unknown_type_exact() {
    let event = runtime_event(
        "TotallyUnknownEvent",
        r#"{"sentinel":"ZEN_NONSECRET_PAYLOAD_SENTINEL_v0_18_0","delta_text":"x"}"#,
    );
    let line = zen_agent_cli::format_runtime_event_line(&event);
    assert_line_fixture("unknown_event", &line, "unknown_event.line.txt");
    assert!(
        !line.contains("ZEN_NONSECRET_PAYLOAD_SENTINEL_v0_18_0"),
        "unknown runtime event line must omit raw payload"
    );
}

#[test]
fn cli_format_runtime_event_malformed_payload_exact() {
    let event = runtime_event("AssistantDelta", "{");
    let line = zen_agent_cli::format_runtime_event_line(&event);
    assert_line_fixture("malformed_payload", &line, "malformed_payload.line.txt");
}

#[test]
fn cli_format_runtime_event_missing_allowlist_fields_exact() {
    let event = runtime_event("AssistantDelta", "{}");
    let line = zen_agent_cli::format_runtime_event_line(&event);
    assert_line_fixture(
        "missing_allowlist_fields",
        &line,
        "missing_allowlist_fields.line.txt",
    );
}

#[test]
fn cli_format_diagnostics_missing_provider_fields_exact() {
    let rendered = zen_agent_cli::format_diagnostics(
        &zen_agent_client::SessionDiagnosticsSnapshot::empty_for_test(),
    );
    assert_text_fixture("diagnostics_empty", &rendered, "diagnostics_empty.txt");
}

#[test]
fn cli_format_readiness_deterministic_exact() {
    let rendered =
        zen_agent_cli::format_readiness(&zen_agent_client::ReadinessSnapshot::for_test_blocked());
    assert_text_fixture("readiness_blocked", &rendered, "readiness_blocked.txt");
}

#[test]
fn cli_chat_malformed_args_exit_stdout_stderr_exact() {
    let captured = run_zen(&["chat", "--event-mode", "not-a-mode"], "");
    assert_ne!(captured.exit_code, 0);
    assert_text_fixture(
        "chat_malformed_stdout",
        &captured.stdout,
        "chat_malformed_args.stdout",
    );
    assert_text_fixture(
        "chat_malformed_stderr",
        &captured.stderr,
        "chat_malformed_args.stderr",
    );
    assert_eq!(
        captured.exit_code,
        include_str!("fixtures/cli_contract/chat_malformed_args.exit")
            .trim()
            .parse::<i32>()
            .expect("exit fixture")
    );
}

#[test]
fn cli_status_json_unreachable_error_exit_stdout_stderr_exact() {
    let captured = run_zen(
        &[
            "--endpoint",
            "http://127.0.0.1:1",
            "ops",
            "status",
            "--json",
        ],
        "",
    );
    assert_ne!(captured.exit_code, 0);
    let stdout = normalize(&captured.stdout, NormalizeRule::ReplaceEndpointPort);
    let stderr = normalize(&captured.stderr, NormalizeRule::ReplaceEndpointPort);
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout).expect("json error envelope must parse");
    assert_eq!(parsed["ok"], false);
    assert_text_fixture(
        "status_json_unreachable_stdout",
        &stdout,
        "status_json_unreachable.stdout",
    );
    assert_text_fixture(
        "status_json_unreachable_stderr",
        &stderr,
        "status_json_unreachable.stderr",
    );
    assert_eq!(
        captured.exit_code,
        include_str!("fixtures/cli_contract/status_json_unreachable.exit")
            .trim()
            .parse::<i32>()
            .expect("exit fixture")
    );
}

#[tokio::test]
async fn cli_status_human_success_exit_stdout_stderr_exact() {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await.expect("server");
    let args = vec![
        "--endpoint".to_owned(),
        endpoint.clone(),
        "ops".to_owned(),
        "status".to_owned(),
    ];
    let captured = tokio::task::spawn_blocking(move || run_zen_with_args(&args, ""))
        .await
        .expect("join");
    support::shutdown_test_server(shutdown_tx, server_task)
        .await
        .expect("shutdown");
    assert_eq!(captured.exit_code, 0);
    let stdout = normalize(&captured.stdout, NormalizeRule::ReplaceEndpointPort);
    let stderr = normalize(&captured.stderr, NormalizeRule::ReplaceEndpointPort);
    assert_text_fixture(
        "status_human_success_stdout",
        &stdout,
        "status_human_success.stdout",
    );
    assert_text_fixture(
        "status_human_success_stderr",
        &stderr,
        "status_human_success.stderr",
    );
}

#[tokio::test]
async fn cli_status_json_success_exit_stdout_stderr_exact() {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await.expect("server");
    let args = vec![
        "--endpoint".to_owned(),
        endpoint.clone(),
        "ops".to_owned(),
        "status".to_owned(),
        "--json".to_owned(),
    ];
    let captured = tokio::task::spawn_blocking(move || run_zen_with_args(&args, ""))
        .await
        .expect("join");
    support::shutdown_test_server(shutdown_tx, server_task)
        .await
        .expect("shutdown");
    assert_eq!(captured.exit_code, 0);
    let stdout = normalize(&captured.stdout, NormalizeRule::ReplaceEndpointPort);
    let stderr = normalize(&captured.stderr, NormalizeRule::ReplaceEndpointPort);
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout).expect("status json must parse without reserialize");
    assert_eq!(parsed["ok"], true);
    assert_text_fixture(
        "status_json_success_stdout",
        &stdout,
        "status_json_success.stdout",
    );
    assert_text_fixture(
        "status_json_success_stderr",
        &stderr,
        "status_json_success.stderr",
    );
}

#[test]
#[ignore = "one-shot fixture capture helper for M1; not part of acceptance"]
fn capture_cli_contract_fixtures() {
    let dir = fixture_dir();
    std::fs::create_dir_all(&dir).expect("fixtures dir");

    let write = |name: &str, body: &str| {
        std::fs::write(dir.join(name), body).unwrap_or_else(|err| panic!("write {name}: {err}"));
    };

    write(
        "assistant_delta.line.txt",
        &zen_agent_cli::format_runtime_event_line(&runtime_event(
            "AssistantDelta",
            r#"{"task_id":"t1","turn_id":"","delta_text":"hello-delta","delta_index":0,"is_final_delta":false}"#,
        )),
    );
    write(
        "unknown_event.line.txt",
        &zen_agent_cli::format_runtime_event_line(&runtime_event(
            "TotallyUnknownEvent",
            r#"{"sentinel":"ZEN_NONSECRET_PAYLOAD_SENTINEL_v0_18_0","delta_text":"x"}"#,
        )),
    );
    write(
        "malformed_payload.line.txt",
        &zen_agent_cli::format_runtime_event_line(&runtime_event("AssistantDelta", "{")),
    );
    write(
        "missing_allowlist_fields.line.txt",
        &zen_agent_cli::format_runtime_event_line(&runtime_event("AssistantDelta", "{}")),
    );
    write(
        "diagnostics_empty.txt",
        &zen_agent_cli::format_diagnostics(
            &zen_agent_client::SessionDiagnosticsSnapshot::empty_for_test(),
        ),
    );
    write(
        "readiness_blocked.txt",
        &zen_agent_cli::format_readiness(&zen_agent_client::ReadinessSnapshot::for_test_blocked()),
    );

    let unreachable = run_zen(&["--endpoint", "http://127.0.0.1:1", "ops", "status"], "");
    write(
        "unreachable_status.stdout",
        &normalize(&unreachable.stdout, NormalizeRule::ReplaceEndpointPort),
    );
    write(
        "unreachable_status.stderr",
        &normalize(&unreachable.stderr, NormalizeRule::ReplaceEndpointPort),
    );
    write(
        "unreachable_status.exit",
        &format!("{}\n", unreachable.exit_code),
    );

    let unreachable_json = run_zen(
        &[
            "--endpoint",
            "http://127.0.0.1:1",
            "ops",
            "status",
            "--json",
        ],
        "",
    );
    write(
        "status_json_unreachable.stdout",
        &normalize(&unreachable_json.stdout, NormalizeRule::ReplaceEndpointPort),
    );
    write(
        "status_json_unreachable.stderr",
        &normalize(&unreachable_json.stderr, NormalizeRule::ReplaceEndpointPort),
    );
    write(
        "status_json_unreachable.exit",
        &format!("{}\n", unreachable_json.exit_code),
    );

    let chat_bad = run_zen(&["chat", "--event-mode", "not-a-mode"], "");
    write("chat_malformed_args.stdout", &chat_bad.stdout);
    write("chat_malformed_args.stderr", &chat_bad.stderr);
    write(
        "chat_malformed_args.exit",
        &format!("{}\n", chat_bad.exit_code),
    );
}

#[tokio::test]
#[ignore = "one-shot fixture capture helper for M1 success paths"]
async fn capture_cli_status_success_fixtures() {
    let dir = fixture_dir();
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await.expect("server");
    let human_args = vec![
        "--endpoint".to_owned(),
        endpoint.clone(),
        "ops".to_owned(),
        "status".to_owned(),
    ];
    let human = tokio::task::spawn_blocking(move || run_zen_with_args(&human_args, ""))
        .await
        .expect("join");
    let json_args = vec![
        "--endpoint".to_owned(),
        endpoint.clone(),
        "ops".to_owned(),
        "status".to_owned(),
        "--json".to_owned(),
    ];
    let json = tokio::task::spawn_blocking(move || run_zen_with_args(&json_args, ""))
        .await
        .expect("join");
    support::shutdown_test_server(shutdown_tx, server_task)
        .await
        .expect("shutdown");

    std::fs::write(
        dir.join("status_human_success.stdout"),
        normalize(&human.stdout, NormalizeRule::ReplaceEndpointPort),
    )
    .expect("write human stdout");
    std::fs::write(
        dir.join("status_human_success.stderr"),
        normalize(&human.stderr, NormalizeRule::ReplaceEndpointPort),
    )
    .expect("write human stderr");
    std::fs::write(
        dir.join("status_json_success.stdout"),
        normalize(&json.stdout, NormalizeRule::ReplaceEndpointPort),
    )
    .expect("write json stdout");
    std::fs::write(
        dir.join("status_json_success.stderr"),
        normalize(&json.stderr, NormalizeRule::ReplaceEndpointPort),
    )
    .expect("write json stderr");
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
                    (
                        first.as_deref() == Some("serde_json"),
                        last.unwrap_or_default(),
                    )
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
        let file =
            syn::parse_file(&source).unwrap_or_else(|err| panic!("parse {relative_path}: {err}"));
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
    fn cli_root_responsibilities_match_v0_17_1_baseline() {
        let fixture = include_str!("fixtures/boundary/v0.17.1-cli-responsibilities.txt");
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
    fn cli_payload_json_direct_parse_allowlist_has_no_new_locations() {
        let mut observed = Vec::new();
        observed.extend(scan_payload_parses("src/output/mod.rs"));
        observed.extend(scan_payload_parses("src/chat_repl.rs"));
        // Stable order for comparison; keep duplicates if present.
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
