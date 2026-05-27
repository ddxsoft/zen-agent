use anyhow::Result;
use std::path::PathBuf;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ProviderApiFormat, ProviderAuthSource, ProviderModelDescriptor, ProviderProfile,
    ProviderProfileId, ProviderProfileName, ProviderProfileReadinessState,
};
use zen_agent_ports::{
    ProviderProfileStorePort, SwitchActiveModelRequest, SwitchActiveProfileRequest,
};

#[tokio::test]
async fn sqlite_provider_profile_store_persists_active_profile_and_model() -> Result<()> {
    let db_url = temp_sqlite_database_url("provider-profile");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let primary = profile("local-stub", "stub", "stub")?;
    let secondary = profile("backup-stub", "stub", "stub-alt")?;

    store.upsert_provider_profile(primary).await?;
    store.upsert_provider_profile(secondary).await?;

    assert_eq!(store.list_provider_profiles().await?.len(), 2);
    let switched = store
        .switch_active_provider_profile(SwitchActiveProfileRequest {
            profile_name: ProviderProfileName::new("backup-stub")?,
        })
        .await?
        .expect("switched profile");
    assert_eq!(switched.profile_name.as_str(), "backup-stub");

    let model_switched = store
        .switch_active_model(SwitchActiveModelRequest {
            profile_name: ProviderProfileName::new("backup-stub")?,
            model: "stub".to_owned(),
        })
        .await?
        .expect("switched model");
    assert_eq!(model_switched.active_model, "stub");
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let active = reopened
        .get_active_provider_profile()
        .await?
        .expect("active profile");
    assert_eq!(active.profile_name.as_str(), "backup-stub");
    assert_eq!(active.active_model, "stub");
    Ok(())
}

#[tokio::test]
async fn sqlite_provider_profile_store_persists_anthropic_api_version() -> Result<()> {
    let db_url = temp_sqlite_database_url("provider-profile-anthropic");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let profile = ProviderProfile::new(
        ProviderProfileId(Uuid::new_v4()),
        ProviderProfileName::new("anthropic-default")?,
        "anthropic".to_owned(),
        ProviderApiFormat::AnthropicCompatible,
        ProviderAuthSource::CredentialRef,
        Some(zen_agent_domain::CredentialReference::new(
            "provider.anthropic.default",
        )?),
        Some("https://api.anthropic.com".to_owned()),
        Some("2023-06-01".to_owned()),
        "claude-sonnet".to_owned(),
        "claude-sonnet".to_owned(),
        vec![ProviderModelDescriptor::new(
            "claude-sonnet",
            "Claude Sonnet",
            Some(200_000),
            true,
            false,
        )],
        "supported".to_owned(),
        None,
        "unsupported".to_owned(),
        Some("not_enabled_in_m1".to_owned()),
        200_000,
        160_000,
        ProviderProfileReadinessState::Ready,
        Some("provider.anthropic.default".to_owned()),
    )?;

    store.upsert_provider_profile(profile).await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let reloaded = reopened
        .get_provider_profile_by_name(&ProviderProfileName::new("anthropic-default")?)
        .await?
        .expect("anthropic profile");
    assert_eq!(reloaded.api_format.as_str(), "anthropic_compatible");
    assert_eq!(reloaded.api_version.as_deref(), Some("2023-06-01"));
    assert_eq!(reloaded.provider_family().as_str(), "anthropic");
    Ok(())
}

fn profile(name: &str, default_model: &str, active_model: &str) -> Result<ProviderProfile> {
    ProviderProfile::new(
        ProviderProfileId(Uuid::new_v4()),
        ProviderProfileName::new(name)?,
        "stub".to_owned(),
        ProviderApiFormat::Stub,
        ProviderAuthSource::None,
        None,
        None,
        None,
        default_model.to_owned(),
        active_model.to_owned(),
        vec![
            ProviderModelDescriptor::new("stub", "Stub", Some(8_000), true, true),
            ProviderModelDescriptor::new("stub-alt", "Stub Alt", Some(4_000), false, true),
        ],
        "supported".to_owned(),
        None,
        "supported".to_owned(),
        None,
        8_000,
        6_000,
        ProviderProfileReadinessState::Ready,
        None,
    )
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
