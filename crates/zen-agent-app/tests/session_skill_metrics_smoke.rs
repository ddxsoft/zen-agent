use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::inspect_session_skill_metrics;
use zen_agent_domain::{
    RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId, SessionLifecycleState,
    SessionRecord,
};
use zen_agent_ports::{RuntimeEventStorePort, SessionStorePort};

#[tokio::test]
async fn session_skill_metrics_are_bounded_aggregate_and_private() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp
        .path()
        .join("metrics.sqlite3")
        .to_string_lossy()
        .replace('\\', "/");
    let store = SqliteRuntimeStateStore::connect(&format!("sqlite://{path}")).await?;
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session_id.clone(),
            workspace_id: "workspace-1".to_owned(),
            authorization_root: temp.path().to_path_buf(),
            working_directory: temp.path().to_path_buf(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let events = [
        (
            RuntimeEventKind::SkillRecommendationViewed,
            serde_json::json!({"reason_codes":["skill.discovery.viewed"]}),
        ),
        (
            RuntimeEventKind::SkillPreviewed,
            serde_json::json!({"preview_output_bytes":321,"reason_codes":["skill.preview.ready"]}),
        ),
        (
            RuntimeEventKind::SkillPromptIndexMeasured,
            serde_json::json!({"rendered_bytes":123,"entry_count":2}),
        ),
        (
            RuntimeEventKind::SessionSkillStateRestored,
            serde_json::json!({"active_count":2,"revision":4}),
        ),
    ];
    for (index, (kind, payload)) in events.into_iter().enumerate() {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no: index as i64 + 1,
                event_kind: kind,
                payload_json: payload.to_string(),
                recorded_at: now,
            })
            .await?;
    }

    let rollup = inspect_session_skill_metrics(&store, now).await?;
    assert_eq!(rollup.recommendation_viewed_count, 1);
    assert_eq!(rollup.previewed_count, 1);
    assert_eq!(rollup.preview_output_bytes, 321);
    assert_eq!(rollup.prompt_index_bytes, 123);
    assert_eq!(rollup.restored_active_session_count, 1);
    assert!(rollup
        .reason_histogram
        .windows(2)
        .all(|items| items[0].reason_code <= items[1].reason_code));
    let rendered = format!("{rollup:?}");
    for sentinel in [
        "raw_prompt",
        "skill_body",
        "credential_value",
        "absolute_path",
    ] {
        assert!(!rendered.contains(sentinel));
    }
    Ok(())
}
