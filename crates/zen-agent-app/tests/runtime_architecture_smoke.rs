#[tokio::test]
async fn runtime_architecture_registers_all_v0825_services() -> anyhow::Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    assert_eq!(
        service.runtime_service_names_for_test(),
        vec![
            "session",
            "turn",
            "task",
            "tool",
            "memory",
            "learning",
            "channel",
            "stewardship",
            "autonomy",
            "extensions",
            "readiness",
            "diagnostics",
        ]
    );
    Ok(())
}

#[tokio::test]
async fn runtime_coordinator_is_initialized_without_business_commands() -> anyhow::Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let snapshot = service.runtime_architecture_snapshot_for_test();

    assert!(snapshot.coordinator_initialized);
    assert_eq!(snapshot.business_command_count, 0);
    Ok(())
}

#[test]
fn new_runtime_services_do_not_depend_on_legacy_runtime_or_full_container() {
    let service_files = [
        "app/services/session.rs",
        "app/services/turn.rs",
        "app/services/task.rs",
        "app/services/tool.rs",
        "app/services/memory.rs",
        "app/services/learning.rs",
        "app/services/channel.rs",
        "app/services/stewardship.rs",
        "app/services/autonomy.rs",
        "app/services/extensions.rs",
        "app/services/readiness.rs",
        "app/services/diagnostics.rs",
    ];

    for file in service_files {
        let source = app_source(file);
        assert!(
            !source.contains("SessionRuntimeAppService"),
            "{file} must not depend on compatibility runtime"
        );
        assert!(
            !source.contains("RuntimeDependencyHandles"),
            "{file} must receive only minimal deps"
        );
        assert!(
            !source.contains("RuntimeCoordinator"),
            "{file} must not depend on coordinator"
        );
    }
}

#[test]
fn coordinator_does_not_import_external_store_ports() {
    let source = app_source("app/coordinator.rs");
    assert!(!source.contains("zen_agent_ports"));
    assert!(!source.contains("StorePort"));
    assert!(!source.contains("_store"));
}

#[test]
fn coordinator_does_not_import_store_ports() {
    let source = app_source("app/coordinator.rs");
    assert!(!source.contains("StorePort"));
    assert!(!source.contains("zen_agent_ports"));
}

#[test]
fn core_services_do_not_reference_compatibility_runtime() {
    for file in [
        "app/services/session.rs",
        "app/services/turn.rs",
        "app/services/task.rs",
        "app/services/tool.rs",
    ] {
        let source = app_source(file);
        assert!(
            !source.contains("SessionRuntimeAppService"),
            "{file} must not depend on compatibility runtime"
        );
        assert!(
            !source.contains("RuntimeArchitecture"),
            "{file} must not depend on runtime architecture"
        );
        assert!(
            !source.contains("RuntimeServices"),
            "{file} must not depend on full service graph"
        );
    }
}

#[test]
fn core_runtime_contracts_are_declared_as_object_safe_trait_boundaries() {
    let source = app_source("app/contracts.rs");
    for contract in [
        "trait RuntimeEventJournal: Send + Sync",
        "trait TaskRuntime: Send + Sync",
        "trait ToolRuntime: Send + Sync",
        "trait PromptContextSources: Send + Sync",
        "trait CoreRuntimeObservers: Send + Sync",
    ] {
        assert!(source.contains(contract), "missing contract: {contract}");
    }
    assert!(!source.contains("SessionRuntimeAppService"));
    assert!(!source.contains("RuntimeDependencyHandles"));
}

#[test]
fn core_runtime_dtos_do_not_reference_store_ports_or_runtime_container() {
    let source = app_source("app/core_types.rs");
    assert!(!source.contains("StorePort"));
    assert!(!source.contains("SessionRuntimeAppService"));
    assert!(!source.contains("RuntimeDependencyHandles"));
}

#[ignore = "enabled after M2 coordinator switch removes legacy core method bodies"]
#[test]
fn legacy_core_runtime_method_bodies_are_removed_after_m2() {
    let source = app_source("session_runtime.rs");
    for needle in [
        "async fn submit_prompt_for_session",
        "async fn execute_model_turn_loop",
        "async fn execute_registered_tool_request",
        "async fn transition_task",
        "async fn register_background_prompt",
        "async fn execute_background_job",
    ] {
        assert!(
            !source.contains(needle),
            "legacy runtime method body remains: {needle}"
        );
    }
}

#[tokio::test]
async fn runtime_service_dependency_counts_match_m1_design() -> anyhow::Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let snapshot = service.runtime_architecture_snapshot_for_test();

    assert_eq!(
        snapshot.dependency_counts,
        vec![
            ("session".to_owned(), 3),
            ("turn".to_owned(), 8),
            ("task".to_owned(), 4),
            ("tool".to_owned(), 11),
            ("memory".to_owned(), 2),
            ("learning".to_owned(), 5),
            ("channel".to_owned(), 2),
            ("stewardship".to_owned(), 1),
            ("autonomy".to_owned(), 1),
        ]
    );
    Ok(())
}

#[test]
fn runtime_services_store_shareable_arc_handles() {
    let source = app_source("app/composition.rs");
    for handle in [
        "pub session: Arc<SessionService>",
        "pub turn: Arc<TurnService>",
        "pub task: Arc<TaskService>",
        "pub tool: Arc<ToolService>",
    ] {
        assert!(source.contains(handle), "missing shared handle: {handle}");
    }
}
use std::{fs, path::PathBuf};

fn app_source(relative: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    fs::read_to_string(root.join(relative)).expect("app source should be readable")
}
