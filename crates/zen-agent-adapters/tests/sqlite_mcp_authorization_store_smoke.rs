use anyhow::Result;
use sqlx::{Column, Row};
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    McpAuthorizationState, McpOAuthAuthorizationRecord, McpOAuthPkceAuthorizationJob,
    McpOAuthPkceAuthorizationJobId, McpOAuthPkceAuthorizationJobInput,
    McpOAuthPkceAuthorizationJobState, McpOAuthTokenBinding, McpOAuthTokenBindingInput,
    McpPkceAuthorizationReasonCode, McpServerId, WorkspaceId,
};
use zen_agent_ports::{McpAuthorizationStorePort, McpOAuthPkceAuthorizationStorePort};

const CONFIG_DIGEST: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const CHANGED_CONFIG_DIGEST: &str =
    "2222222222222222222222222222222222222222222222222222222222222222";
const METADATA_DIGEST: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const CHANGED_METADATA_DIGEST: &str =
    "4444444444444444444444444444444444444444444444444444444444444444";
const SENTINELS: [&str; 5] = [
    "ACCESS_TOKEN_SENTINEL",
    "REFRESH_TOKEN_SENTINEL",
    "DEVICE_CODE_SENTINEL",
    "USER_CODE_SENTINEL",
    "RAW_ERROR_SENTINEL",
];
const FINAL_SENTINELS: [&str; 6] = [
    "ACCESS_TOKEN_FINAL_SENTINEL",
    "REFRESH_TOKEN_FINAL_SENTINEL",
    "DEVICE_CODE_FINAL_SENTINEL",
    "USER_CODE_FINAL_SENTINEL",
    "CLIENT_SECRET_FINAL_SENTINEL",
    "RAW_ERROR_FINAL_SENTINEL",
];

#[tokio::test]
async fn sqlite_authorization_store_round_trips_public_state_for_exact_binding_only() -> Result<()>
{
    let db_url = temp_sqlite_database_url("mcp-oauth-authorization");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let binding = sample_binding("default", "docs", CONFIG_DIGEST, METADATA_DIGEST)?;

    store
        .upsert_authorization(McpOAuthAuthorizationRecord::new(
            binding.clone(),
            McpAuthorizationState::Authorized,
            now,
            Some(now + Duration::hours(1)),
            Some("mcp.authorization.authorized".to_owned()),
        )?)
        .await?;

    let exact = store
        .current_authorization(&binding)
        .await?
        .expect("exact authorization");
    assert_eq!(exact.state, McpAuthorizationState::Authorized);
    assert_eq!(exact.binding, binding);

    assert!(store
        .current_authorization(&sample_binding(
            "other",
            "docs",
            CONFIG_DIGEST,
            METADATA_DIGEST
        )?)
        .await?
        .is_none());
    assert!(store
        .current_authorization(&sample_binding(
            "default",
            "files",
            CONFIG_DIGEST,
            METADATA_DIGEST
        )?)
        .await?
        .is_none());
    assert!(store
        .current_authorization(&sample_binding(
            "default",
            "docs",
            CHANGED_CONFIG_DIGEST,
            METADATA_DIGEST
        )?)
        .await?
        .is_none());
    assert!(store
        .current_authorization(&sample_binding(
            "default",
            "docs",
            CONFIG_DIGEST,
            CHANGED_METADATA_DIGEST
        )?)
        .await?
        .is_none());

    store
        .mark_authorization_state(
            &binding,
            McpAuthorizationState::Revoked,
            Some("mcp.authorization.revoked".to_owned()),
            now + Duration::minutes(1),
        )
        .await?;
    let revoked = store
        .current_authorization(&binding)
        .await?
        .expect("updated authorization");
    assert_eq!(revoked.state, McpAuthorizationState::Revoked);
    assert_eq!(
        revoked.reason_code.as_deref(),
        Some("mcp.authorization.revoked")
    );

    Ok(())
}

