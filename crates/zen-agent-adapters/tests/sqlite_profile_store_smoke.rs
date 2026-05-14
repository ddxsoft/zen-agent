use anyhow::Result;
use std::path::PathBuf;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ExperienceRecordId, ProfileFact, ProfileFactId, ProfileFactKind, ProfileFactScope,
    ProfileFactState,
};
use zen_agent_ports::ProfileFactStorePort;

#[tokio::test]
async fn sqlite_profile_store_persists_profile_fact_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("profile-store");
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let fact = make_user_fact("preference.output.concise_plans", ProfileFactState::Active);
    first.upsert_profile_fact(fact.clone()).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let by_id = reopened
        .get_profile_fact(&fact.profile_fact_id)
        .await?
        .expect("profile by id");
    assert_eq!(by_id.profile_key, fact.profile_key);
    assert_eq!(by_id.kind.as_str(), "PREFERENCE");

    let by_key = reopened
        .get_profile_fact_by_key(&fact.profile_key)
        .await?
        .expect("profile by key");
    assert_eq!(by_key.profile_fact_id, fact.profile_fact_id);
    Ok(())
}

#[tokio::test]
async fn sqlite_profile_store_lists_only_active_context_facts() -> Result<()> {
    let db_url = temp_sqlite_database_url("profile-context");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let user_fact = make_user_fact("preference.output.concise_plans", ProfileFactState::Active);
    let workspace_fact = make_workspace_fact(
        "workspace.default.validation_commands",
        "default",
        ProfileFactState::Active,
    );
    let other_workspace_fact = make_workspace_fact(
        "workspace.other.validation_commands",
        "other",
        ProfileFactState::Active,
    );
    let disabled_fact = make_user_fact("risk.approval.denied_actions", ProfileFactState::Disabled);

    store.upsert_profile_fact(user_fact).await?;
    store.upsert_profile_fact(workspace_fact).await?;
    store.upsert_profile_fact(other_workspace_fact).await?;
    store.upsert_profile_fact(disabled_fact).await?;

    let facts = store
        .list_active_profile_facts_for_context("default", 16)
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
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let first = make_user_fact("preference.output.concise_plans", ProfileFactState::Active);
    let second = make_workspace_fact(
        "workspace.default.validation_commands",
        "default",
        ProfileFactState::Candidate,
    );

    store.upsert_profile_fact(first.clone()).await?;
    store.upsert_profile_fact(second.clone()).await?;

    let disabled = store
        .disable_profile_fact(&first.profile_fact_id, "operator disabled".to_owned())
        .await?
        .expect("disabled fact");
    assert_eq!(disabled.state, ProfileFactState::Disabled);
    assert_eq!(
        disabled.disabled_reason.as_deref(),
        Some("operator disabled")
    );

    let active = store
        .list_active_profile_facts_for_context("default", 16)
        .await?;
    assert!(active
        .iter()
        .all(|fact| fact.profile_fact_id != first.profile_fact_id));

    let reset_count = store.reset_profile_facts().await?;
    assert_eq!(reset_count, 2);

    let facts = store.list_profile_facts(None, 16).await?;
    assert_eq!(facts.len(), 2);
    assert!(facts
        .iter()
        .all(|fact| fact.state == ProfileFactState::Reset));
    Ok(())
}

#[tokio::test]
async fn sqlite_profile_store_lists_latest_facts_first_with_limit() -> Result<()> {
    let db_url = temp_sqlite_database_url("profile-order");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let mut first = make_user_fact("preference.output.concise_plans", ProfileFactState::Active);
    first.updated_at = OffsetDateTime::UNIX_EPOCH;

    let mut second = make_user_fact("risk.approval.denied_actions", ProfileFactState::Candidate);
    second.created_at = OffsetDateTime::UNIX_EPOCH + Duration::seconds(1);
    second.updated_at = OffsetDateTime::UNIX_EPOCH + Duration::seconds(1);

    store.upsert_profile_fact(first).await?;
    store.upsert_profile_fact(second).await?;

    let facts = store.list_profile_facts(None, 1).await?;
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].profile_key, "risk.approval.denied_actions");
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

fn make_user_fact(profile_key: &str, state: ProfileFactState) -> ProfileFact {
    let now = OffsetDateTime::now_utc();
    ProfileFact {
        profile_fact_id: ProfileFactId(Uuid::new_v4()),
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
    profile_key: &str,
    workspace_id: &str,
    state: ProfileFactState,
) -> ProfileFact {
    let now = OffsetDateTime::now_utc();
    ProfileFact {
        profile_fact_id: ProfileFactId(Uuid::new_v4()),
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
