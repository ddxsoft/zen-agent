use anyhow::Result;
use sqlx::SqlitePool;

/// Team identity/workspace tables. Every statement is `IF NOT EXISTS`, so
/// startup upgrades stay re-entrant and never reorder the M0 approval fencing.
pub async fn apply_team_schema(pool: &SqlitePool) -> Result<()> {
    // Runs on legacy databases before the base schema is installed, so this
    // function must not assume memory/history tables (or their owner columns)
    // exist yet. The `memories` owner index lives with that table's schema.
    sqlx::query(
        "CREATE INDEX IF NOT EXISTS sessions_owner_page ON sessions(owner_id,session_id DESC)",
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS team_users (
            user_id TEXT PRIMARY KEY,
            display_name TEXT NOT NULL,
            org_role TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 1,
            daily_token_quota INTEGER NOT NULL DEFAULT 500000,
            max_concurrent_sessions INTEGER NOT NULL DEFAULT 2,
            max_storage_bytes INTEGER NOT NULL DEFAULT 10737418240,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        )
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS team_user_identities (
            provider TEXT NOT NULL,
            external_user_id TEXT NOT NULL,
            user_id TEXT NOT NULL REFERENCES team_users(user_id),
            created_at TEXT NOT NULL,
            PRIMARY KEY (provider, external_user_id)
        )
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS team_projects (
            project_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 1,
            max_storage_bytes INTEGER NOT NULL DEFAULT 21474836480 CHECK(max_storage_bytes>=0),
            created_at TEXT NOT NULL
        )
        "#,
    )
    .execute(pool)
    .await?;

    super::schema::ensure_column(
        pool,
        "team_projects",
        "max_storage_bytes",
        "INTEGER NOT NULL DEFAULT 21474836480 CHECK(max_storage_bytes>=0)",
    )
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS team_project_members (
            project_id TEXT NOT NULL REFERENCES team_projects(project_id),
            user_id TEXT NOT NULL REFERENCES team_users(user_id),
            project_role TEXT NOT NULL,
            created_at TEXT NOT NULL,
            PRIMARY KEY (project_id, user_id)
        )
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS team_workspaces (
            workspace_id TEXT PRIMARY KEY,
            owner_id TEXT NOT NULL REFERENCES team_users(user_id),
            project_id TEXT REFERENCES team_projects(project_id),
            name TEXT NOT NULL,
            container_image TEXT NOT NULL DEFAULT '',
            is_default INTEGER NOT NULL DEFAULT 0,
            archived INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        )
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        "CREATE UNIQUE INDEX IF NOT EXISTS uq_team_default_workspace \
         ON team_workspaces(owner_id) WHERE is_default = 1",
    )
    .execute(pool)
    .await?;

    sqlx::Executor::execute(pool, sqlx::raw_sql(r#"
        CREATE TABLE IF NOT EXISTS team_login_requests (
            device_hash TEXT PRIMARY KEY,
            user_code_hash TEXT NOT NULL UNIQUE,
            expires_at INTEGER NOT NULL,
            next_poll_at INTEGER NOT NULL DEFAULT 0,
            device_kind TEXT NOT NULL,
            label TEXT NOT NULL,
            state_hash TEXT UNIQUE,
            browser_hash TEXT,
            user_id TEXT REFERENCES team_users(user_id),
            status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','authorized','confirmed','consumed'))
        );
        CREATE TABLE IF NOT EXISTS team_api_tokens (
            token_hash TEXT PRIMARY KEY,
            user_id TEXT NOT NULL REFERENCES team_users(user_id),
            label TEXT NOT NULL,
            device_kind TEXT NOT NULL,
            expires_at INTEGER NOT NULL,
            last_used_at INTEGER,
            revoked_at INTEGER
        );
        CREATE TABLE IF NOT EXISTS team_pairing_codes (
            pairing_id TEXT PRIMARY KEY,
            code_hash TEXT NOT NULL UNIQUE,
            user_id TEXT NOT NULL REFERENCES team_users(user_id),
            issued_by TEXT,
            allowed_device_kind TEXT,
            label TEXT NOT NULL DEFAULT '',
            expires_at INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            redeemed_at INTEGER,
            revoked_at INTEGER
        );
    "#)).await?;
    // SQLite serializes both the host and API account updates. A disable,
    // its device revocations, and any existing governance/audit triggers
    // commit or roll back together.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::Executor::execute(
        &mut *tx,
        r#"
        CREATE INDEX IF NOT EXISTS team_api_tokens_by_user ON team_api_tokens(user_id);
        CREATE INDEX IF NOT EXISTS team_login_requests_by_user ON team_login_requests(user_id);
        CREATE INDEX IF NOT EXISTS team_pairing_codes_by_user ON team_pairing_codes(user_id, created_at DESC);
        CREATE TRIGGER IF NOT EXISTS team_keep_last_enabled_admin
        BEFORE UPDATE OF enabled ON team_users
        WHEN OLD.enabled=1 AND NEW.enabled=0 AND OLD.org_role='admin'
            AND OLD.user_id!='00000000-0000-0000-0000-000000000000'
            AND NOT EXISTS (
                SELECT 1 FROM team_users
                WHERE enabled=1 AND org_role='admin' AND user_id!=OLD.user_id
                    AND user_id!='00000000-0000-0000-0000-000000000000'
            )
        BEGIN
            SELECT RAISE(ABORT,'team.governance.last_enabled_admin');
        END;
        CREATE TRIGGER IF NOT EXISTS team_revoke_disabled_user_devices
        AFTER UPDATE OF enabled ON team_users WHEN NEW.enabled=0
        BEGIN
            UPDATE team_api_tokens SET revoked_at=unixepoch()
                WHERE user_id=NEW.user_id AND revoked_at IS NULL;
            UPDATE team_login_requests SET status='consumed'
                WHERE user_id=NEW.user_id AND status='confirmed';
        END;
        CREATE TRIGGER IF NOT EXISTS team_revoke_disabled_user_pairings
        AFTER UPDATE OF enabled ON team_users WHEN NEW.enabled=0
        BEGIN
            UPDATE team_pairing_codes SET revoked_at=unixepoch()
                WHERE user_id=NEW.user_id AND redeemed_at IS NULL AND revoked_at IS NULL;
        END;
        UPDATE team_api_tokens SET revoked_at=unixepoch() WHERE revoked_at IS NULL
            AND user_id IN (SELECT user_id FROM team_users WHERE enabled=0);
        UPDATE team_login_requests SET status='consumed' WHERE status='confirmed'
            AND user_id IN (SELECT user_id FROM team_users WHERE enabled=0);
        UPDATE team_pairing_codes SET revoked_at=unixepoch()
            WHERE redeemed_at IS NULL AND revoked_at IS NULL
              AND user_id IN (SELECT user_id FROM team_users WHERE enabled=0);
    "#,
    )
    .await?;
    tx.commit().await?;
    sqlx::query("CREATE TABLE IF NOT EXISTS team_knowledge_sources(project_id TEXT NOT NULL REFERENCES team_projects(project_id),backend_id TEXT NOT NULL,source_id TEXT NOT NULL,PRIMARY KEY(project_id,backend_id,source_id))").execute(pool).await?;
    sqlx::Executor::execute(pool, include_str!("team_tokens.sql")).await?;
    for column in ["usage_recorded", "usage_recovery_attempted_at"] {
        super::schema::ensure_column(
            pool,
            "team_token_attempts",
            column,
            "INTEGER NOT NULL DEFAULT 0",
        )
        .await?;
    }
    super::schema::ensure_column(pool, "team_token_attempts", "token_task_id", "TEXT").await?;
    sqlx::query("CREATE INDEX IF NOT EXISTS team_token_attempts_task_day
                ON team_token_attempts(user_id, date_utc, token_task_id)
                WHERE token_task_id IS NOT NULL")
        .execute(pool).await?;
    sqlx::query("CREATE INDEX IF NOT EXISTS team_token_recovery ON team_token_attempts(state,usage_recovery_attempted_at,attempt_id)")
        .execute(pool).await?;
    super::approval_cards::install(pool).await?;
    Ok(())
}

pub(super) fn account_update_error(error: sqlx::Error) -> anyhow::Error {
    if error
        .as_database_error()
        .is_some_and(|error| error.message() == "team.governance.last_enabled_admin")
    {
        anyhow::anyhow!("team.governance.last_enabled_admin")
    } else {
        error.into()
    }
}
