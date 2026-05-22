use anyhow::Result;
use std::sync::{Mutex, MutexGuard};
use tempfile::NamedTempFile;
use zen_agent_adapters::{CredentialDefinition, LocalCredentialPool};
use zen_agent_domain::{CredentialKind, CredentialReference, CredentialScope, CredentialState};
use zen_agent_ports::{CredentialPoolPort, CredentialReadinessQuery};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn env_lock() -> MutexGuard<'static, ()> {
    ENV_LOCK.lock().expect("env lock poisoned")
}

#[tokio::test]
async fn env_credential_reports_configured_without_secret_value() -> Result<()> {
    let _guard = env_lock();
    std::env::set_var("ZEN_AGENT_TEST_M2_API_KEY", "sk-m2-secret-value");
    let pool = LocalCredentialPool::new(vec![CredentialDefinition::env(
        CredentialReference::new("provider.openai.default")?,
        CredentialScope::Provider,
        CredentialKind::ApiKey,
        "ZEN_AGENT_TEST_M2_API_KEY",
    )]);

    let snapshot = pool
        .readiness_snapshot(CredentialReadinessQuery {
            scope: Some(CredentialScope::Provider),
        })
        .await?;
    let json = format!("{snapshot:?}");

    assert_eq!(snapshot.configured_count, 1);
    assert_eq!(snapshot.references[0].state, CredentialState::Configured);
    assert_eq!(
        snapshot.references[0].missing_env_key.as_deref(),
        Some("ZEN_AGENT_TEST_M2_API_KEY")
    );
    assert!(json.contains("provider.openai.default"));
    assert!(json.contains("redacted"));
    assert!(!json.contains("sk-m2-secret-value"));
    std::env::remove_var("ZEN_AGENT_TEST_M2_API_KEY");
    Ok(())
}

#[tokio::test]
async fn env_credential_reports_missing_env_key_without_reading_secret() -> Result<()> {
    let _guard = env_lock();
    std::env::remove_var("ZEN_AGENT_TEST_M2_MISSING");
    let pool = LocalCredentialPool::new(vec![CredentialDefinition::env(
        CredentialReference::new("provider.missing.default")?,
        CredentialScope::Provider,
        CredentialKind::ApiKey,
        "ZEN_AGENT_TEST_M2_MISSING",
    )]);

    let snapshot = pool
        .readiness_snapshot(CredentialReadinessQuery::default())
        .await?;

    assert_eq!(snapshot.missing_count, 1);
    assert_eq!(snapshot.references[0].state, CredentialState::Missing);
    assert_eq!(
        snapshot.references[0].reason_code.as_deref(),
        Some("credential.missing_env_key")
    );
    Ok(())
}

#[tokio::test]
async fn disabled_file_and_test_stub_states_are_redacted_metadata_only() -> Result<()> {
    let secret_file = NamedTempFile::new()?;
    std::fs::write(secret_file.path(), "file-secret-value")?;
    let missing_path = secret_file.path().with_extension("missing");
    let pool = LocalCredentialPool::new(vec![
        CredentialDefinition::file_ref(
            CredentialReference::new("workspace.file.configured")?,
            CredentialScope::Workspace,
            secret_file.path().to_path_buf(),
        ),
        CredentialDefinition::file_ref(
            CredentialReference::new("workspace.file.missing")?,
            CredentialScope::Workspace,
            missing_path,
        ),
        CredentialDefinition::test_stub(
            CredentialReference::new("provider.stub.disabled")?,
            CredentialScope::Provider,
            CredentialState::Disabled,
            Some("credential.disabled_by_test".to_owned()),
        ),
    ]);

    let snapshot = pool
        .readiness_snapshot(CredentialReadinessQuery::default())
        .await?;
    let json = format!("{snapshot:?}");

    assert_eq!(snapshot.total_count, 3);
    assert_eq!(snapshot.configured_count, 1);
    assert_eq!(snapshot.missing_count, 1);
    assert_eq!(snapshot.disabled_count, 1);
    assert!(json.contains("workspace.file.configured"));
    assert!(!json.contains("file-secret-value"));
    Ok(())
}
