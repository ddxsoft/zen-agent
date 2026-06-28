use anyhow::Result;
use std::sync::Arc;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{
    CredentialDefinition, InMemoryProtectedSecretBackend, LocalCredentialPool,
    McpOAuthProtectedTokenStore, SqliteRuntimeStateStore,
};
use zen_agent_domain::{
    CredentialKind, CredentialReference, CredentialScope, CredentialSource, McpAuthorizationState,
    McpOAuthAuthorizationRecord, McpOAuthTokenBinding, McpOAuthTokenBindingInput,
    McpOAuthTokenMaterial, McpServerId, WorkspaceId,
};
use zen_agent_ports::{
    CredentialLookupRequest, CredentialPoolPort, CredentialReadinessQuery,
    McpAuthorizationStorePort, McpOAuthTokenStorePort,
};

const CONFIG_DIGEST: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const STALE_CONFIG_DIGEST: &str =
    "2222222222222222222222222222222222222222222222222222222222222222";
const METADATA_DIGEST: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const ACCESS_SENTINEL: &str = "OAUTH_ACCESS_TOKEN_SENTINEL";

#[tokio::test]
async fn mcp_oauth_credential_resolves_only_authorized_exact_binding() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-oauth-credential");
    let authorization_store = Arc::new(SqliteRuntimeStateStore::connect(&db_url).await?);
    let token_store = Arc::new(McpOAuthProtectedTokenStore::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    let binding = sample_binding(CONFIG_DIGEST)?;
    let now = OffsetDateTime::now_utc();

    authorization_store
        .upsert_authorization(McpOAuthAuthorizationRecord::new(
            binding.clone(),
            McpAuthorizationState::Authorized,
            now,
            Some(now + Duration::hours(1)),
            Some("mcp.authorization.authorized".to_owned()),
        )?)
        .await?;
    token_store
        .store_tokens(
            &binding,
            McpOAuthTokenMaterial::new(ACCESS_SENTINEL.to_owned(), None, None)?,
        )
        .await?;

    let pool = LocalCredentialPool::with_mcp_oauth_stores(
        vec![CredentialDefinition::mcp_oauth(
            CredentialReference::new("credential.mcp.docs.oauth")?,
            binding.clone(),
        )],
        authorization_store,
        token_store,
    );

    let secret = pool
        .resolve_secret(CredentialLookupRequest {
            credential_ref: CredentialReference::new("credential.mcp.docs.oauth")?,
        })
        .await?;
    assert_eq!(secret.expose(), ACCESS_SENTINEL);

    let metadata = pool
        .readiness_snapshot(CredentialReadinessQuery {
            scope: Some(CredentialScope::Mcp),
        })
        .await?;
    assert_eq!(metadata.configured_count, 1);
    assert_eq!(
        metadata.references[0].source,
        CredentialSource::LocalEncryptedStore
    );
    assert!(!format!("{metadata:?}").contains(ACCESS_SENTINEL));

    Ok(())
}

