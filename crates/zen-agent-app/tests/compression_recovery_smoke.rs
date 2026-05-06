use anyhow::Result;
use std::path::PathBuf;
use uuid::Uuid;

#[tokio::test]
async fn reopened_submit_prefers_persisted_projection_and_replays_only_tail_turns() -> Result<()> {
    let db_url = temp_sqlite_database_url("compression-recovery");
    let service = zen_agent_app::build_memory_aware_test_service_with_database_url(&db_url).await?;
    let started = service.start_session().await?;

    for turn in 0..6 {
        service
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }
    drop(service);

    let reopened =
        zen_agent_app::build_projection_read_test_service_with_database_url(&db_url).await?;
    let captured = reopened
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    assert!(captured[0].content.contains("COMPRESSED CONTEXT"));
    assert!(!captured.iter().any(|item| item.content == "turn-0"));
    assert!(captured.iter().any(|item| item.content == "turn-5"));
    Ok(())
}

#[tokio::test]
async fn reopened_submit_reuses_persisted_projection_after_tool_turn_without_full_event_replay(
) -> Result<()> {
    let db_url = temp_sqlite_database_url("p4-m3-tool-recovery");
    let service = zen_agent_app::build_memory_aware_test_service_with_database_url(&db_url).await?;
    let started = service.start_session().await?;

    for turn in 0..4 {
        service
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }
    service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;
    drop(service);

    let reopened =
        zen_agent_app::build_projection_read_test_service_with_database_url(&db_url).await?;
    let captured = reopened
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    assert!(captured[0].content.contains("COMPRESSED CONTEXT"));
    assert!(captured
        .iter()
        .any(|item| item.content.contains("tool:native.echo")));
    assert!(captured
        .iter()
        .any(|item| item.content.contains("stub-tool") || item.content.contains("echoed")));
    Ok(())
}

#[tokio::test]
async fn resumed_prompt_explains_recovery_inputs_after_projection_reuse() -> Result<()> {
    let db_url = temp_sqlite_database_url("m3-recovery-explanation");
    let service = zen_agent_app::build_memory_aware_test_service_with_database_url(&db_url).await?;
    let started = service.start_session().await?;

    service
        .remember_session_memory(
            started.session_id.clone(),
            None,
            "focus".to_owned(),
            "M3 recovery hardening is active.".to_owned(),
        )
        .await?;
    for turn in 0..6 {
        service
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }
    drop(service);

    let reopened =
        zen_agent_app::build_projection_read_test_service_with_database_url(&db_url).await?;
    let captured = reopened
        .submit_prompt_and_capture_messages(started.session_id, "follow-up".to_owned())
        .await?;

    assert!(captured[0].content.contains("RECOVERY INPUTS"));
    assert!(captured[0].content.contains("projection=persisted"));
    assert!(captured[0].content.contains("memory_blocks=1"));
    assert!(captured[0].content.contains("replay_events="));
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
