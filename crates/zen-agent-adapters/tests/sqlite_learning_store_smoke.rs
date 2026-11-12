use anyhow::Result;
use std::path::PathBuf;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ExperienceExtractionStatus, ExperienceOutcome, ExperienceRecord, ExperienceRecordId,
    LearningIntent, LearningIntentId, LearningIntentKind, LearningIntentReviewState,
    LearningIntentRiskLabel, LearningIntentSourceLink, LearningSignal, LearningSignalKind,
    SessionId, SessionLifecycleState, SessionRecord, TaskId, TaskLifecycleState, TaskRecord,
};
use zen_agent_ports::{
    ExperienceRecordStorePort, LearningIntentStorePort, SessionStorePort, TaskStorePort,
};

#[tokio::test]
async fn sqlite_learning_store_persists_experience_record_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("learning-store");
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_session();
    let task = make_task(session.session_id.clone());
    first.create_session(session.clone()).await?;
    first.create_task(task.clone()).await?;

    let record = make_experience(session.session_id.clone(), task.task_id.clone());
    first.create_experience_record(record.clone()).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let by_task = reopened
        .get_experience_record_for_task(&task.task_id)
        .await?
        .expect("experience by task");
    assert_eq!(by_task.experience_id, record.experience_id);
    assert_eq!(by_task.outcome.as_str(), "SUCCEEDED");
    assert_eq!(by_task.signals[0].kind.as_str(), "task_succeeded");

    let by_session = reopened
        .list_experience_records_for_session(&session.session_id, 8)
        .await?;
    assert_eq!(by_session.len(), 1);
    Ok(())
}

#[tokio::test]
async fn sqlite_learning_store_rejects_duplicate_task_experience() -> Result<()> {
    let db_url = temp_sqlite_database_url("learning-store-duplicate");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_session();
    let task = make_task(session.session_id.clone());
    store.create_session(session.clone()).await?;
    store.create_task(task.clone()).await?;

    let first = make_experience(session.session_id.clone(), task.task_id.clone());
    let mut second = make_experience(session.session_id, task.task_id);
    second.experience_id = ExperienceRecordId(Uuid::new_v4());

    store.create_experience_record(first).await?;
    let err = store
        .create_experience_record(second)
        .await
        .expect_err("one experience per task in M1");
    assert!(err.to_string().contains("UNIQUE") || err.to_string().contains("unique"));
    Ok(())
}

#[tokio::test]
async fn sqlite_learning_store_lists_latest_experience_first_with_limit() -> Result<()> {
    let db_url = temp_sqlite_database_url("learning-store-order");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_session();
    let first_task = make_task(session.session_id.clone());
    let second_task = make_task(session.session_id.clone());
    store.create_session(session.clone()).await?;
    store.create_task(first_task.clone()).await?;
    store.create_task(second_task.clone()).await?;

    let mut first = make_experience(session.session_id.clone(), first_task.task_id);
    first.summary = "First task succeeded.".to_owned();
    first.updated_at = OffsetDateTime::UNIX_EPOCH;
    let mut second = make_experience(session.session_id.clone(), second_task.task_id);
    second.summary = "Second task succeeded.".to_owned();
    second.created_at = OffsetDateTime::UNIX_EPOCH + Duration::seconds(1);
    second.updated_at = OffsetDateTime::UNIX_EPOCH + Duration::seconds(1);

    store.create_experience_record(first).await?;
    store.create_experience_record(second).await?;

    let records = store
        .list_experience_records_for_session(&session.session_id, 1)
        .await?;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].summary, "Second task succeeded.");
    Ok(())
}