#[tokio::test]
async fn mcp_oauth_credential_errors_are_stable_and_redacted() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-oauth-credential-errors");
    let authorization_store = Arc::new(SqliteRuntimeStateStore::connect(&db_url).await?);
    let token_store = Arc::new(McpOAuthProtectedTokenStore::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    let now = OffsetDateTime::now_utc();
    let expired = sample_binding(CONFIG_DIGEST)?;
    let stale = sample_binding(STALE_CONFIG_DIGEST)?;
    let revoked = binding_for_server("revoked", CONFIG_DIGEST)?;

    authorization_store
        .upsert_authorization(McpOAuthAuthorizationRecord::new(
            expired.clone(),
            McpAuthorizationState::Authorized,
            now - Duration::hours(2),
            Some(now - Duration::hours(1)),
            Some("mcp.authorization.authorized".to_owned()),
        )?)
        .await?;
    authorization_store
        .upsert_authorization(McpOAuthAuthorizationRecord::new(
            binding_for_server("stale", CONFIG_DIGEST)?,
            McpAuthorizationState::Authorized,
            now,
            Some(now + Duration::hours(1)),
            Some("mcp.authorization.authorized".to_owned()),
        )?)
        .await?;
    authorization_store
        .upsert_authorization(McpOAuthAuthorizationRecord::new(
            revoked.clone(),
            McpAuthorizationState::Revoked,
            now,
            Some(now + Duration::hours(1)),
            Some("mcp.authorization.revoked".to_owned()),
        )?)
        .await?;
    for binding in [&expired, &stale, &revoked] {
        token_store
            .store_tokens(
                binding,
                McpOAuthTokenMaterial::new(ACCESS_SENTINEL.to_owned(), None, None)?,
            )
            .await?;
    }

    let pool = LocalCredentialPool::with_mcp_oauth_stores(
        vec![
            CredentialDefinition::mcp_oauth(
                CredentialReference::new("credential.mcp.expired.oauth")?,
                expired,
            ),
            CredentialDefinition::mcp_oauth(
                CredentialReference::new("credential.mcp.stale.oauth")?,
                stale,
            ),
            CredentialDefinition::mcp_oauth(
                CredentialReference::new("credential.mcp.revoked.oauth")?,
                revoked,
            ),
        ],
        authorization_store,
        token_store,
    );

    for (credential_ref, expected) in [
        ("credential.mcp.expired.oauth", "mcp.authorization.required"),
        (
            "credential.mcp.stale.oauth",
            "mcp.authorization.binding_stale",
        ),
        ("credential.mcp.revoked.oauth", "mcp.authorization.required"),
    ] {
        let result = pool
            .resolve_secret(CredentialLookupRequest {
                credential_ref: CredentialReference::new(credential_ref)?,
            })
            .await;
        assert!(result.is_err(), "oauth credential must fail");
        let error = match result {
            Ok(_) => unreachable!("checked above"),
            Err(error) => error,
        };
        let rendered = error.to_string();
        assert!(rendered.contains(expected), "{rendered}");
        assert!(!rendered.contains(ACCESS_SENTINEL), "{rendered}");
    }

    Ok(())
}

#[tokio::test]
async fn revoked_oauth_header_binding_is_rejected_even_if_protected_token_remains() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-oauth-revoked-header-binding");
    let authorization_store = Arc::new(SqliteRuntimeStateStore::connect(&db_url).await?);
    let token_store = Arc::new(McpOAuthProtectedTokenStore::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    let binding = sample_binding(CONFIG_DIGEST)?;
    let now = OffsetDateTime::now_utc();

    authorization_store
        .upsert_authorization(McpOAuthAuthorizationRecord::new(
            binding.clone(),
            McpAuthorizationState::Authorized,
            now,
            Some(now + Duration::hours(1)),
            Some("mcp.authorization.authorized".to_owned()),
        )?)
        .await?;
    token_store
        .store_tokens(
            &binding,
            McpOAuthTokenMaterial::new(ACCESS_SENTINEL.to_owned(), None, None)?,
        )
        .await?;
    authorization_store
        .mark_authorization_state(
            &binding,
            McpAuthorizationState::Revoked,
            Some("mcp.authorization.revoked".to_owned()),
            now,
        )
        .await?;

    let pool = LocalCredentialPool::with_mcp_oauth_stores(
        vec![CredentialDefinition::mcp_oauth(
            CredentialReference::new("credential.mcp.docs.oauth")?,
            binding,
        )],
        authorization_store,
        token_store,
    );

    let result = pool
        .resolve_secret(CredentialLookupRequest {
            credential_ref: CredentialReference::new("credential.mcp.docs.oauth")?,
        })
        .await;
    assert!(
        result.is_err(),
        "revoked OAuth binding must not resolve an Authorization header"
    );
    let error = match result {
        Ok(_) => unreachable!("checked above"),
        Err(error) => error,
    };
    let rendered = error.to_string();
    assert!(
        rendered.contains("mcp.authorization.required"),
        "{rendered}"
    );
    assert!(!rendered.contains(ACCESS_SENTINEL), "{rendered}");
    Ok(())
}

