use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use time::OffsetDateTime;

use super::provider_profile_store::ProviderProfileMutationError;
use super::session_store::format_timestamp;
use super::SqliteRuntimeStateStore;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredWorkbenchWebSearchConfig {
    pub revision: u64,
    pub enabled: bool,
    pub provider: String,
    pub endpoint: String,
    pub api_key_env: Option<String>,
    pub secret_hint: Option<String>,
    pub max_results: usize,
    pub safe_search: String,
    pub allowed_domains: Vec<String>,
    pub blocked_domains: Vec<String>,
    pub updated_at: String,
}

impl Default for StoredWorkbenchWebSearchConfig {
    fn default() -> Self {
        Self {
            revision: 0,
            enabled: false,
            provider: "tavily".to_owned(),
            endpoint: "https://api.tavily.com".to_owned(),
            api_key_env: Some("TAVILY_API_KEY".to_owned()),
            secret_hint: None,
            max_results: 5,
            safe_search: "moderate".to_owned(),
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            updated_at: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredWorkbenchSkillsConfig {
    pub revision: u64,
    pub extra_dirs: Vec<String>,
    pub auto_refresh_catalog: bool,
    pub default_workspace_skills: Vec<String>,
    pub updated_at: String,
}

impl Default for StoredWorkbenchSkillsConfig {
    fn default() -> Self {
        Self {
            revision: 0,
            extra_dirs: Vec::new(),
            auto_refresh_catalog: true,
            default_workspace_skills: Vec::new(),
            updated_at: String::new(),
        }
    }
}

impl SqliteRuntimeStateStore {
    pub async fn get_workbench_web_search_config(
        &self,
    ) -> Result<Option<StoredWorkbenchWebSearchConfig>> {
        let row = sqlx::query(
            r#"
            SELECT revision, enabled, provider, endpoint, api_key_env, secret_hint,
                   max_results, safe_search, allowed_domains_json, blocked_domains_json,
                   updated_at
            FROM workbench_web_search_config
            WHERE id = 1
            "#,
        )
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_web_search_row).transpose()
    }

    pub async fn upsert_workbench_web_search_config_checked(
        &self,
        expected_revision: u64,
        mut next: StoredWorkbenchWebSearchConfig,
    ) -> std::result::Result<StoredWorkbenchWebSearchConfig, ProviderProfileMutationError> {
        let mut tx = self.pool.begin().await?;
        let existing: Option<i64> =
            sqlx::query_scalar("SELECT revision FROM workbench_web_search_config WHERE id = 1")
                .fetch_optional(&mut *tx)
                .await?;
        let current_revision = parse_revision(existing, "workbench_web_search_config")?;
        if current_revision != expected_revision {
            return Err(ProviderProfileMutationError::RevisionConflict { current_revision });
        }
        let next_revision = current_revision.saturating_add(1);
        let updated_at = format_timestamp(OffsetDateTime::now_utc())?;
        let allowed_json =
            serde_json::to_string(&next.allowed_domains).map_err(anyhow::Error::from)?;
        let blocked_json =
            serde_json::to_string(&next.blocked_domains).map_err(anyhow::Error::from)?;

        sqlx::query(
            r#"
            INSERT INTO workbench_web_search_config (
                id,
                revision,
                enabled,
                provider,
                endpoint,
                api_key_env,
                secret_hint,
                max_results,
                safe_search,
                allowed_domains_json,
                blocked_domains_json,
                updated_at
            )
            VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
            ON CONFLICT(id) DO UPDATE SET
                revision = excluded.revision,
                enabled = excluded.enabled,
                provider = excluded.provider,
                endpoint = excluded.endpoint,
                api_key_env = excluded.api_key_env,
                secret_hint = excluded.secret_hint,
                max_results = excluded.max_results,
                safe_search = excluded.safe_search,
                allowed_domains_json = excluded.allowed_domains_json,
                blocked_domains_json = excluded.blocked_domains_json,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(i64::try_from(next_revision).map_err(|_| anyhow!("revision overflow"))?)
        .bind(if next.enabled { 1_i64 } else { 0_i64 })
        .bind(&next.provider)
        .bind(&next.endpoint)
        .bind(&next.api_key_env)
        .bind(&next.secret_hint)
        .bind(i64::try_from(next.max_results).map_err(|_| anyhow!("max_results overflow"))?)
        .bind(&next.safe_search)
        .bind(allowed_json)
        .bind(blocked_json)
        .bind(&updated_at)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        next.revision = next_revision;
        next.updated_at = updated_at;
        Ok(next)
    }

    pub async fn get_workbench_skills_config(&self) -> Result<Option<StoredWorkbenchSkillsConfig>> {
        let row = sqlx::query(
            r#"
            SELECT revision, extra_dirs_json, auto_refresh_catalog,
                   default_workspace_skills_json, updated_at
            FROM workbench_skills_config
            WHERE id = 1
            "#,
        )
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_skills_row).transpose()
    }

    pub async fn upsert_workbench_skills_config_checked(
        &self,
        expected_revision: u64,
        mut next: StoredWorkbenchSkillsConfig,
    ) -> std::result::Result<StoredWorkbenchSkillsConfig, ProviderProfileMutationError> {
        let mut tx = self.pool.begin().await?;
        let existing: Option<i64> =
            sqlx::query_scalar("SELECT revision FROM workbench_skills_config WHERE id = 1")
                .fetch_optional(&mut *tx)
                .await?;
        let current_revision = parse_revision(existing, "workbench_skills_config")?;
        if current_revision != expected_revision {
            return Err(ProviderProfileMutationError::RevisionConflict { current_revision });
        }
        let next_revision = current_revision.saturating_add(1);
        let updated_at = format_timestamp(OffsetDateTime::now_utc())?;
        let extra_dirs_json =
            serde_json::to_string(&next.extra_dirs).map_err(anyhow::Error::from)?;
        let default_skills_json =
            serde_json::to_string(&next.default_workspace_skills).map_err(anyhow::Error::from)?;

        sqlx::query(
            r#"
            INSERT INTO workbench_skills_config (
                id,
                revision,
                extra_dirs_json,
                auto_refresh_catalog,
                default_workspace_skills_json,
                updated_at
            )
            VALUES (1, ?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(id) DO UPDATE SET
                revision = excluded.revision,
                extra_dirs_json = excluded.extra_dirs_json,
                auto_refresh_catalog = excluded.auto_refresh_catalog,
                default_workspace_skills_json = excluded.default_workspace_skills_json,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(i64::try_from(next_revision).map_err(|_| anyhow!("revision overflow"))?)
        .bind(extra_dirs_json)
        .bind(if next.auto_refresh_catalog {
            1_i64
        } else {
            0_i64
        })
        .bind(default_skills_json)
        .bind(&updated_at)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        next.revision = next_revision;
        next.updated_at = updated_at;
        Ok(next)
    }

    pub async fn get_workbench_mcp_config_revision(&self, server_id: &str) -> Result<u64> {
        let existing: Option<i64> = sqlx::query_scalar(
            "SELECT revision FROM workbench_mcp_config_revisions WHERE server_id = ?1",
        )
        .bind(server_id)
        .fetch_optional(&self.pool)
        .await?;
        parse_revision(existing, "workbench_mcp_config_revisions").map_err(|err| anyhow!("{err:?}"))
    }

    pub async fn bump_workbench_mcp_config_revision_checked(
        &self,
        server_id: &str,
        expected_revision: u64,
    ) -> std::result::Result<u64, ProviderProfileMutationError> {
        let mut tx = self.pool.begin().await?;
        let existing: Option<i64> = sqlx::query_scalar(
            "SELECT revision FROM workbench_mcp_config_revisions WHERE server_id = ?1",
        )
        .bind(server_id)
        .fetch_optional(&mut *tx)
        .await?;
        let current_revision = parse_revision(existing, "workbench_mcp_config_revisions")?;
        if current_revision != expected_revision {
            return Err(ProviderProfileMutationError::RevisionConflict { current_revision });
        }
        let next_revision = current_revision.saturating_add(1);
        let updated_at = format_timestamp(OffsetDateTime::now_utc())?;
        sqlx::query(
            r#"
            INSERT INTO workbench_mcp_config_revisions (server_id, revision, updated_at)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(server_id) DO UPDATE SET
                revision = excluded.revision,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(server_id)
        .bind(i64::try_from(next_revision).map_err(|_| anyhow!("revision overflow"))?)
        .bind(&updated_at)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(next_revision)
    }

    pub async fn delete_workbench_mcp_config_revision_checked(
        &self,
        server_id: &str,
        expected_revision: u64,
    ) -> std::result::Result<(), ProviderProfileMutationError> {
        let mut tx = self.pool.begin().await?;
        let existing: Option<i64> = sqlx::query_scalar(
            "SELECT revision FROM workbench_mcp_config_revisions WHERE server_id = ?1",
        )
        .bind(server_id)
        .fetch_optional(&mut *tx)
        .await?;
        let current_revision = parse_revision(existing, "workbench_mcp_config_revisions")?;
        if current_revision != expected_revision {
            return Err(ProviderProfileMutationError::RevisionConflict { current_revision });
        }
        sqlx::query("DELETE FROM workbench_mcp_config_revisions WHERE server_id = ?1")
            .bind(server_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

fn parse_revision(
    existing: Option<i64>,
    table: &str,
) -> std::result::Result<u64, ProviderProfileMutationError> {
    match existing {
        Some(rev) => u64::try_from(rev).map_err(|_| {
            ProviderProfileMutationError::Storage(anyhow!("{table} revision out of range: {rev}"))
        }),
        None => Ok(0),
    }
}

fn map_web_search_row(row: sqlx::sqlite::SqliteRow) -> Result<StoredWorkbenchWebSearchConfig> {
    let revision_raw = row.get::<i64, _>("revision");
    let revision = u64::try_from(revision_raw).map_err(|_| {
        anyhow!("workbench_web_search_config revision out of range: {revision_raw}")
    })?;
    let max_results_raw = row.get::<i64, _>("max_results");
    let max_results = usize::try_from(max_results_raw).map_err(|_| {
        anyhow!("workbench_web_search_config max_results out of range: {max_results_raw}")
    })?;
    Ok(StoredWorkbenchWebSearchConfig {
        revision,
        enabled: row.get::<i64, _>("enabled") != 0,
        provider: row.get("provider"),
        endpoint: row.get("endpoint"),
        api_key_env: row.get("api_key_env"),
        secret_hint: row.get("secret_hint"),
        max_results,
        safe_search: row.get("safe_search"),
        allowed_domains: serde_json::from_str(row.get::<&str, _>("allowed_domains_json"))?,
        blocked_domains: serde_json::from_str(row.get::<&str, _>("blocked_domains_json"))?,
        updated_at: row.get("updated_at"),
    })
}

fn map_skills_row(row: sqlx::sqlite::SqliteRow) -> Result<StoredWorkbenchSkillsConfig> {
    let revision_raw = row.get::<i64, _>("revision");
    let revision = u64::try_from(revision_raw)
        .map_err(|_| anyhow!("workbench_skills_config revision out of range: {revision_raw}"))?;
    Ok(StoredWorkbenchSkillsConfig {
        revision,
        extra_dirs: serde_json::from_str(row.get::<&str, _>("extra_dirs_json"))?,
        auto_refresh_catalog: row.get::<i64, _>("auto_refresh_catalog") != 0,
        default_workspace_skills: serde_json::from_str(
            row.get::<&str, _>("default_workspace_skills_json"),
        )?,
        updated_at: row.get("updated_at"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::ApprovalTtlPolicy;

    #[tokio::test]
    async fn workbench_web_search_store_enforces_optimistic_concurrency() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("runtime.sqlite3");
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db, ttl)
            .await
            .unwrap();

        assert!(store
            .get_workbench_web_search_config()
            .await
            .unwrap()
            .is_none());

        let cfg = StoredWorkbenchWebSearchConfig {
            enabled: true,
            secret_hint: Some("tvl...99aa".to_owned()),
            max_results: 8,
            allowed_domains: vec!["docs.rs".to_owned()],
            ..StoredWorkbenchWebSearchConfig::default()
        };

        assert!(matches!(
            store
                .upsert_workbench_web_search_config_checked(1, cfg.clone())
                .await,
            Err(ProviderProfileMutationError::RevisionConflict {
                current_revision: 0
            })
        ));

        let rev1 = store
            .upsert_workbench_web_search_config_checked(0, cfg.clone())
            .await
            .unwrap();
        assert_eq!(rev1.revision, 1);
        assert_eq!(rev1.max_results, 8);
        assert_eq!(rev1.secret_hint.as_deref(), Some("tvl...99aa"));

        assert!(matches!(
            store
                .upsert_workbench_web_search_config_checked(0, cfg)
                .await,
            Err(ProviderProfileMutationError::RevisionConflict {
                current_revision: 1
            })
        ));

        let mut next = rev1;
        next.enabled = false;
        let rev2 = store
            .upsert_workbench_web_search_config_checked(1, next)
            .await
            .unwrap();
        assert_eq!(rev2.revision, 2);
        assert!(!rev2.enabled);
    }

    #[tokio::test]
    async fn workbench_skills_store_enforces_optimistic_concurrency() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("runtime.sqlite3");
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db, ttl)
            .await
            .unwrap();

        assert!(store.get_workbench_skills_config().await.unwrap().is_none());

        let cfg = StoredWorkbenchSkillsConfig {
            extra_dirs: vec!["custom-skills".to_owned()],
            auto_refresh_catalog: true,
            default_workspace_skills: vec!["research".to_owned()],
            ..StoredWorkbenchSkillsConfig::default()
        };

        assert!(matches!(
            store
                .upsert_workbench_skills_config_checked(1, cfg.clone())
                .await,
            Err(ProviderProfileMutationError::RevisionConflict {
                current_revision: 0
            })
        ));

        let rev1 = store
            .upsert_workbench_skills_config_checked(0, cfg.clone())
            .await
            .unwrap();
        assert_eq!(rev1.revision, 1);
        assert_eq!(rev1.extra_dirs, vec!["custom-skills"]);

        assert!(matches!(
            store.upsert_workbench_skills_config_checked(0, cfg).await,
            Err(ProviderProfileMutationError::RevisionConflict {
                current_revision: 1
            })
        ));

        let mut next = rev1;
        next.auto_refresh_catalog = false;
        let rev2 = store
            .upsert_workbench_skills_config_checked(1, next)
            .await
            .unwrap();
        assert_eq!(rev2.revision, 2);
        assert!(!rev2.auto_refresh_catalog);
    }

    #[tokio::test]
    async fn workbench_mcp_config_revision_enforces_optimistic_concurrency() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("runtime.sqlite3");
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db, ttl)
            .await
            .unwrap();

        assert_eq!(
            store
                .get_workbench_mcp_config_revision("docs")
                .await
                .unwrap(),
            0
        );
        assert!(matches!(
            store
                .bump_workbench_mcp_config_revision_checked("docs", 1)
                .await,
            Err(ProviderProfileMutationError::RevisionConflict {
                current_revision: 0
            })
        ));
        let rev1 = store
            .bump_workbench_mcp_config_revision_checked("docs", 0)
            .await
            .unwrap();
        assert_eq!(rev1, 1);
        assert_eq!(
            store
                .get_workbench_mcp_config_revision("docs")
                .await
                .unwrap(),
            1
        );
        assert!(matches!(
            store
                .delete_workbench_mcp_config_revision_checked("docs", 0)
                .await,
            Err(ProviderProfileMutationError::RevisionConflict {
                current_revision: 1
            })
        ));
        store
            .delete_workbench_mcp_config_revision_checked("docs", 1)
            .await
            .unwrap();
        assert_eq!(
            store
                .get_workbench_mcp_config_revision("docs")
                .await
                .unwrap(),
            0
        );
    }
}
