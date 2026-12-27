use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use std::sync::{Arc, Mutex};
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{
    InMemoryProtectedSecretBackend, McpOAuthProtectedTokenStore, ProtectedSecretBackend,
    SqliteRuntimeStateStore,
};
use zen_agent_domain::{
    McpOAuthTokenBinding, McpOAuthTokenBindingInput, McpOAuthTokenMaterial, McpServerId,
    WorkspaceId,
};
use zen_agent_ports::McpOAuthTokenStorePort;

const CONFIG_DIGEST: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const CHANGED_CONFIG_DIGEST: &str =
    "2222222222222222222222222222222222222222222222222222222222222222";
const METADATA_DIGEST: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const ACCESS_SENTINEL: &str = "ACCESS_TOKEN_SENTINEL";
const REPLACEMENT_ACCESS_SENTINEL: &str = "ACCESS_TOKEN_REPLACEMENT_SENTINEL";
const REFRESH_SENTINEL: &str = "REFRESH_TOKEN_SENTINEL";

#[tokio::test]
#[ignore = "writes only a uniquely named test credential to the native OS keyring"]
async fn native_keyring_survives_store_reconstruction() -> Result<()> {
    let mut binding = sample_binding(CONFIG_DIGEST)?;
    binding.server_id = McpServerId::new(format!("native_{}", uuid::Uuid::new_v4().simple()))?;
    let first = McpOAuthProtectedTokenStore::production();
    first
        .store_tokens(
            &binding,
            McpOAuthTokenMaterial::new(
                ACCESS_SENTINEL.into(),
                Some(REFRESH_SENTINEL.into()),
                None,
            )?,
        )
        .await?;
    let recovered = McpOAuthProtectedTokenStore::production()
        .resolve_access_token(&binding)
        .await;
    first.delete_tokens(&binding).await?;
    assert_eq!(recovered?.unwrap().expose_secret(), ACCESS_SENTINEL);
    Ok(())
}

#[tokio::test]
async fn protected_token_store_round_trips_exact_binding_replaces_and_deletes() -> Result<()> {
    let backend = InMemoryProtectedSecretBackend::default();
    let store = McpOAuthProtectedTokenStore::new(backend.clone());
    let binding = sample_binding(CONFIG_DIGEST)?;
    let stale_binding = sample_binding(CHANGED_CONFIG_DIGEST)?;
    let expires_at = OffsetDateTime::now_utc() + Duration::hours(1);

    store
        .store_tokens(
            &binding,
            McpOAuthTokenMaterial::new(
                ACCESS_SENTINEL.to_owned(),
                Some(REFRESH_SENTINEL.to_owned()),
                Some(expires_at),
            )?,
        )
        .await?;

    assert_eq!(
        store
            .resolve_access_token(&binding)
            .await?
            .expect("access token")
            .expose_secret(),
        ACCESS_SENTINEL
    );
    assert_eq!(
        store
            .take_refresh_token_for_authorization(&binding)
            .await?
            .expect("refresh token")
            .expose_secret(),
        REFRESH_SENTINEL
    );
    assert!(store.resolve_access_token(&stale_binding).await?.is_none());

    store
        .store_tokens(
            &binding,
            McpOAuthTokenMaterial::new(REPLACEMENT_ACCESS_SENTINEL.to_owned(), None, None)?,
        )
        .await?;
    assert_eq!(
        store
            .resolve_access_token(&binding)
            .await?
            .expect("replacement access token")
            .expose_secret(),
        REPLACEMENT_ACCESS_SENTINEL
    );
    assert_eq!(
        store
            .take_refresh_token_for_authorization(&binding)
            .await?
            .expect("omitted replacement refresh token must preserve prior token")
            .expose_secret(),
        REFRESH_SENTINEL
    );

    store.delete_tokens(&binding).await?;
    assert!(store.resolve_access_token(&binding).await?.is_none());

    let backend_debug = format!("{backend:?}");
    assert!(!backend_debug.contains(ACCESS_SENTINEL));
    assert!(!backend_debug.contains(REFRESH_SENTINEL));
    Ok(())
}

