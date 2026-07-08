use std::fs;
use std::path::Path;

fn read(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
        .unwrap_or_else(|err| panic!("failed to read {path}: {err}"))
}

fn function_source<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let start_index = source
        .find(start)
        .unwrap_or_else(|| panic!("failed to find function start {start}"));
    let end_index = source[start_index..]
        .find(end)
        .map(|index| start_index + index)
        .unwrap_or_else(|| panic!("failed to find function end marker {end}"));
    &source[start_index..end_index]
}

#[test]
fn tui_client_module_is_thin_shared_reexport() {
    let source = read("src/client.rs");
    let line_count = source.lines().count();

    assert!(
        line_count <= 40,
        "src/client.rs should be a thin re-export module, got {line_count} lines"
    );
    assert!(source.contains("pub use zen_agent_client::snapshots::*;"));
    assert!(source.contains("pub use zen_agent_client::tui::*;"));
}

#[test]
fn tui_production_source_has_no_direct_grpc_mapping() {
    for path in ["src/client.rs", "src/lib.rs", "src/main.rs", "src/ui.rs"] {
        let source = read(path);
        for forbidden in [
            "zen_agent_proto::control",
            "tonic::transport",
            "ControlClient::connect",
            "Channel::builder",
            "WatchSessionEventsRequest",
            "WatchTaskEventsRequest",
        ] {
            assert!(
                !source.contains(forbidden),
                "{path} must not contain direct gRPC mapping token {forbidden}"
            );
        }
    }
}

#[test]
fn tui_source_uses_chat_watch_wrapper_name() {
    let lib = read("src/lib.rs");
    assert!(lib.contains("watch_chat_runtime_events"));
    assert!(!lib.contains("watch_session_events_until"));
}

#[test]
fn tui_smoke_embedded_service_uses_hermetic_test_config() {
    let source = read("tests/tui_smoke.rs");
    let helper = function_source(
        &source,
        "async fn spawn_test_server_with_database",
        "async fn wait_for_serving",
    );

    assert!(
        helper.contains("run_with_listener_shutdown_database_url_workspace_root"),
        "TUI smoke service should use explicit test database/workspace config"
    );
    assert!(
        !helper.contains("resolve_service_config"),
        "TUI smoke service must not read profile/env configuration"
    );
}
