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

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
