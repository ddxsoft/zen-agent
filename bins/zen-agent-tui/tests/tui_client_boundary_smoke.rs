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
    assert!(source.contains("list_skill_catalog"));
    assert!(source.contains("explain_skill_catalog"));
}

#[test]
fn tui_status_catalog_path_uses_thin_client_without_local_truth() {
    let dashboard = read("src/dashboard/mod.rs");
    let status_tab = read("src/dashboard/status_tab.rs");
    let ui = read("src/ui.rs");
    assert!(dashboard.contains("DashboardDataEvent::SkillCatalog"));
    assert!(dashboard.contains("crate::client::list_skill_catalog(endpoint, false)"));
    assert!(status_tab.contains("SkillCatalogProjectionSnapshot"));
    assert!(ui.contains("render_skill_catalog_summary_lines"));

    let status_refresh = function_source(
        &dashboard,
        "if state.active_tab == DashboardTab::Status",
        "if state.active_tab == DashboardTab::Tasks",
    );
    for forbidden in [
        "std::fs",
        "read_dir",
        "SKILL.md",
        "Sqlite",
        "sqlite",
        "StateStore",
        "ProjectionCache",
        "activate_skill",
        "disable_skill",
        "rollback_skill",
        "import_skill",
        "set_mcp_server_enabled",
    ] {
        assert!(
            !status_refresh.contains(forbidden),
            "Status catalog refresh must not contain local truth or mutation token {forbidden}"
        );
    }

    let catalog_renderer = function_source(
        &ui,
        "pub fn render_skill_catalog_summary_lines",
        "pub fn render_status_to_terminal",
    );
    for forbidden in [
        "relative_package_path",
        "SKILL.md",
        "raw_diagnostics",
        "diagnostics",
        "fingerprint",
        "cache_key",
    ] {
        assert!(
            !catalog_renderer.contains(forbidden),
            "Status catalog rendering must not format sensitive token {forbidden}"
        );
    }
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

#[test]
fn dashboard_source_has_no_direct_grpc_mapping_or_legacy_chat_loop_call() {
    for path in [
        "src/dashboard/mod.rs",
        "src/dashboard/keys.rs",
        "src/dashboard/chat_tab.rs",
        "src/dashboard/status_tab.rs",
        "src/dashboard/tasks_tab.rs",
        "src/dashboard/channels_tab.rs",
        "src/dashboard/mcp_tab.rs",
        "src/dashboard/diagnostics_tab.rs",
    ] {
        let source = read(path);
        for forbidden in [
            "zen_agent_proto::control",
            "tonic::transport",
            "ControlClient::connect",
            "Channel::builder",
            "WatchSessionEventsRequest",
            "WatchTaskEventsRequest",
            "run_interactive_chat_terminal",
        ] {
            assert!(
                !source.contains(forbidden),
                "{path} must not contain dashboard boundary token {forbidden}"
            );
        }
    }
}

#[test]
fn legacy_product_routes_do_not_call_test_helpers() {
    let launch_rs = read("src/launch.rs");

    assert!(!launch_rs.contains("run_channel_review_once_for_test(endpoint"));
    assert!(!launch_rs.contains("run_mcp_authorization_once_for_test(endpoint"));
    assert!(launch_rs.contains("run_channel_review_once(endpoint"));
    assert!(launch_rs.contains("run_mcp_authorization_once(endpoint"));
}

#[test]
fn legacy_view_routes_remain_available_after_dashboard_m5() {
    let main = read("src/main.rs");
    let launch = read("src/launch.rs");
    for view in [
        "Status",
        "Tasks",
        "Session",
        "Task",
        "Chat",
        "ChannelReview",
        "AggregatedDiagnostics",
        "MemoryEvidence",
        "McpAuthorization",
    ] {
        assert!(
            main.contains(&format!("View::{view}")),
            "missing View::{view}"
        );
    }
    assert!(launch.contains("DashboardView::AggregatedDiagnostics"));
    assert!(launch.contains("DashboardView::MemoryEvidence"));
    assert!(launch.contains("run_memory_evidence_once_for_test"));
    assert!(!launch.contains("run_channel_review_once_for_test(endpoint"));
    assert!(!launch.contains("run_mcp_authorization_once_for_test(endpoint"));
}

#[test]
fn dashboard_production_registry_uses_m5_panels() {
    let dashboard = read("src/dashboard/mod.rs");
    assert!(dashboard.contains("pub fn operator_m5("));
    assert!(dashboard.contains("Box::new(diagnostics_tab::DiagnosticsTab::new"));
    assert!(dashboard.contains("DashboardPanels::operator_m5(session_id.clone(), skill_names)"));
    assert!(
        !dashboard.contains("let mut panels = DashboardPanels::operator_m4(session_id.clone())")
    );
}

#[test]
fn dashboard_tabs_do_not_own_nested_terminal_loops() {
    for path in [
        "src/dashboard/keys.rs",
        "src/dashboard/chat_tab.rs",
        "src/dashboard/status_tab.rs",
        "src/dashboard/tasks_tab.rs",
        "src/dashboard/channels_tab.rs",
        "src/dashboard/mcp_tab.rs",
        "src/dashboard/diagnostics_tab.rs",
    ] {
        let source = read(path);
        assert!(!source.contains("EnterAlternateScreen"));
        assert!(!source.contains("event::poll"));
        assert!(!source.contains("enable_raw_mode"));
    }

    let dashboard = read("src/dashboard/mod.rs");
    assert_eq!(
        dashboard
            .matches("execute!(stdout, EnterAlternateScreen)")
            .count(),
        1
    );
    assert_eq!(dashboard.matches("event::poll").count(), 1);
}

#[test]
fn dashboard_skills_is_typed_read_only_and_governance_hints_are_display_only() {
    let dashboard = read("src/dashboard/mod.rs");
    let skills = read("src/dashboard/skills_tab.rs");
    assert!(dashboard.contains("crate::client::list_skill_catalog"));
    assert!(dashboard.contains("crate::client::preview_skill_daily_plan"));
    assert!(dashboard.contains("PreviewSkillDailyPlanRequest"));
    assert!(!skills.contains("preview_skill_daily_plan"));
    assert!(!skills.contains("list_skill_catalog("));
    for forbidden in [
        "install_skill",
        "remove_skill",
        "enable_skill",
        "disable_skill",
        "upgrade_skill",
        "rollback_skill",
        "set_skill_package_state",
        "list_skill_packages",
        "std::fs",
        "tokio::fs",
        "std::process::Command",
    ] {
        assert!(
            !skills.contains(forbidden),
            "SkillsTab contains forbidden capability {forbidden}"
        );
    }
    assert!(skills.contains("[display only]"));
}

#[test]
fn skill_feedback_ui_keeps_service_truth_private_and_non_executing() {
    let dashboard = read("src/dashboard/mod.rs");
    let skills = read("src/dashboard/skills_tab.rs");
    assert!(dashboard.contains("record_explicit_skill_feedback"));
    assert!(dashboard.contains("session_id: None"));
    assert!(dashboard.contains("task_id: None"));
    for forbidden in ["negative_ratio", "0.30", "0.60", "consider_disable =>"] {
        assert!(!skills.contains(forbidden));
    }
    for forbidden in ["feedback_note", "--note", "--comment", "metadata_json"] {
        assert!(!skills.contains(forbidden));
    }
    for forbidden in [
        "set_skill_package_state(",
        "command_hint.parse",
        "std::process::Command",
    ] {
        assert!(!skills.contains(forbidden));
    }
    assert!(!skills.contains("evidence.session_id"));
    assert!(!skills.contains("evidence.task_id"));
}