#[tokio::test]
async fn sqlite_authorization_never_persists_final_secret_sentinels() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-oauth-authorization-final-redaction");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .upsert_authorization(McpOAuthAuthorizationRecord::new(
            sample_binding("default", "docs", CONFIG_DIGEST, METADATA_DIGEST)?,
            McpAuthorizationState::Failed,
            OffsetDateTime::now_utc(),
            None,
            Some("mcp.authorization.failure_redacted".to_owned()),
        )?)
        .await?;

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let rows = sqlx::query("SELECT * FROM mcp_oauth_authorizations")
        .fetch_all(&pool)
        .await?;
    let mut rendered = String::new();
    for row in rows {
        for column in row.columns() {
            let name = column.name();
            assert!(
                !name.contains("token")
                    && !name.contains("device")
                    && !name.contains("user_code")
                    && !name.contains("client_secret")
                    && !name.contains("raw"),
                "forbidden OAuth secret/flow column persisted: {name}"
            );
            if let Ok(value) = row.try_get::<String, _>(name) {
                rendered.push_str(&value);
            }
        }
    }
    for sentinel in FINAL_SENTINELS {
        assert!(!rendered.contains(sentinel));
    }
    Ok(())
}

#[tokio::test]
async fn sqlite_authorization_rows_omit_secret_and_flow_sentinels() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-oauth-authorization-redacted");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let binding = sample_binding("default", "docs", CONFIG_DIGEST, METADATA_DIGEST)?;

    store
        .upsert_authorization(McpOAuthAuthorizationRecord::new(
            binding,
            McpAuthorizationState::Authorized,
            now,
            Some(now + Duration::hours(1)),
            Some("mcp.authorization.authorized".to_owned()),
        )?)
        .await?;

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let rows = sqlx::query("SELECT * FROM mcp_oauth_authorizations")
        .fetch_all(&pool)
        .await?;
    assert_eq!(rows.len(), 1);

    let mut rendered_columns = String::new();
    for row in rows {
        for column in row.columns() {
            let name = column.name();
            assert!(
                !name.contains("token")
                    && !name.contains("device")
                    && !name.contains("user_code")
                    && !name.contains("client_secret")
                    && !name.contains("raw"),
                "forbidden OAuth secret/flow column persisted: {name}"
            );
            if let Ok(value) = row.try_get::<String, _>(name) {
                rendered_columns.push_str(&value);
            }
        }
    }

    for sentinel in SENTINELS {
        assert!(!rendered_columns.contains(sentinel));
    }
    Ok(())
}

#[tokio::test]
async fn sqlite_authorization_schema_is_additive_to_existing_mcp_catalog_database() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-oauth-authorization-additive");
    let legacy_pool = sqlx::SqlitePool::connect(&format!("{db_url}?mode=rwc")).await?;
    sqlx::query(
        r#"
        CREATE TABLE mcp_catalog_snapshots (
            workspace_id TEXT NOT NULL,
            server_id TEXT NOT NULL,
            config_digest TEXT NOT NULL,
            policy_revision TEXT NOT NULL,
            tools_json TEXT NOT NULL,
            resources_json TEXT NOT NULL,
            tool_count INTEGER NOT NULL,
            resource_count INTEGER NOT NULL,
            degraded_tool_count INTEGER NOT NULL,
            degraded_resource_count INTEGER NOT NULL,
            captured_at TEXT NOT NULL,
            PRIMARY KEY (workspace_id, server_id)
        )
        "#,
    )
    .execute(&legacy_pool)
    .await?;
    sqlx::query(
        r#"
        INSERT INTO mcp_catalog_snapshots (
            workspace_id,
            server_id,
            config_digest,
            policy_revision,
            tools_json,
            resources_json,
            tool_count,
            resource_count,
            degraded_tool_count,
            degraded_resource_count,
            captured_at
        ) VALUES ('default', 'docs', 'sha256:config', 'policy', '[]', '[]', 0, 0, 0, 0, '2026-06-23T00:00:00Z')
        "#,
    )
    .execute(&legacy_pool)
    .await?;
    legacy_pool.close().await;

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .upsert_authorization(McpOAuthAuthorizationRecord::new(
            sample_binding("default", "docs", CONFIG_DIGEST, METADATA_DIGEST)?,
            McpAuthorizationState::Authorized,
            OffsetDateTime::now_utc(),
            None,
            Some("mcp.authorization.authorized".to_owned()),
        )?)
        .await?;

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let catalog_count: i64 = sqlx::query("SELECT COUNT(*) AS count FROM mcp_catalog_snapshots")
        .fetch_one(&pool)
        .await?
        .get("count");
    let authorization_count: i64 =
        sqlx::query("SELECT COUNT(*) AS count FROM mcp_oauth_authorizations")
            .fetch_one(&pool)
            .await?
            .get("count");
    assert_eq!(catalog_count, 1);
    assert_eq!(authorization_count, 1);
    Ok(())
}

