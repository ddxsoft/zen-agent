#[test]
fn app_bootstrap_stays_above_core() {
    let workspace = zen_agent_app::build_bootstrap_workspace();
    assert_eq!(workspace.0, "default");
}

#[tokio::test]
async fn zen_agent_app_exposes_bounded_context_facades_from_composition_root() -> anyhow::Result<()> {
    let app = zen_agent_app::build_sqlite_zen_agent_app().await?;

    let started = app.runtime().start_session().await?;
    let fetched = app
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let extensions = app.extensions().list_extensions().await?;
    let safe_skill = extensions
        .skills
        .iter()
        .find(|skill| skill.name == "skill.safe-execution")
        .expect("static skill package should be listed");

    assert_eq!(fetched.session_id, started.session_id);
    assert!(!extensions.gateways.is_empty());
    assert_eq!(safe_skill.source, "Static");
    assert_eq!(safe_skill.format, "StaticCompatibility");
    assert_eq!(safe_skill.scan_verdict, "Allow");
    assert!(safe_skill.is_attachable);
    assert_eq!(safe_skill.linked_file_count, 0);
    assert!(safe_skill.required_environment_variables.is_empty());
    assert!(safe_skill.required_config_keys.is_empty());
    Ok(())
}

#[tokio::test]
async fn zen_agent_app_task_and_learning_facades_cover_skill_tool_flow() -> anyhow::Result<()> {
    let app = zen_agent_app::build_sqlite_zen_agent_app().await?;
    let started = app.runtime().start_session().await?;

    let submitted = app
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "Create a concise implementation plan for cargo test validation".to_owned(),
        )
        .await?;

    let task = app
        .task()
        .get_task(submitted.task_id.clone())
        .await?
        .expect("task should exist");
    let experience = app
        .learning()
        .get_experience_record_for_task(submitted.task_id)
        .await?
        .expect("experience should exist");

    assert_eq!(task.lifecycle_state, "COMPLETED");
    assert_eq!(experience.outcome, "SUCCEEDED");
    Ok(())
}
