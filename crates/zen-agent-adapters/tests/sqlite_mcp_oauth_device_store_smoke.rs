use anyhow::Result;
use sqlx::{Column, Row};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    McpOAuthDeviceAuthorizationJob, McpOAuthDeviceAuthorizationJobId,
    McpOAuthDeviceAuthorizationJobState, McpOAuthGrantPolicy, McpOAuthMetadata,
    McpOAuthMetadataInput, McpOAuthRegistration, McpOAuthRegistrationInput, McpOAuthTokenBinding,
    McpOAuthTokenBindingInput, McpServerId, WorkspaceId,
};
use zen_agent_ports::{
    McpOAuthDeviceAuthorizationStorePort, McpOAuthMetadataQuery, McpOAuthMetadataRecord,
};

const CONFIG_DIGEST: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const CHANGED_CONFIG_DIGEST: &str =
    "2222222222222222222222222222222222222222222222222222222222222222";
const METADATA_DIGEST: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const FORBIDDEN_SQLITE_SENTINELS: [&str; 6] = [
    "DEVICE_CODE_M2_FINAL_SENTINEL",
    "USER_CODE_M2_FINAL_SENTINEL",
    "ACCESS_TOKEN_M2_FINAL_SENTINEL",
    "REFRESH_TOKEN_M2_FINAL_SENTINEL",
    "CLIENT_SECRET_M2_FINAL_SENTINEL",
    "RAW_BODY_M2_FINAL_SENTINEL",
];

#[tokio::test]
async fn sqlite_oauth_metadata_round_trips_by_exact_binding_inputs() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-oauth-device-metadata");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let record = metadata_record("default", "docs", CONFIG_DIGEST)?;

    store.upsert_oauth_metadata(record.clone()).await?;

    let exact = store
        .current_oauth_metadata(&metadata_query("default", "docs", CONFIG_DIGEST)?)
        .await?
        .expect("exact metadata");
    assert_eq!(exact.registration, record.registration);
    assert_eq!(exact.metadata, record.metadata);

    assert!(store
        .current_oauth_metadata(&metadata_query("default", "docs", CHANGED_CONFIG_DIGEST)?)
        .await?
        .is_none());
    assert!(store
        .current_oauth_metadata(&metadata_query("default", "files", CONFIG_DIGEST)?)
        .await?
        .is_none());

    Ok(())
}

#[tokio::test]
async fn sqlite_oauth_metadata_reads_cached_record_by_server_and_config_digest() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-oauth-device-cached-metadata");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let record = metadata_record("default", "docs", CONFIG_DIGEST)?;
    store.upsert_oauth_metadata(record.clone()).await?;

    let cached = store
        .current_oauth_metadata_for_server(
            &WorkspaceId("default".to_owned()),
            &McpServerId::new("docs")?,
            CONFIG_DIGEST,
        )
        .await?
        .expect("cached metadata");
    assert_eq!(cached.metadata, record.metadata);
    assert!(store
        .current_oauth_metadata_for_server(
            &WorkspaceId("default".to_owned()),
            &McpServerId::new("docs")?,
            CHANGED_CONFIG_DIGEST,
        )
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn sqlite_oauth_device_jobs_are_redacted_and_track_public_state() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-oauth-device-job");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let first = pending_job("docs", now)?;

    store.upsert_device_authorization_job(first.clone()).await?;
    let by_id = store
        .device_authorization_job_by_id(&first.job_id)
        .await?
        .expect("job by id");
    assert_eq!(by_id.state, McpOAuthDeviceAuthorizationJobState::Pending);

    store
        .mark_device_authorization_job_state(
            &first.job_id,
            McpOAuthDeviceAuthorizationJobState::SlowDown,
            Some("mcp.authorization.device_slow_down".to_owned()),
            Some(10),
            now + Duration::seconds(1),
        )
        .await?;
    let slow = store
        .device_authorization_job_by_id(&first.job_id)
        .await?
        .expect("slow down job");
    assert_eq!(slow.state, McpOAuthDeviceAuthorizationJobState::SlowDown);
    assert_eq!(slow.poll_interval_secs, 10);

    let second = pending_job("docs", now + Duration::seconds(2))?;
    store
        .upsert_device_authorization_job(second.clone())
        .await?;
    let current = store
        .current_device_authorization_job(
            &WorkspaceId("default".to_owned()),
            &McpServerId::new("docs")?,
        )
        .await?
        .expect("current active job");
    assert_eq!(current.job_id, second.job_id);

    for state in [
        McpOAuthDeviceAuthorizationJobState::Authorized,
        McpOAuthDeviceAuthorizationJobState::Denied,
        McpOAuthDeviceAuthorizationJobState::Expired,
    ] {
        store
            .mark_device_authorization_job_state(
                &second.job_id,
                state,
                Some(state.as_reason_code().to_owned()),
                None,
                now + Duration::seconds(3),
            )
            .await?;
        let updated = store
            .device_authorization_job_by_id(&second.job_id)
            .await?
            .expect("updated job");
        assert_eq!(updated.state, state);
    }

    assert_sqlite_omits_forbidden_oauth_values(&db_url).await?;
    Ok(())
}