#[tokio::test]
async fn generic_readiness_does_not_contact_oauth_token_backend() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-oauth-readiness");
    let authorization_store = Arc::new(SqliteRuntimeStateStore::connect(&db_url).await?);
    let token_store = Arc::new(McpOAuthProtectedTokenStore::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    let pool = LocalCredentialPool::with_mcp_oauth_stores(
        vec![CredentialDefinition::mcp_oauth(
            CredentialReference::new("credential.mcp.docs.oauth")?,
            sample_binding(CONFIG_DIGEST)?,
        )],
        authorization_store,
        token_store,
    );

    let readiness = pool
        .readiness_snapshot(CredentialReadinessQuery {
            scope: Some(CredentialScope::Mcp),
        })
        .await?;
    assert_eq!(readiness.total_count, 1);
    assert_eq!(readiness.references[0].kind, CredentialKind::BearerToken);
    assert!(format!("{readiness:?}").contains("redacted"));
    assert!(!format!("{readiness:?}").contains(ACCESS_SENTINEL));

    Ok(())
}

#[tokio::test]
async fn binding_change_disables_only_matching_server_credential() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-oauth-binding-isolation");
    let authorization_store = Arc::new(SqliteRuntimeStateStore::connect(&db_url).await?);
    let token_store = Arc::new(McpOAuthProtectedTokenStore::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    let now = OffsetDateTime::now_utc();
    let docs_authorized = binding_for_server("docs", CONFIG_DIGEST)?;
    let docs_stale = binding_for_server("docs", STALE_CONFIG_DIGEST)?;
    let files_authorized = binding_for_server("files", CONFIG_DIGEST)?;

    for binding in [&docs_authorized, &files_authorized] {
        authorization_store
            .upsert_authorization(McpOAuthAuthorizationRecord::new(
                binding.clone(),
                McpAuthorizationState::Authorized,
                now,
                Some(now + Duration::hours(1)),
                Some("mcp.authorization.authorized".to_owned()),
            )?)
            .await?;
        token_store
            .store_tokens(
                binding,
                McpOAuthTokenMaterial::new(
                    format!("{}_{}", ACCESS_SENTINEL, binding.server_id.as_str()),
                    None,
                    None,
                )?,
            )
            .await?;
    }

    let pool = LocalCredentialPool::with_mcp_oauth_stores(
        vec![
            CredentialDefinition::mcp_oauth(
                CredentialReference::new("credential.mcp.docs.oauth")?,
                docs_stale,
            ),
            CredentialDefinition::mcp_oauth(
                CredentialReference::new("credential.mcp.files.oauth")?,
                files_authorized,
            ),
        ],
        authorization_store,
        token_store,
    );

    let docs_result = pool
        .resolve_secret(CredentialLookupRequest {
            credential_ref: CredentialReference::new("credential.mcp.docs.oauth")?,
        })
        .await;
    assert!(docs_result.is_err(), "changed docs binding must fail");
    let docs_error = match docs_result {
        Ok(_) => unreachable!("checked above"),
        Err(error) => error,
    };
    assert!(docs_error
        .to_string()
        .contains("mcp.authorization.binding_stale"));

    let files_secret = pool
        .resolve_secret(CredentialLookupRequest {
            credential_ref: CredentialReference::new("credential.mcp.files.oauth")?,
        })
        .await?;
    assert_eq!(files_secret.expose(), "OAUTH_ACCESS_TOKEN_SENTINEL_files");
    Ok(())
}

fn sample_binding(config_digest: &str) -> Result<McpOAuthTokenBinding> {
    binding_for_server("docs", config_digest)
}

fn binding_for_server(server_id: &str, config_digest: &str) -> Result<McpOAuthTokenBinding> {
    McpOAuthTokenBinding::new(McpOAuthTokenBindingInput {
        workspace_id: WorkspaceId("default".to_owned()),
        server_id: McpServerId::new(server_id)?,
        issuer: "https://issuer.example".to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        config_digest: config_digest.to_owned(),
        metadata_digest: METADATA_DIGEST.to_owned(),
    })
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
