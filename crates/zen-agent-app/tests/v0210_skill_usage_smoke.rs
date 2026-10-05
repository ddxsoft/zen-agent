use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId, SessionLifecycleState,
    SessionRecord, TaskId, TaskLifecycleState, TaskRecord,
};
use zen_agent_ports::{
    RuntimeEventStorePort, SessionStorePort, SkillTurnEvidenceQuery, TaskStorePort,
};

#[tokio::test]
async fn usage_latest_root_binding_does_not_choose_a_more_recent_child() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    store
        .create_session(SessionRecord {
            session_id: session_id.clone(),
            workspace_id: "workspace-1".into(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let mut roots = Vec::new();
    for (index, turn) in ["A", "B", "child-B"].iter().enumerate() {
        roots.push(
            store
                .create_task(TaskRecord {
                    task_id: TaskId(Uuid::new_v4()),
                    session_id: session_id.clone(),
                    turn_id: (*turn).into(),
                    workspace_id: "workspace-1".into(),
                    input_text: "private".into(),
                    lifecycle_state: TaskLifecycleState::Completed,
                    created_at: now + time::Duration::seconds(index as i64),
                    updated_at: now,
                })
                .await?,
        );
    }
    for (kind, payload) in [
        (
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::json!({"turn_id":"A","prompt_text":"private A"}),
        ),
        (
            RuntimeEventKind::SkillContextAttached,
            serde_json::json!({"task_id":roots[0].task_id.0.to_string(),"skill_name":"skill.old"}),
        ),
        (
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::json!({"turn_id":"B","prompt_text":"private B"}),
        ),
        (
            RuntimeEventKind::SkillContextAttached,
            serde_json::json!({"task_id":roots[2].task_id.0.to_string(),"skill_name":"skill.child"}),
        ),
    ] {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no: 0,
                event_kind: kind,
                payload_json: payload.to_string(),
                recorded_at: now,
            })
            .await?;
    }
    let latest = store
        .get_latest_submitted_skill_turn(&session_id)
        .await?
        .expect("latest submitted");
    let root = store
        .get_task_for_turn(&session_id, &latest.turn_id)
        .await?
        .expect("exact root");
    assert_eq!(root.task_id, roots[1].task_id);
    assert_eq!(
        store
            .get_latest_task_for_session(&session_id)
            .await?
            .expect("latest task")
            .task_id,
        roots[2].task_id
    );
    let evidence = store
        .read_skill_turn_evidence(&SkillTurnEvidenceQuery {
            session_id,
            after_sequence_no: latest.prompt_sequence_no,
            through_sequence_no: latest.through_sequence_no,
            limit: 4096,
        })
        .await?;
    assert!(!evidence.payload_unavailable && !evidence.has_more);
    assert!(evidence
        .events
        .iter()
        .all(|event| !event.payload_json.contains("skill.old")));
    assert!(evidence
        .events
        .iter()
        .all(
            |event| serde_json::from_str::<serde_json::Value>(&event.payload_json).unwrap()
                ["task_id"]
                != root.task_id.0.to_string()
        ));
    Ok(())
}