#[tokio::test]
async fn sqlite_oauth_device_schema_is_additive_to_m1_authorization_table() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-oauth-device-additive");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    sqlx::query(
        r#"
        INSERT INTO mcp_oauth_authorizations (
            workspace_id, server_id, issuer, client_id, scopes_json, audience,
            config_digest, metadata_digest, state, created_at, expires_at, reason_code, updated_at
        ) VALUES (
            'default', 'docs', 'https://issuer.example', 'zen-agent-cli', '["mcp.read"]',
            'https://mcp.example', ?1, ?2, 'authorized',
            '2026-06-23T00:00:00Z', NULL, 'mcp.authorization.authorized',
            '2026-06-23T00:00:00Z'
        )
        "#,
    )
    .bind(CONFIG_DIGEST)
    .bind(METADATA_DIGEST)
    .execute(&sqlx::SqlitePool::connect(&db_url).await?)
    .await?;

    store
        .upsert_oauth_metadata(metadata_record("default", "docs", CONFIG_DIGEST)?)
        .await?;

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let authorization_rows: i64 =
        sqlx::query("SELECT COUNT(*) AS count FROM mcp_oauth_authorizations")
            .fetch_one(&pool)
            .await?
            .get("count");
    let metadata_rows: i64 = sqlx::query("SELECT COUNT(*) AS count FROM mcp_oauth_metadata")
        .fetch_one(&pool)
        .await?
        .get("count");
    assert_eq!(authorization_rows, 1);
    assert_eq!(metadata_rows, 1);
    Ok(())
}

async fn assert_sqlite_omits_forbidden_oauth_values(db_url: &str) -> Result<()> {
    let pool = sqlx::SqlitePool::connect(db_url).await?;
    for table in ["mcp_oauth_metadata", "mcp_oauth_authorization_jobs"] {
        let rows = sqlx::query(&format!("SELECT * FROM {table}"))
            .fetch_all(&pool)
            .await?;
        let mut rendered_values = String::new();
        for row in rows {
            for column in row.columns() {
                let name = column.name();
                for forbidden in [
                    "device_code",
                    "user_code",
                    "access_token",
                    "refresh_token",
                    "client_secret",
                    "raw_body",
                    "raw_response",
                ] {
                    assert!(
                        !name.contains(forbidden),
                        "forbidden OAuth column persisted: {name}"
                    );
                }
                if let Ok(value) = row.try_get::<String, _>(name) {
                    rendered_values.push_str(&value);
                }
            }
        }
        for sentinel in FORBIDDEN_SQLITE_SENTINELS {
            assert!(!rendered_values.contains(sentinel));
        }
    }
    Ok(())
}

fn metadata_record(
    workspace_id: &str,
    server_id: &str,
    config_digest: &str,
) -> Result<McpOAuthMetadataRecord> {
    Ok(McpOAuthMetadataRecord {
        workspace_id: WorkspaceId(workspace_id.to_owned()),
        server_id: McpServerId::new(server_id)?,
        registration: registration()?,
        config_digest: config_digest.to_owned(),
        metadata: metadata()?,
        updated_at: OffsetDateTime::now_utc(),
    })
}

fn metadata_query(
    workspace_id: &str,
    server_id: &str,
    config_digest: &str,
) -> Result<McpOAuthMetadataQuery> {
    Ok(McpOAuthMetadataQuery {
        workspace_id: WorkspaceId(workspace_id.to_owned()),
        server_id: McpServerId::new(server_id)?,
        registration: registration()?,
        config_digest: config_digest.to_owned(),
    })
}

fn pending_job(server_id: &str, now: OffsetDateTime) -> Result<McpOAuthDeviceAuthorizationJob> {
    McpOAuthDeviceAuthorizationJob::new_pending(
        McpOAuthDeviceAuthorizationJobId::new(Uuid::new_v4().to_string())?,
        WorkspaceId("default".to_owned()),
        McpServerId::new(server_id)?,
        binding(server_id)?,
        "https://issuer.example/verify".to_owned(),
        now + Duration::minutes(10),
        5,
        Some("mcp.authorization.device_pending".to_owned()),
        now,
    )
}

fn binding(server_id: &str) -> Result<McpOAuthTokenBinding> {
    McpOAuthTokenBinding::new(McpOAuthTokenBindingInput {
        workspace_id: WorkspaceId("default".to_owned()),
        server_id: McpServerId::new(server_id)?,
        issuer: "https://issuer.example".to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        config_digest: CONFIG_DIGEST.to_owned(),
        metadata_digest: METADATA_DIGEST.to_owned(),
    })
}

fn registration() -> Result<McpOAuthRegistration> {
    McpOAuthRegistration::new(McpOAuthRegistrationInput {
        issuer: "https://issuer.example".to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        resource: None,
        grant_policy: McpOAuthGrantPolicy::DeviceAuthorization,
        metadata_digest: METADATA_DIGEST.to_owned(),
    })
}

fn metadata() -> Result<McpOAuthMetadata> {
    McpOAuthMetadata::new(McpOAuthMetadataInput {
        issuer: "https://issuer.example".to_owned(),
        authorization_endpoint: "https://issuer.example/authorize".to_owned(),
        device_authorization_endpoint: "https://issuer.example/device".to_owned(),
        token_endpoint: "https://issuer.example/token".to_owned(),
        revocation_endpoint: None,
    })
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
