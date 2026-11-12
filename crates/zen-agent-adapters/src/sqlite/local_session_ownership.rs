//! Explicit local-development upgrade. Never call this for a team database.
use super::SqliteRuntimeStateStore;
use anyhow::Result;
use sqlx::{sqlite::SqliteConnectOptions, Row};
impl SqliteRuntimeStateStore {
    pub async fn prepare_session_ownership(path: &std::path::Path, local_dev: bool) -> Result<u64> {
        if !path.exists() {
            return Ok(0);
        }
        // M0 replaces the configured file with an epoch-fenced directory.
        // Validate that fence before inspecting its actual runtime database.
        let database_path = if path.is_dir() {
            super::approval_migration::migrate_approval_authority_v0200(path)
                .await?
                .database_path
        } else {
            path.to_path_buf()
        };
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(database_path)
                    .create_if_missing(false)
                    .foreign_keys(true),
            )
            .await?;
        let result=async {
            let exists: i64=sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='sessions'").fetch_one(&pool).await?;
            if exists==0{return Ok(0)}
            let columns=sqlx::query("PRAGMA table_info(sessions)").fetch_all(&pool).await?;
            let has_owner=columns.iter().any(|r|r.get::<String,_>("name")=="owner_id");
            if !local_dev {
                anyhow::ensure!(has_owner,"team.migration_required");
                let invalid:i64=sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE owner_id IS NULL OR trim(owner_id)='' OR owner_id=? OR workspace_id IS NULL OR trim(workspace_id)=''").bind(uuid::Uuid::nil().to_string()).fetch_one(&pool).await?;
                anyhow::ensure!(invalid==0,"team.migration_required");return Ok(0)
            }
            if !has_owner{sqlx::query("ALTER TABLE sessions ADD COLUMN owner_id TEXT").execute(&pool).await?;}
            super::team_schema::apply_team_schema(&pool).await?;
            let mut tx = pool.begin().await?;
            let nil = uuid::Uuid::nil().to_string();
            // Disabled sentinel exists only to satisfy storage foreign keys; login and WorkspaceService reject it.
            sqlx::query("INSERT INTO team_users(user_id,display_name,org_role,enabled,created_at,updated_at) VALUES(?,'Local development','member',0,datetime('now'),datetime('now')) ON CONFLICT DO NOTHING").bind(&nil).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO team_workspaces(workspace_id,owner_id,name,is_default,created_at,updated_at) VALUES(?,?,'Local development',1,datetime('now'),datetime('now')) ON CONFLICT DO NOTHING").bind(&nil).bind(&nil).execute(&mut *tx).await?;
            // Keep every existing workspace id: frontier/context projections, knowledge runs and
            // channel bindings are still keyed by it, so rewriting it would orphan those rows.
            let legacy: Vec<String> = sqlx::query_scalar(
                "SELECT DISTINCT workspace_id FROM sessions \
                 WHERE (owner_id IS NULL OR trim(owner_id)='') \
                 AND workspace_id IS NOT NULL AND trim(workspace_id)<>''",
            )
            .fetch_all(&mut *tx)
            .await?;
            for workspace_id in legacy {
                sqlx::query("INSERT INTO team_workspaces(workspace_id,owner_id,name,is_default,created_at,updated_at) VALUES(?,?,'Local development',0,datetime('now'),datetime('now')) ON CONFLICT DO NOTHING")
                    .bind(&workspace_id).bind(&nil).execute(&mut *tx).await?;
            }
            sqlx::query("UPDATE sessions SET workspace_id=? WHERE (owner_id IS NULL OR trim(owner_id)='') AND (workspace_id IS NULL OR trim(workspace_id)='')")
                .bind(&nil).execute(&mut *tx).await?;
            let updated = sqlx::query(
                "UPDATE sessions SET owner_id=? WHERE owner_id IS NULL OR trim(owner_id)=''",
            )
            .bind(&nil)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            tx.commit().await?;
            Ok(updated)
        }.await;
        pool.close().await;
        result
    }
}
