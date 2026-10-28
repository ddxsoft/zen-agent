use anyhow::Result;
use tempfile::NamedTempFile;
use tokio::sync::{Mutex, MutexGuard};
use zen_agent_adapters::{CredentialDefinition, LocalCredentialPool};
use zen_agent_domain::{CredentialKind, CredentialReference, CredentialScope, CredentialState};
use zen_agent_ports::{CredentialLookupRequest, CredentialPoolPort, CredentialReadinessQuery};

static ENV_LOCK: Mutex<()> = Mutex::const_new(());

#[tokio::test]
async fn only_explicitly_selected_provider_env_api_key_can_resolve() -> Result<()> {
    let _guard = env_lock().await;
    let key = "ZEN_AGENT_TEST_SELECTED_WEB_KEY";
    std::env::set_var(key, "synthetic-selected-web-secret");
    let selected = CredentialReference::new("tavily.selected")?;
    let other = CredentialReference::new("provider.unselected")?;
    let pool = LocalCredentialPool::new(vec![
        CredentialDefinition::env(
            selected.clone(),
            CredentialScope::Provider,
            CredentialKind::ApiKey,
            key,
        ),
        CredentialDefinition::env(
            other.clone(),
            CredentialScope::Provider,
            CredentialKind::ApiKey,
            key,
        ),
    ]);
    let lookup = CredentialLookupRequest {
        credential_ref: selected.clone(),
    };
    assert!(pool.resolve_secret(lookup.clone()).await.is_err());
    let pool = pool.with_provider_env_api_key(selected)?;
    let resolved = pool.resolve_secret(lookup.clone()).await;
    let other_rejected = pool
        .resolve_secret(CredentialLookupRequest {
            credential_ref: other.clone(),
        })
        .await
        .is_err();
    let second_opt_in_rejected = pool.clone().with_provider_env_api_key(other).is_err();
    std::env::remove_var(key);
    let resolved = resolved?;
    assert!(resolved.expose() == "synthetic-selected-web-secret");
    assert!(other_rejected);
    assert!(second_opt_in_rejected);
    assert!(pool.resolve_secret(lookup).await.is_err());
    assert!(!format!(
        "{:?}",
        pool.readiness_snapshot(CredentialReadinessQuery::default())
            .await?
    )
    .contains(resolved.expose()));
    Ok(())
}

#[test]
fn provider_secret_opt_in_rejects_unknown_wrong_scope_kind_and_source() -> Result<()> {
    let reference = CredentialReference::new("tavily.selected")?;
    assert!(LocalCredentialPool::empty()
        .with_provider_env_api_key(reference.clone())
        .is_err());
    let mut disabled = CredentialDefinition::env(
        reference.clone(),
        CredentialScope::Provider,
        CredentialKind::ApiKey,
        "UNREAD_DISABLED_KEY",
    );
    disabled.disabled = true;
    for definition in [
        disabled,
        CredentialDefinition::env(
            reference.clone(),
            CredentialScope::Workspace,
            CredentialKind::ApiKey,
            "UNREAD_KEY",
        ),
        CredentialDefinition::env(
            reference.clone(),
            CredentialScope::Provider,
            CredentialKind::BearerToken,
            "UNREAD_KEY",
        ),
        CredentialDefinition::file_ref(
            reference.clone(),
            CredentialScope::Provider,
            "unread-secret-file".into(),
        ),
    ] {
        assert!(LocalCredentialPool::new(vec![definition])
            .with_provider_env_api_key(reference.clone())
            .is_err());
    }
    Ok(())
}

async fn env_lock() -> MutexGuard<'static, ()> {
    ENV_LOCK.lock().await
}

#[tokio::test]
async fn env_credential_reports_configured_without_secret_value() -> Result<()> {
    let _guard = env_lock().await;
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
    let _guard = env_lock().await;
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

#[tokio::test]
async fn mcp_env_credential_resolves_only_for_matching_mcp_reference() -> Result<()> {
    let _guard = env_lock().await;
    std::env::set_var("ZEN_AGENT_TEST_MCP_SECRET", "sk-live-secret");
    let pool = LocalCredentialPool::new(vec![CredentialDefinition::env(
        CredentialReference::new("credential.mcp.docs")?,
        CredentialScope::Mcp,
        CredentialKind::ApiKey,
        "ZEN_AGENT_TEST_MCP_SECRET",
    )]);

    let secret = pool
        .resolve_secret(CredentialLookupRequest {
            credential_ref: CredentialReference::new("credential.mcp.docs")?,
        })
        .await?;

    assert_eq!(secret.expose(), "sk-live-secret");
    std::env::remove_var("ZEN_AGENT_TEST_MCP_SECRET");
    Ok(())
}

#[tokio::test]
async fn mcp_secret_resolution_rejects_missing_disabled_and_non_mcp_references() -> Result<()> {
    let _guard = env_lock().await;
    std::env::remove_var("ZEN_AGENT_TEST_MCP_MISSING");
    let mut disabled = CredentialDefinition::env(
        CredentialReference::new("credential.mcp.disabled")?,
        CredentialScope::Mcp,
        CredentialKind::ApiKey,
        "ZEN_AGENT_TEST_MCP_DISABLED",
    );
    disabled.disabled = true;
    let pool = LocalCredentialPool::new(vec![
        CredentialDefinition::env(
            CredentialReference::new("credential.mcp.missing")?,
            CredentialScope::Mcp,
            CredentialKind::ApiKey,
            "ZEN_AGENT_TEST_MCP_MISSING",
        ),
        disabled,
        CredentialDefinition::env(
            CredentialReference::new("provider.openai.default")?,
            CredentialScope::Provider,
            CredentialKind::ApiKey,
            "ZEN_AGENT_TEST_MCP_SECRET",
        ),
    ]);

    for (credential_ref, reason) in [
        ("credential.mcp.missing", "mcp.operator.credential.missing"),
        ("credential.mcp.disabled", "credential.disabled"),
        ("provider.openai.default", "mcp.operator.credential.missing"),
        ("credential.mcp.unknown", "mcp.operator.credential.missing"),
    ] {
        let result = pool
            .resolve_secret(CredentialLookupRequest {
                credential_ref: CredentialReference::new(credential_ref)?,
            })
            .await;
        assert!(result.is_err(), "reference must not resolve");
        let error = match result {
            Ok(_) => unreachable!("checked above"),
            Err(error) => error,
        };
        let message = error.to_string();
        assert!(message.contains(reason), "{message}");
        assert!(message.contains(credential_ref), "{message}");
        assert!(!message.contains("sk-live-secret"), "{message}");
    }
    Ok(())
}
