use anyhow::Result;
use std::path::PathBuf;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ExperienceRecordId, ProfileFact, ProfileFactId, ProfileFactKind, ProfileFactScope,
    ProfileFactState, UserId,
};
use zen_agent_ports::ProfileFactStorePort;

#[tokio::test]
async fn sqlite_profile_store_persists_profile_fact_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("profile-store");
    let owner = UserId::local_single_user();
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let fact = make_user_fact(
        owner,
        "preference.output.concise_plans",
        ProfileFactState::Active,
    );
    first.upsert_profile_fact(fact.clone()).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let by_id = reopened
        .get_profile_fact(&owner, &fact.profile_fact_id)
        .await?
        .expect("profile by id");
    assert_eq!(by_id.profile_key, fact.profile_key);
    assert_eq!(by_id.owner_id, owner);
    assert_eq!(by_id.kind.as_str(), "PREFERENCE");

    let by_key = reopened
        .get_profile_fact_by_key(&owner, &fact.profile_key)
        .await?
        .expect("profile by key");
    assert_eq!(by_key.profile_fact_id, fact.profile_fact_id);
    Ok(())
}

#[tokio::test]
async fn sqlite_profile_store_lists_only_active_context_facts() -> Result<()> {
    let db_url = temp_sqlite_database_url("profile-context");
    let owner = UserId::local_single_user();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let user_fact = make_user_fact(
        owner,
        "preference.output.concise_plans",
        ProfileFactState::Active,
    );
    let workspace_fact = make_workspace_fact(
        owner,
        "workspace.default.validation_commands",
        "default",
        ProfileFactState::Active,
    );
    let other_workspace_fact = make_workspace_fact(
        owner,
        "workspace.other.validation_commands",
        "other",
        ProfileFactState::Active,
    );
    let disabled_fact = make_user_fact(
        owner,
        "risk.approval.denied_actions",
        ProfileFactState::Disabled,
    );

    store.upsert_profile_fact(user_fact).await?;
    store.upsert_profile_fact(workspace_fact).await?;
    store.upsert_profile_fact(other_workspace_fact).await?;
    store.upsert_profile_fact(disabled_fact).await?;

    let facts = store
        .list_active_profile_facts_for_context(&owner, "default", 16)
        .await?;
    assert_eq!(facts.len(), 2);
    assert!(facts
        .iter()
        .any(|fact| fact.profile_key == "preference.output.concise_plans"));
    assert!(facts
        .iter()
        .any(|fact| fact.profile_key == "workspace.default.validation_commands"));
    Ok(())
}

#[tokio::test]
async fn sqlite_profile_store_disables_and_resets_profile_facts() -> Result<()> {
    let db_url = temp_sqlite_database_url("profile-disable-reset");
    let owner = UserId::local_single_user();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let first = make_user_fact(
        owner,
        "preference.output.concise_plans",
        ProfileFactState::Active,
    );
    let second = make_workspace_fact(
        owner,
        "workspace.default.validation_commands",
        "default",
        ProfileFactState::Candidate,
    );

    store.upsert_profile_fact(first.clone()).await?;
    store.upsert_profile_fact(second.clone()).await?;

    let disabled = store
        .disable_profile_fact(
            &owner,
            &first.profile_fact_id,
            "operator disabled".to_owned(),
        )
        .await?
        .expect("disabled fact");
    assert_eq!(disabled.state, ProfileFactState::Disabled);
    assert_eq!(
        disabled.disabled_reason.as_deref(),
        Some("operator disabled")
    );

    let active = store
        .list_active_profile_facts_for_context(&owner, "default", 16)
        .await?;
    assert!(active
        .iter()
        .all(|fact| fact.profile_fact_id != first.profile_fact_id));

    let reset_count = store.reset_profile_facts(&owner).await?;
    assert_eq!(reset_count, 2);

    let facts = store.list_profile_facts(&owner, None, 16).await?;
    assert_eq!(facts.len(), 2);
    assert!(facts
        .iter()
        .all(|fact| fact.state == ProfileFactState::Reset));
    Ok(())
}

#[tokio::test]
async fn sqlite_profile_store_lists_latest_facts_first_with_limit() -> Result<()> {
    let db_url = temp_sqlite_database_url("profile-order");
    let owner = UserId::local_single_user();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let mut first = make_user_fact(
        owner,
        "preference.output.concise_plans",
        ProfileFactState::Active,
    );
    first.updated_at = OffsetDateTime::UNIX_EPOCH;

    let mut second = make_user_fact(
        owner,
        "risk.approval.denied_actions",
        ProfileFactState::Candidate,
    );
    second.created_at = OffsetDateTime::UNIX_EPOCH + Duration::seconds(1);
    second.updated_at = OffsetDateTime::UNIX_EPOCH + Duration::seconds(1);

    store.upsert_profile_fact(first).await?;
    store.upsert_profile_fact(second).await?;

    let facts = store.list_profile_facts(&owner, None, 1).await?;
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].profile_key, "risk.approval.denied_actions");
    Ok(())
}