#[tokio::test]
async fn sqlite_learning_intent_dedupes_by_workspace_and_key() -> Result<()> {
    let db_url = temp_sqlite_database_url("v053-m2-learning-intent-dedupe");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let first = make_learning_intent("default", "profile:key:one");
    let second = LearningIntent {
        learning_intent_id: LearningIntentId(Uuid::new_v4()),
        proposed_content: "same dedupe key should not create a second active intent".to_owned(),
        ..first.clone()
    };

    store.upsert_learning_intent(first.clone()).await?;
    store.upsert_learning_intent(second).await?;

    let loaded = store
        .get_learning_intent_by_dedupe_key("default", "profile:key:one")
        .await?
        .expect("intent by dedupe key");
    assert_eq!(loaded.learning_intent_id, first.learning_intent_id);
    Ok(())
}

#[tokio::test]
async fn sqlite_learning_intent_persists_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("v053-m2-learning-intent-reopen");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let intent = make_learning_intent("default", "profile:key:reopen");
    store.upsert_learning_intent(intent.clone()).await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened
        .get_learning_intent(&intent.learning_intent_id)
        .await?
        .expect("intent after reopen");
    assert_eq!(loaded.dedupe_key, "profile:key:reopen");
    assert_eq!(loaded.kind.as_str(), "PROFILE_FACT_UPDATE");
    assert_eq!(loaded.source_links.len(), 1);
    Ok(())
}

#[tokio::test]
async fn sqlite_learning_intent_lists_by_state_latest_first() -> Result<()> {
    let db_url = temp_sqlite_database_url("v053-m2-learning-intent-list");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let first = make_learning_intent("default", "profile:key:first");
    let mut second = make_learning_intent("default", "profile:key:second");
    second.updated_at = OffsetDateTime::UNIX_EPOCH + Duration::seconds(5);

    store.upsert_learning_intent(first).await?;
    store.upsert_learning_intent(second.clone()).await?;

    let listed = store
        .list_learning_intents("default", Some(LearningIntentReviewState::PendingReview), 1)
        .await?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].learning_intent_id, second.learning_intent_id);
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

fn make_session() -> SessionRecord {
    let now = OffsetDateTime::now_utc();
    SessionRecord {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        authorization_root: std::env::temp_dir(),
        working_directory: std::env::temp_dir(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    }
}

fn make_task(session_id: SessionId) -> TaskRecord {
    let now = OffsetDateTime::now_utc();
    TaskRecord {
        task_id: TaskId(Uuid::new_v4()),
        session_id,
        turn_id: String::new(),
        workspace_id: "default".to_owned(),
        input_text: "hello learning".to_owned(),
        lifecycle_state: TaskLifecycleState::Completed,
        created_at: now,
        updated_at: now,
    }
}

fn make_experience(session_id: SessionId, task_id: TaskId) -> ExperienceRecord {
    let now = OffsetDateTime::now_utc();
    ExperienceRecord {
        experience_id: ExperienceRecordId(Uuid::new_v4()),
        session_id,
        task_id,
        outcome: ExperienceOutcome::Succeeded,
        extraction_status: ExperienceExtractionStatus::Extracted,
        source_first_sequence_no: 1,
        source_last_sequence_no: 3,
        summary: "Task succeeded.".to_owned(),
        signals: vec![LearningSignal {
            kind: LearningSignalKind::TaskSucceeded,
            detail: "task_state=COMPLETED".to_owned(),
        }],
        confidence: 100,
        created_at: now,
        updated_at: now,
    }
}

fn make_learning_intent(workspace_id: &str, dedupe_key: &str) -> LearningIntent {
    LearningIntent::new(
        LearningIntentId(Uuid::new_v4()),
        workspace_id,
        LearningIntentKind::ProfileFactUpdate,
        "Prefer concise implementation plans.",
        88,
        LearningIntentRiskLabel::Low,
        dedupe_key,
        vec![LearningIntentSourceLink::experience(ExperienceRecordId(
            Uuid::new_v4(),
        ))],
        Some(SessionId(Uuid::new_v4())),
        Some(TaskId(Uuid::new_v4())),
        None,
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect("valid learning intent")
}