#[tokio::test]
async fn sqlite_pkce_authorization_job_round_trips_redacted_current_state() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-pkce-authorization");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let job = sample_pkce_job("pkce-sql-job", now)?;

    store.upsert_pkce_authorization_job(job.clone()).await?;

    let current = store
        .current_pkce_authorization_job(
            &WorkspaceId("default".to_owned()),
            &McpServerId::new("docs")?,
        )
        .await?
        .expect("current pkce job");
    assert_eq!(current.job_id, job.job_id);
    assert_eq!(current.state, McpOAuthPkceAuthorizationJobState::Pending);
    assert_eq!(current.state_digest, hex_digest('a'));
    assert_eq!(current.nonce_digest, hex_digest('b'));
    assert_eq!(current.code_challenge_digest, hex_digest('c'));

    store
        .mark_pkce_authorization_job_state(
            &job.job_id,
            McpOAuthPkceAuthorizationJobState::Expired,
            Some(
                McpPkceAuthorizationReasonCode::CallbackTimeout
                    .as_str()
                    .to_owned(),
            ),
            now + Duration::minutes(11),
        )
        .await?;

    assert!(store
        .current_pkce_authorization_job(
            &WorkspaceId("default".to_owned()),
            &McpServerId::new("docs")?,
        )
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn sqlite_pkce_authorization_jobs_never_persist_secret_material() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-pkce-authorization-redaction");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .upsert_pkce_authorization_job(sample_pkce_job(
            "pkce-redacted-job",
            OffsetDateTime::now_utc(),
        )?)
        .await?;

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let rows = sqlx::query("SELECT * FROM mcp_oauth_pkce_authorization_jobs")
        .fetch_all(&pool)
        .await?;
    assert_eq!(rows.len(), 1);

    let mut rendered = String::new();
    for row in rows {
        for column in row.columns() {
            let name = column.name();
            assert!(
                !name.contains("token")
                    && !name.contains("verifier")
                    && !name.contains("authorization_code")
                    && !name.contains("raw")
                    && !name.contains("callback_query"),
                "forbidden PKCE secret/flow column persisted: {name}"
            );
            if let Ok(value) = row.try_get::<String, _>(name) {
                rendered.push_str(&value);
            }
        }
    }
    for forbidden in [
        "CODE_VERIFIER_SENTINEL",
        "AUTHORIZATION_CODE_SENTINEL",
        "RAW_CALLBACK_SENTINEL",
        "ACCESS_TOKEN_SENTINEL",
        "REFRESH_TOKEN_SENTINEL",
    ] {
        assert!(!rendered.contains(forbidden));
    }
    Ok(())
}

fn sample_binding(
    workspace_id: &str,
    server_id: &str,
    config_digest: &str,
    metadata_digest: &str,
) -> Result<McpOAuthTokenBinding> {
    McpOAuthTokenBinding::new(McpOAuthTokenBindingInput {
        workspace_id: WorkspaceId(workspace_id.to_owned()),
        server_id: McpServerId::new(server_id)?,
        issuer: "https://issuer.example".to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        config_digest: config_digest.to_owned(),
        metadata_digest: metadata_digest.to_owned(),
    })
}

fn sample_pkce_job(job_id: &str, now: OffsetDateTime) -> Result<McpOAuthPkceAuthorizationJob> {
    McpOAuthPkceAuthorizationJob::new_pending(McpOAuthPkceAuthorizationJobInput {
        job_id: McpOAuthPkceAuthorizationJobId::new(job_id)?,
        workspace_id: WorkspaceId("default".to_owned()),
        server_id: McpServerId::new("docs")?,
        binding: sample_binding("default", "docs", CONFIG_DIGEST, METADATA_DIGEST)?,
        redirect_uri: "http://127.0.0.1:49152/oauth/callback".to_owned(),
        callback_address: "127.0.0.1:49152".to_owned(),
        state_digest: hex_digest('a'),
        nonce_digest: hex_digest('b'),
        code_challenge_digest: hex_digest('c'),
        expires_at: now + Duration::minutes(10),
        reason_code: Some(
            McpPkceAuthorizationReasonCode::PkceRequired
                .as_str()
                .to_owned(),
        ),
        now,
    })
}

fn hex_digest(ch: char) -> String {
    std::iter::repeat(ch).take(64).collect()
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
