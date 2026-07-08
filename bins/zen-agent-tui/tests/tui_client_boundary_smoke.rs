use std::fs;
use std::path::Path;

fn read(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
        .unwrap_or_else(|err| panic!("failed to read {path}: {err}"))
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
