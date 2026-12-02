use anyhow::Result;
use zen_agent_app::{
    AttachSessionSkillDirectRequest, CancelTurnInput, DetachSessionSkillRequest,
    GetSessionSkillStateRequest, PreviewSkillForSessionRequest,
    ResolveSkillAttachmentProposalDecision, ResolveSkillAttachmentProposalRequest,
    RuntimeTestBuilder, SessionSkillOperatorSource,
};

#[tokio::test]
async fn stored_legacy_skill_can_be_read_skipped_during_turns_and_detached() -> Result<()> {
    const LEGACY_NAME: &str = "docs.";
    const LEGACY_DIGEST: &str =
        "sha256:4b08a3161b63a2c7bc8d69d57c7b6628fd77eff0cefb44f82efb42d838530462";

    let directory = tempfile::tempdir()?;
    let path = directory.path().join("legacy-skill.sqlite3");
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url.clone())
        .build_memory_aware()
        .await?;
    let session = app.session().start_session().await?;
    let preview = app
        .preview_skill_for_session_for_test(PreviewSkillForSessionRequest {
            session_id: session.session_id.clone(),
            skill_name: "skill.safe-execution".to_owned(),
            intent_summary: None,
        })
        .await?;
    let proposal_id = preview
        .proposal()
        .expect("ready proposal")
        .proposal_id()
        .0
        .to_string();
    app.attach_session_skill_direct_for_test(AttachSessionSkillDirectRequest {
        session_id: session.session_id.clone(),
        skill_name: "skill.safe-execution".to_owned(),
        expected_revision: 0,
        operator_source: SessionSkillOperatorSource::Api,
    })
    .await?;
    drop(app);

    let legacy_identity = serde_json::json!({
        "identity_version": 1,
        "stable_skill_name": LEGACY_NAME,
        "source_kind": "workspace",
        "source_root_identity": "workspace-root",
        "package_version": "1.0.0",
        "lifecycle_version_id": null,
        "content_hash": "sha256:aaaa",
        "catalog_scope_fingerprint": "sha256:catalog",
    });
    let pool = sqlx::SqlitePool::connect(&database_url).await?;
    let updated = sqlx::query(
        "UPDATE session_skill_attachments SET stable_skill_name = ?1, content_identity_json = ?2, content_identity_digest = ?3 WHERE session_id = ?4",
    )
    .bind(LEGACY_NAME)
    .bind(legacy_identity.to_string())
    .bind(LEGACY_DIGEST)
    .bind(&session.session_id)
    .execute(&pool)
    .await?;
    assert_eq!(updated.rows_affected(), 1);
    let updated = sqlx::query(
        "UPDATE skill_attachment_proposals SET stable_skill_name = ?1, content_identity_json = ?2, content_identity_digest = ?3 WHERE proposal_id = ?4",
    )
    .bind(LEGACY_NAME)
    .bind(legacy_identity.to_string())
    .bind(LEGACY_DIGEST)
    .bind(&proposal_id)
    .execute(&pool)
    .await?;
    assert_eq!(updated.rows_affected(), 1);
    pool.close().await;

    let reopened = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .build_memory_aware()
        .await?;
    let state = reopened
        .get_session_skill_state_for_test(GetSessionSkillStateRequest {
            session_id: session.session_id.clone(),
        })
        .await?;
    assert_eq!(state.active()[0].stable_skill_name(), LEGACY_NAME);
    let usage = reopened
        .get_session_skill_usage_for_test(zen_agent_app::GetSessionSkillUsageRequest {
            session_id: session.session_id.clone(),
            page_size: 100,
            page_token: None,
            refresh: true,
        })
        .await?;
    let legacy_item = usage
        .items
        .iter()
        .find(|item| item.skill_name == LEGACY_NAME)
        .expect("stored legacy attachment in session usage");
    assert_eq!(
        legacy_item.selection,
        zen_agent_app::SkillUsageSelection::Stale
    );
    assert!(legacy_item.capabilities.can_remove);
    reopened
        .session()
        .submit_prompt(session.session_id.clone(), "after upgrade".to_owned())
        .await?;
    let events = reopened
        .session_event_watch_runner()
        .list_runtime_events_after_bounded(session.session_id.clone(), 0, 64)
        .await?;
    assert!(events.iter().any(|event| {
        event.event_kind == "SkillContextSkipped"
            && serde_json::from_str::<serde_json::Value>(&event.payload_json)
                .is_ok_and(|payload| payload["skill_name"] == LEGACY_NAME)
    }));
    let usage_after_turn = reopened
        .get_session_skill_usage_for_test(zen_agent_app::GetSessionSkillUsageRequest {
            session_id: session.session_id.clone(),
            page_size: 100,
            page_token: None,
            refresh: false,
        })
        .await?;
    assert!(usage_after_turn.evidence_available);
    assert!(usage_after_turn.items.iter().any(|item| {
        item.skill_name == LEGACY_NAME
            && item.last_turn == zen_agent_app::SkillUsageLastTurn::Skipped
    }));

    let stale = reopened
        .resolve_skill_attachment_proposal_for_test(ResolveSkillAttachmentProposalRequest {
            session_id: session.session_id.clone(),
            proposal_id,
            decision: ResolveSkillAttachmentProposalDecision::Accept,
            expected_revision: state.revision(),
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await?;
    assert_eq!(stale.posture(), "stale");
    assert_eq!(stale.state().revision(), state.revision());
    assert_eq!(stale.state().active(), state.active());
    assert!(stale.state().pending().is_empty());

    let detached = reopened
        .detach_session_skill_for_test(DetachSessionSkillRequest {
            session_id: session.session_id,
            skill_name: LEGACY_NAME.to_owned(),
            expected_revision: state.revision(),
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await?;
    assert_eq!(detached.posture(), "detached");
    assert!(detached.state().active().is_empty());
    Ok(())
}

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

#[tokio::test]
async fn interrupt_cancel_paths_leave_persisted_session_skill_state_unchanged() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;
    let session = app.session().start_session().await?;
    app.attach_session_skill_direct_for_test(AttachSessionSkillDirectRequest {
        session_id: session.session_id.clone(),
        skill_name: "skill.safe-execution".to_owned(),
        expected_revision: 0,
        operator_source: SessionSkillOperatorSource::Api,
    })
    .await?;
    app.session()
        .interrupt_session(session.session_id.clone())
        .await?;
    assert!(app
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "blocked while interrupted".to_owned()
        )
        .await
        .is_err());
    app.session()
        .resume_session(session.session_id.clone())
        .await?;
    let _ = app
        .session()
        .cancel_turn(CancelTurnInput {
            session_id: session.session_id.clone(),
            turn_id: uuid::Uuid::new_v4().to_string(),
            reason: "operator cancellation probe".to_owned(),
            request_id: uuid::Uuid::new_v4().to_string(),
        })
        .await?;
    let state = app
        .get_session_skill_state_for_test(GetSessionSkillStateRequest {
            session_id: session.session_id,
        })
        .await?;
    assert_eq!(state.revision(), 1);
    assert_eq!(state.active().len(), 1);
    Ok(())
}