#[tokio::test]
async fn unavailable_protected_backend_fails_closed_without_secret_text() -> Result<()> {
    let store = McpOAuthProtectedTokenStore::new(UnavailableBackend::default());
    let binding = sample_binding(CONFIG_DIGEST)?;

    let error = store
        .store_tokens(
            &binding,
            McpOAuthTokenMaterial::new(
                ACCESS_SENTINEL.to_owned(),
                Some(REFRESH_SENTINEL.to_owned()),
                None,
            )?,
        )
        .await
        .expect_err("backend unavailable");

    let rendered = format!("{error:?}");
    assert!(rendered.contains("credential.setup_needed"));
    assert!(!rendered.contains(ACCESS_SENTINEL));
    assert!(!rendered.contains(REFRESH_SENTINEL));
    Ok(())
}

#[tokio::test]
async fn unavailable_backend_leaves_no_sqlite_authorization_or_token_trace() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-oauth-token-unavailable");
    let _sqlite = SqliteRuntimeStateStore::connect(&db_url).await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let tables = "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name";
    let before: Vec<String> = sqlx::query_scalar(tables).fetch_all(&pool).await?;
    let store = McpOAuthProtectedTokenStore::new(UnavailableBackend::default());
    let binding = sample_binding(CONFIG_DIGEST)?;

    let error = store
        .store_tokens(
            &binding,
            McpOAuthTokenMaterial::new(
                "ACCESS_TOKEN_FINAL_SENTINEL".to_owned(),
                Some("REFRESH_TOKEN_FINAL_SENTINEL".to_owned()),
                None,
            )?,
        )
        .await
        .expect_err("backend unavailable");
    let rendered = format!("{error:?}");
    assert!(rendered.contains("credential.setup_needed"));
    assert!(!rendered.contains("ACCESS_TOKEN_FINAL_SENTINEL"));
    assert!(!rendered.contains("REFRESH_TOKEN_FINAL_SENTINEL"));

    let authorization_rows: i64 =
        sqlx::query("SELECT COUNT(*) AS count FROM mcp_oauth_authorizations")
            .fetch_one(&pool)
            .await?
            .get("count");
    assert_eq!(authorization_rows, 0);

    // Team accounting and API tokens have their own tables in the shared schema.
    let after: Vec<String> = sqlx::query_scalar(tables).fetch_all(&pool).await?;
    assert_eq!(before, after);
    assert!(!after.iter().any(|name| name.starts_with("mcp_") && name.contains("token")));
    let path = db_url.strip_prefix("sqlite://").unwrap();
    for suffix in ["", "-wal", "-journal"] {
        let file = format!("{path}{suffix}");
        if !std::path::Path::new(&file).try_exists()? {
            continue;
        }
        let bytes = std::fs::read(file)?;
        for secret in ["ACCESS_TOKEN_FINAL_SENTINEL", "REFRESH_TOKEN_FINAL_SENTINEL"] {
            assert!(!bytes.windows(secret.len()).any(|window| window == secret.as_bytes()));
        }
    }
    Ok(())
}

#[derive(Clone, Default, Debug)]
struct UnavailableBackend {
    calls: Arc<Mutex<usize>>,
}

#[async_trait]
impl ProtectedSecretBackend for UnavailableBackend {
    async fn set_secret(&self, _account: &str, _secret: &str) -> Result<()> {
        *self.calls.lock().expect("calls lock poisoned") += 1;
        Err(anyhow!(
            "credential.setup_needed: protected backend unavailable"
        ))
    }

    async fn get_secret(&self, _account: &str) -> Result<Option<String>> {
        *self.calls.lock().expect("calls lock poisoned") += 1;
        Err(anyhow!(
            "credential.setup_needed: protected backend unavailable"
        ))
    }

    async fn delete_secret(&self, _account: &str) -> Result<()> {
        *self.calls.lock().expect("calls lock poisoned") += 1;
        Err(anyhow!(
            "credential.setup_needed: protected backend unavailable"
        ))
    }
}

fn sample_binding(config_digest: &str) -> Result<McpOAuthTokenBinding> {
    McpOAuthTokenBinding::new(McpOAuthTokenBindingInput {
        workspace_id: WorkspaceId("default".to_owned()),
        server_id: McpServerId::new("docs")?,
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
