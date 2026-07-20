use std::{
    fs,
    path::{Path, PathBuf},
};

fn rust_sources(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).expect("read source directory") {
        let path = entry.expect("read source entry").path();
        if path.is_dir() {
            files.extend(rust_sources(&path));
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            files.push(path);
        }
    }
    files
}

fn joined_rust_sources(dir: &Path) -> String {
    rust_sources(dir)
        .into_iter()
        .map(|path| fs::read_to_string(path).expect("read Rust source"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn production_source() -> String {
    joined_rust_sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
}

#[test]
fn manifest_uses_only_the_allowed_production_dependency_direction() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = crate_root.join("../..");
    let own = fs::read_to_string(crate_root.join("Cargo.toml")).expect("read crate manifest");
    let workspace = fs::read_to_string(root.join("Cargo.toml")).expect("read workspace manifest");
    let production = own
        .split("[dev-dependencies]")
        .next()
        .expect("production manifest sections");

    assert!(workspace.contains(r#""bins/zen-agent-acp""#));
    assert!(workspace.contains(r#"agent-client-protocol = "=1.2.0""#));
    assert!(production.contains("agent-client-protocol.workspace = true"));
    assert!(production.contains("zen-agent-client.workspace = true"));
    assert!(
        own.split("[dev-dependencies]")
            .nth(1)
            .is_some_and(|dev| dev.contains("zen-agent-service")),
        "the real gRPC fixture may depend on service only as a dev-dependency"
    );

    for forbidden in [
        "zen-agent-domain",
        "zen-agent-app",
        "zen-agent-ports",
        "zen-agent-adapters",
        "zen-agent-service",
        "sqlx",
        "rusqlite",
        "jsonrpsee",
    ] {
        assert!(
            !production.contains(forbidden),
            "forbidden production dependency: {forbidden}"
        );
    }
}

#[test]
fn production_source_keeps_protocol_and_storage_behind_owned_boundaries() {
    let source = production_source();
    for forbidden in [
        "zen_agent_app",
        "zen_agent_domain",
        "zen_agent_ports",
        "zen_agent_adapters",
        "zen_agent_service",
        "sqlx",
        "rusqlite",
        "std::fs",
        "tokio::fs",
        "File::open",
        "read_to_string(",
        "println!(",
        "print!(",
        "std::io::stdout",
        "BufReader",
        "serde_json::from_reader",
        "serde_json::from_slice",
        "mpsc::unbounded",
        "unbounded_channel",
    ] {
        assert!(
            !source.contains(forbidden),
            "production boundary violation: {forbidden}"
        );
    }

    assert!(source.contains("agent_client_protocol::on_receive_dispatch!()"));
    assert!(source.contains("BoundedLineTransport"));
    assert_eq!(source.matches("tokio::io::stdin()").count(), 1);
    assert_eq!(source.matches("tokio::io::stdout()").count(), 1);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let connection = fs::read_to_string(root.join("connection.rs")).expect("read connection");
    assert!(!connection.contains("serde_json::from_str"));
    for method in rust_sources(&root.join("methods")) {
        let method = fs::read_to_string(method).expect("read method source");
        assert!(!method.contains("serde_json::from_str"));
    }
}

#[test]
fn m6_owned_capacity_controls_are_named_and_wired() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let config = fs::read_to_string(root.join("config.rs")).expect("read config");
    let transport = fs::read_to_string(root.join("transport.rs")).expect("read transport");
    let connection = fs::read_to_string(root.join("connection.rs")).expect("read connection");
    let supervisor = fs::read_to_string(root.join("supervisor.rs")).expect("read supervisor");
    let registry = fs::read_to_string(root.join("session_runtime.rs")).expect("read registry");

    for required in [
        "DEFAULT_OUTBOUND_QUEUE_CAPACITY",
        "MAX_JSON_MESSAGE_BYTES",
        "MAX_SESSIONS",
        "MAX_IN_FLIGHT_TURNS",
        "DEFAULT_WRITER_ENQUEUE_TIMEOUT_MS",
        "DEFAULT_SHUTDOWN_GRACE_MS",
    ] {
        assert!(config.contains(required), "missing named limit: {required}");
    }
    assert!(transport.contains("mpsc::channel(limits.outbound_queue_capacity)"));
    assert!(transport.contains("Semaphore::new(limits.outbound_queue_capacity)"));
    assert!(!transport.contains("mpsc::unbounded"));
    assert!(connection.contains("AcpSessionRegistry::new(config.max_sessions)"));
    assert!(connection.contains("ConnectionSupervisor::new(config.max_in_flight_turns)"));
    assert!(connection.contains("config.shutdown_grace"));
    assert!(supervisor.contains("Semaphore::new(max_in_flight_turns)"));
    assert!(registry.contains("if state.by_acp.len() >= self.max_sessions"));
}

#[test]
fn m5_tool_visualization_scope_is_typed_bounded_and_feature_closed() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = production_source();
    for required in [
        "SessionUpdate::ToolCall(",
        "SessionUpdate::ToolCallUpdate",
        "TOOL_OUTPUT_MAX_BYTES",
        "MAX_TOOL_CALLS_PER_TURN",
        "UpdateReceiptCoordinator",
    ] {
        assert!(source.contains(required), "missing M5 boundary: {required}");
    }
    for forbidden in [
        "ToolExecutorPort",
        "request_permission(",
        "McpServer",
        "SessionUpdate::Plan",
        "UsageUpdate",
        "mpsc::unbounded",
        "unbounded_channel",
    ] {
        assert!(!source.contains(forbidden), "M5 scope leak: {forbidden}");
    }

    let mapper =
        fs::read_to_string(crate_root.join("src/map/tool_calls.rs")).expect("read tool mapper");
    for forbidden in ["raw_input", "raw_output", "payload_json", "output_json:"] {
        assert!(
            !mapper.contains(forbidden),
            "projection source leak: {forbidden}"
        );
    }

    let tests = joined_rust_sources(&crate_root.join("tests"));
    let ignore_marker = ["#[", "ignore", "]"].concat();
    assert!(
        !tests.contains(&ignore_marker),
        "ignored ACP test in M5 surface"
    );
}

#[test]
fn v0_15_2_m5_freezes_continuity_scope_and_sensitive_wire_boundary() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = production_source();
    for forbidden in [
        "interrupt_session(",
        ".abort(",
        "mpsc::unbounded",
        "unbounded_channel",
        "SessionLoad",
        "McpServer",
        "SessionUpdate::Plan",
        "UsageUpdate",
    ] {
        assert!(
            !source.contains(forbidden),
            "v0.15.2 M5 scope leak: {forbidden}"
        );
    }

    let permission =
        fs::read_to_string(crate_root.join("src/permission.rs")).expect("read permission source");
    for forbidden in ["AllowAlways", "RejectAlways", "allow_always", "remember"] {
        assert!(
            !permission.contains(forbidden),
            "persistent permission policy leak: {forbidden}"
        );
    }

    let cancel = fs::read_to_string(crate_root.join("src/cancel.rs")).expect("read cancel source");
    assert!(cancel.contains("turns.cancel_turn(CancelTurnInput"));
    assert!(!cancel.contains("interrupt_session("));

    let fixture_root = crate_root.join("tests/fixtures/acp_v1_permission_cancel");
    let cancel_fixture =
        fs::read_to_string(fixture_root.join("cancel.jsonl")).expect("read cancel fixture");
    let first: serde_json::Value = serde_json::from_str(
        cancel_fixture
            .lines()
            .next()
            .expect("cancel notification fixture line"),
    )
    .expect("valid cancel notification JSON");
    assert_eq!(first["method"], "session/cancel");
    assert!(
        first.get("id").is_none(),
        "cancel must remain a notification"
    );

    let fixtures = [
        "permission_allow.jsonl",
        "permission_reject.jsonl",
        "cancel.jsonl",
    ]
    .into_iter()
    .map(|name| fs::read_to_string(fixture_root.join(name)).expect("read M5 fixture"))
    .collect::<Vec<_>>()
    .join("\n");
    for forbidden in [
        "rawInput",
        "rawOutput",
        "credential",
        "authorizationRoot",
        "x.ai/",
        "allow_always",
        "remember",
    ] {
        assert!(
            !fixtures.contains(forbidden),
            "sensitive wire boundary violation: {forbidden}"
        );
    }
}