#[tokio::test]
async fn sqlite_profile_store_isolates_owners_with_same_key_and_migrates_legacy_table() -> Result<()>
{
    let db_url = temp_sqlite_database_url("profile-owner-isolation");
    let pool = sqlx::SqlitePool::connect(&format!("{db_url}?mode=rwc")).await?;
    sqlx::query(
        r#"
        CREATE TABLE profile_facts (
            profile_fact_id TEXT PRIMARY KEY,
            profile_key TEXT NOT NULL UNIQUE,
            workspace_id TEXT,
            kind TEXT NOT NULL,
            scope TEXT NOT NULL,
            state TEXT NOT NULL,
            value TEXT NOT NULL,
            explanation TEXT NOT NULL,
            confidence INTEGER NOT NULL,
            stable_evidence_count INTEGER NOT NULL,
            source_experience_ids_json TEXT NOT NULL,
            disabled_reason TEXT,
            reset_at TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            CHECK (kind IN ('PREFERENCE', 'RISK', 'WORKSPACE')),
            CHECK (scope IN ('USER', 'WORKSPACE')),
            CHECK (state IN ('CANDIDATE', 'ACTIVE', 'DISABLED', 'RESET')),
            CHECK (confidence >= 0 AND confidence <= 100),
            CHECK (stable_evidence_count >= 1),
            CHECK (
                (scope = 'USER' AND workspace_id IS NULL) OR
                (scope = 'WORKSPACE' AND workspace_id IS NOT NULL)
            )
        );
        "#,
    )
    .execute(&pool)
    .await?;
    let legacy_id = Uuid::new_v4().to_string();
    sqlx::query(
        r#"
        INSERT INTO profile_facts (
            profile_fact_id, profile_key, workspace_id, kind, scope, state, value,
            explanation, confidence, stable_evidence_count, source_experience_ids_json,
            disabled_reason, reset_at, created_at, updated_at
        )
        VALUES (?1, 'preference.output.concise_plans', NULL, 'PREFERENCE', 'USER', 'ACTIVE',
                'LEGACY_LOCAL_ONLY', 'legacy row', 85, 2, '[]', NULL, NULL,
                '2026-11-24T00:00:00Z', '2026-11-24T00:00:00Z')
        "#,
    )
    .bind(&legacy_id)
    .execute(&pool)
    .await?;
    pool.close().await;

    // First connect migrates legacy schema; second connect verifies idempotency.
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    drop(store);
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let member_a = UserId(Uuid::new_v4());
    let member_b = UserId(Uuid::new_v4());
    let mut fact_a = make_user_fact(
        member_a,
        "preference.output.concise_plans",
        ProfileFactState::Active,
    );
    fact_a.value = "SECRET_PREF_USER_A".to_owned();
    let mut fact_b = make_user_fact(
        member_b,
        "preference.output.concise_plans",
        ProfileFactState::Active,
    );
    fact_b.value = "PUBLIC_PREF_USER_B".to_owned();

    // Same profile_key for Member A and Member B must coexist without overwriting each other or legacy row.
    store.upsert_profile_fact(fact_a.clone()).await?;
    store.upsert_profile_fact(fact_b.clone()).await?;

    let context_a = store
        .list_active_profile_facts_for_context(&member_a, "default", 16)
        .await?;
    assert_eq!(context_a.len(), 1);
    assert_eq!(context_a[0].value, "SECRET_PREF_USER_A");

    let context_b = store
        .list_active_profile_facts_for_context(&member_b, "default", 16)
        .await?;
    assert_eq!(context_b.len(), 1);
    assert_eq!(context_b[0].value, "PUBLIC_PREF_USER_B");

    let legacy_context = store
        .list_active_profile_facts_for_context(&UserId::local_single_user(), "default", 16)
        .await?;
    assert_eq!(legacy_context.len(), 1);
    assert_eq!(legacy_context[0].value, "LEGACY_LOCAL_ONLY");

    // Member B cannot read, disable, or reset Member A's facts.
    assert!(store
        .get_profile_fact(&member_b, &fact_a.profile_fact_id)
        .await?
        .is_none());
    assert!(store
        .disable_profile_fact(
            &member_b,
            &fact_a.profile_fact_id,
            "cross-user attempt".into()
        )
        .await?
        .is_none());
    assert_eq!(store.reset_profile_facts(&member_b).await?, 1);
    let still_active_a = store
        .list_active_profile_facts_for_context(&member_a, "default", 16)
        .await?;
    assert_eq!(still_active_a.len(), 1);
    assert_eq!(still_active_a[0].value, "SECRET_PREF_USER_A");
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

fn make_user_fact(owner_id: UserId, profile_key: &str, state: ProfileFactState) -> ProfileFact {
    let now = OffsetDateTime::now_utc();
    ProfileFact {
        profile_fact_id: ProfileFactId(Uuid::new_v4()),
        owner_id,
        profile_key: profile_key.to_owned(),
        workspace_id: None,
        kind: ProfileFactKind::Preference,
        scope: ProfileFactScope::User,
        state,
        value: "Prefer concise implementation plans.".to_owned(),
        explanation: "Observed in repeated successful planning tasks.".to_owned(),
        confidence: 80,
        stable_evidence_count: 2,
        source_experience_ids: vec![ExperienceRecordId(Uuid::new_v4())],
        disabled_reason: None,
        reset_at: None,
        created_at: now,
        updated_at: now,
    }
}

fn make_workspace_fact(
    owner_id: UserId,
    profile_key: &str,
    workspace_id: &str,
    state: ProfileFactState,
) -> ProfileFact {
    let now = OffsetDateTime::now_utc();
    ProfileFact {
        profile_fact_id: ProfileFactId(Uuid::new_v4()),
        owner_id,
        profile_key: profile_key.to_owned(),
        workspace_id: Some(workspace_id.to_owned()),
        kind: ProfileFactKind::Workspace,
        scope: ProfileFactScope::Workspace,
        state,
        value: "Use cargo test -q before completion.".to_owned(),
        explanation: "Observed in repeated successful workspace validation flows.".to_owned(),
        confidence: 75,
        stable_evidence_count: 2,
        source_experience_ids: vec![ExperienceRecordId(Uuid::new_v4())],
        disabled_reason: None,
        reset_at: None,
        created_at: now,
        updated_at: now,
    }
}
