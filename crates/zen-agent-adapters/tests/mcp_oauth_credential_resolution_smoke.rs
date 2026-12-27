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

#[tokio::test]
async fn dynamic_pool_discovers_authorization_after_startup_and_blocks_revoke_before_http_send(
) -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    use zen_agent_adapters::{
        McpHeaderBinding, McpHttpClient, McpHttpServerConfig, McpOAuthCredentialPool,
        McpOAuthCredentialSource,
    };
    use zen_agent_domain::{
        ExternalSourceId, ExternalSourceKind, ExternalSourceTrustPolicy,
        ExternalSourceTrustPolicyId, ExternalSourceTrustReadinessState, McpOAuthGrantPolicy,
        McpOAuthMetadata, McpOAuthMetadataInput, McpOAuthRegistration, McpOAuthRegistrationInput,
        McpOperatorOAuthRegistrationSummary, SecretInjectionMode, SourceDiagnosticsVisibility,
        SourceTransport, ToolPermissionLevel,
    };
    use zen_agent_ports::{
        ExternalSourceTrustPolicyStorePort, McpClientPort, McpInitializeRequest,
        McpListToolsRequest, McpOAuthDeviceAuthorizationStorePort, McpOAuthMetadataRecord,
    };
    let store = Arc::new(
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("dynamic-oauth")).await?,
    );
    let backend = ReadCountingBackend::default();
    let tokens = Arc::new(McpOAuthProtectedTokenStore::new(backend.clone()));
    let source = McpOAuthCredentialSource {
        credential_ref: CredentialReference::new("mcp.oauth.docs")?,
        workspace_id: WorkspaceId("default".into()),
        server_id: McpServerId::new("docs")?,
        config_digest: CONFIG_DIGEST.into(),
        transport: SourceTransport::Http,
        enabled: true,
        registration: McpOperatorOAuthRegistrationSummary {
            issuer: "https://issuer.example".into(),
            client_id: "zen-agent-cli".into(),
            scopes: vec!["mcp.read".into()],
            audience: Some("https://mcp.example".into()),
            resource: None,
            grant_policy: "device_authorization".into(),
        },
    };
    let pool_for = |source| {
        McpOAuthCredentialPool::new(
            Arc::new(LocalCredentialPool::empty()),
            vec![source],
            store.clone(),
            store.clone(),
            tokens.clone(),
            store.clone(),
            store.clone(),
        )
    };
    // Constructed before metadata or authorization exists.
    let pool = Arc::new(pool_for(source.clone())?);
    let lookup = || CredentialLookupRequest {
        credential_ref: source.credential_ref.clone(),
    };
    assert!(pool.resolve_secret(lookup()).await.is_err());
    let mut policy = ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId(uuid::Uuid::new_v4()),
        ExternalSourceKind::Mcp,
        ExternalSourceId::new("mcp.docs")?,
        vec![CredentialScope::Mcp],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Http],
        true,
        true,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        None,
        Some("default".into()),
        ExternalSourceTrustReadinessState::Trusted,
    )?;
    store.upsert_trust_policy(policy.clone()).await?;
    let now = OffsetDateTime::now_utc();
    let registration = McpOAuthRegistration::new(McpOAuthRegistrationInput {
        issuer: source.registration.issuer.clone(),
        client_id: source.registration.client_id.clone(),
        scopes: source.registration.scopes.clone(),
        audience: source.registration.audience.clone(),
        resource: None,
        grant_policy: McpOAuthGrantPolicy::DeviceAuthorization,
        metadata_digest: METADATA_DIGEST.into(),
    })?;
    let binding = registration.to_token_binding(
        source.workspace_id.clone(),
        source.server_id.clone(),
        source.config_digest.clone(),
    )?;
    store
        .upsert_oauth_metadata(McpOAuthMetadataRecord {
            workspace_id: source.workspace_id.clone(),
            server_id: source.server_id.clone(),
            registration,
            config_digest: CONFIG_DIGEST.into(),
            updated_at: now,
            metadata: McpOAuthMetadata::new(McpOAuthMetadataInput {
                issuer: "https://issuer.example".into(),
                authorization_endpoint: "https://issuer.example/authorize".into(),
                device_authorization_endpoint: "https://issuer.example/device".into(),
                token_endpoint: "https://issuer.example/token".into(),
                revocation_endpoint: None,
            })?,
        })
        .await?;
    store
        .upsert_authorization(McpOAuthAuthorizationRecord::new(
            binding.clone(),
            McpAuthorizationState::Authorized,
            now,
            Some(now + Duration::hours(1)),
            None,
        )?)
        .await?;
    tokens
        .store_tokens(
            &binding,
            McpOAuthTokenMaterial::new(ACCESS_SENTINEL.into(), None, None)?,
        )
        .await?;
    let prior_reads = backend.reads.load(Ordering::SeqCst);
    let readiness = pool
        .readiness_snapshot(CredentialReadinessQuery {
            scope: Some(CredentialScope::Mcp),
        })
        .await?;
    assert_eq!(readiness.configured_count, 1);
    assert_eq!(backend.reads.load(Ordering::SeqCst), prior_reads);
    assert!(!format!("{readiness:?}").contains(ACCESS_SENTINEL));
    assert_eq!(
        pool.resolve_secret(lookup()).await?.expose(),
        ACCESS_SENTINEL
    );
    assert_eq!(
        pool_for(source.clone())?
            .resolve_secret(lookup())
            .await?
            .expose(),
        ACCESS_SENTINEL
    );
    let mut stale = source.clone();
    stale.config_digest = STALE_CONFIG_DIGEST.into();
    assert!(pool_for(stale)?.resolve_secret(lookup()).await.is_err());
    policy.readiness_state = ExternalSourceTrustReadinessState::Blocked;
    store.upsert_trust_policy(policy.clone()).await?;
    assert!(pool.resolve_secret(lookup()).await.is_err());
    assert_eq!(
        pool.readiness_snapshot(CredentialReadinessQuery::default())
            .await?
            .configured_count,
        0
    );
    policy.readiness_state = ExternalSourceTrustReadinessState::Trusted;
    store.upsert_trust_policy(policy).await?;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint_url = format!("http://{}/mcp", listener.local_addr()?);
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let receiver = tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut chunk = [0u8; 2048];
            loop {
                let n = stream.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..n]);
                assert!(bytes.len() < 16384);
                if let Some(end) = bytes.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&bytes[..end]).to_ascii_lowercase();
                    let length: usize = headers
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length:").map(str::trim))
                        .unwrap()
                        .parse()
                        .unwrap();
                    if bytes.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            let end = bytes
                .windows(4)
                .position(|bytes| bytes == b"\r\n\r\n")
                .unwrap();
            assert!(String::from_utf8_lossy(&bytes[..end])
                .contains(&format!("Bearer {ACCESS_SENTINEL}")));
            count.fetch_add(1, Ordering::SeqCst);
            let request: serde_json::Value = serde_json::from_slice(&bytes[end + 4..]).unwrap();
            let response = if request["method"] == "initialize" {
                let body = serde_json::json!({"jsonrpc":"2.0", "id":request["id"], "result":{"protocolVersion":"2025-06-18", "capabilities":{"tools":{}}, "serverInfo":{"name":"fixture", "version":"1"}}}).to_string();
                format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
            } else {
                "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
            };
            stream.write_all(response.as_bytes()).await.unwrap();
        }
    });
    let client = McpHttpClient::new(
        vec![McpHttpServerConfig {
            server_id: "docs".into(),
            endpoint_url,
            header_bindings: vec![McpHeaderBinding {
                name: "Authorization".into(),
                credential_ref: "mcp.oauth.docs".into(),
                value_format: "bearer".into(),
            }],
            connect_timeout_secs: 2,
            request_timeout_secs: 2,
            tool_execution_timeout_secs: None,
            allow_localhost: None,
            max_response_bytes: 4096,
        }],
        pool.clone(),
    )?;
    client
        .initialize(McpInitializeRequest {
            server_id: "docs".into(),
        })
        .await?;
    assert_eq!(requests.load(Ordering::SeqCst), 2);
    store
        .mark_authorization_state(
            &binding,
            McpAuthorizationState::Revoked,
            None,
            OffsetDateTime::now_utc(),
        )
        .await?;
    assert!(client
        .list_tools(McpListToolsRequest {
            server_id: "docs".into()
        })
        .await
        .is_err());
    assert_eq!(requests.load(Ordering::SeqCst), 2);
    receiver.abort();
    let prior_reads = backend.reads.load(Ordering::SeqCst);
    assert_eq!(
        pool.readiness_snapshot(CredentialReadinessQuery::default())
            .await?
            .configured_count,
        0
    );
    assert_eq!(backend.reads.load(Ordering::SeqCst), prior_reads);
    Ok(())
}

#[derive(Clone, Default)]
struct ReadCountingBackend {
    inner: InMemoryProtectedSecretBackend,
    reads: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait::async_trait]
impl zen_agent_adapters::ProtectedSecretBackend for ReadCountingBackend {
    async fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        zen_agent_adapters::ProtectedSecretBackend::set_secret(&self.inner, account, secret).await
    }
    async fn get_secret(&self, account: &str) -> Result<Option<String>> {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        zen_agent_adapters::ProtectedSecretBackend::get_secret(&self.inner, account).await
    }
    async fn delete_secret(&self, account: &str) -> Result<()> {
        zen_agent_adapters::ProtectedSecretBackend::delete_secret(&self.inner, account).await
    }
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
