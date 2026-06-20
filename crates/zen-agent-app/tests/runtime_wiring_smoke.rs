use anyhow::Result;

#[tokio::test]
async fn runtime_test_builder_builds_usable_zen_agent_app() -> Result<()> {
    let context = zen_agent_app::RuntimeTestBuilder::sqlite().build().await?;
    let started = context.app.runtime().start_session().await?;

    let session = context
        .app
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("test builder session should be visible through ZenAgentApp");

    assert_eq!(session.session_id, started.session_id);
    assert!(!context.database_url.is_empty());
    assert!(context.workspace_root.exists());
    Ok(())
}

#[tokio::test]
async fn compatibility_runtime_and_bounded_context_facades_share_state() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let started = app.runtime().start_session().await?;
    let through_facade = app
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session should be visible through session facade");

    assert_eq!(through_facade.session_id, started.session_id);
    assert_eq!(through_facade.lifecycle_state, "IDLE");
    Ok(())
}

#[tokio::test]
async fn compatibility_wiring_preserves_submit_prompt_behavior() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = app.runtime().start_session().await?;

    let submitted = app
        .session()
        .submit_prompt(started.session_id.clone(), "m1 wiring baseline".to_owned())
        .await?;
    let task = app
        .task()
        .get_task(submitted.task_id)
        .await?
        .expect("submitted task should exist");

    assert_eq!(task.lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn runtime_options_default_to_current_disabled_optional_dependencies() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;
    let options = service.runtime_options_for_test();

    assert!(!options.credential_pool_configured);
    assert!(!options.mcp_client_configured);
    assert!(!options.mcp_operator_store_configured);
    assert!(!options.hook_registry_configured);
    assert!(!options.remote_registry_catalog_configured);
    assert!(!options.llm_compaction_enabled);
    Ok(())
}

#[tokio::test]
async fn architecture_identity_stays_stable_while_legacy_runtime_executes() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;
    let before = service.runtime_architecture_snapshot_for_test();

    service.start_session().await?;

    let after = service.runtime_architecture_snapshot_for_test();
    assert_eq!(before.service_count, 14);
    assert_eq!(after.service_count, 14);
    assert_eq!(before.dependency_identity, after.dependency_identity);
    Ok(())
}

#[tokio::test]
async fn compatibility_builders_are_mirrored_into_runtime_options() -> Result<()> {
    use std::sync::Arc;

    let database_url = format!(
        "sqlite://{}",
        std::env::temp_dir()
            .join(format!(
                "zen-agent-v0825-options-{}.sqlite3",
                uuid::Uuid::new_v4()
            ))
            .to_string_lossy()
            .replace('\\', "/")
    );
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_compat()
        .await?;
    let before = service.runtime_architecture_snapshot_for_test();
    let service = service.with_hook_registry(Arc::new(store));
    let after = service.runtime_architecture_snapshot_for_test();

    assert!(service.runtime_options_for_test().hook_registry_configured);
    assert_eq!(before.dependency_identity, after.dependency_identity);
    assert_ne!(before.topology_identity, after.topology_identity);
    Ok(())
}
