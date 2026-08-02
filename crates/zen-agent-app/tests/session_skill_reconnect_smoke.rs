use anyhow::Result;
use zen_agent_app::{
    AttachSessionSkillDirectRequest, GetSessionSkillStateRequest, RuntimeTestBuilder,
    SessionSkillOperatorSource,
};

#[tokio::test]
async fn sqlite_restart_inherits_service_owned_attachment_without_client_rehydration() -> Result<()>
{
    let directory = tempfile::tempdir()?;
    let database_path = directory.path().join("session-skill-restart.sqlite3");
    let database_url = format!(
        "sqlite://{}",
        database_path.to_string_lossy().replace('\\', "/")
    );

    let app_a = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url.clone())
        .build_memory_aware()
        .await?;
    let session = app_a.session().start_session().await?;
    app_a
        .attach_session_skill_direct_for_test(AttachSessionSkillDirectRequest {
            session_id: session.session_id.clone(),
            skill_name: "skill.safe-execution".to_owned(),
            expected_revision: 0,
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await?;
    let before = app_a
        .get_session_skill_state_for_test(GetSessionSkillStateRequest {
            session_id: session.session_id.clone(),
        })
        .await?;
    drop(app_a);

    let app_b = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .build_memory_aware()
        .await?;
    let after = app_b
        .get_session_skill_state_for_test(GetSessionSkillStateRequest {
            session_id: session.session_id.clone(),
        })
        .await?;
    assert_eq!(after.revision(), before.revision());
    assert_eq!(after.active(), before.active());

    app_b
        .session()
        .submit_prompt(session.session_id.clone(), "after restart".to_owned())
        .await?;
    assert!(app_b.captured_messages_for_test().iter().any(|message| {
        message.content.contains("Loaded skill blocks:")
            && message.content.contains("skill.safe-execution")
    }));
    app_b
        .session()
        .interrupt_session(session.session_id.clone())
        .await?;
    app_b
        .session()
        .resume_session(session.session_id.clone())
        .await?;
    let metrics = app_b
        .session_skill_metrics_inspector()
        .inspect(time::OffsetDateTime::now_utc())
        .await?;
    assert_eq!(metrics.restored_active_session_count, 1);
    assert!(metrics.prompt_index_bytes > 0);
    Ok(())
}
