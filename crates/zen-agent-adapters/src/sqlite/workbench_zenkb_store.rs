use std::net::IpAddr;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;

use super::provider_profile_store::ProviderProfileMutationError;
use super::session_store::format_timestamp;
use super::SqliteRuntimeStateStore;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredZenKbRetrievalConfig {
    pub mode: String,
    pub top_k: usize,
    pub score_threshold: f64,
    pub timeout_ms: u64,
    pub include_citations: bool,
}

impl Default for StoredZenKbRetrievalConfig {
    fn default() -> Self {
        Self {
            mode: "hybrid".to_owned(),
            top_k: 8,
            score_threshold: 0.35,
            timeout_ms: 10_000,
            include_citations: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredWorkbenchZenKbConfig {
    pub revision: u64,
    pub enabled: bool,
    pub base_url: String,
    pub auth_mode: String,
    pub api_key_env: Option<String>,
    pub secret_hint: Option<String>,
    pub default_kb_ids: Vec<String>,
    pub retrieval: StoredZenKbRetrievalConfig,
    pub expected_instance_id: Option<Uuid>,
    pub allowed_addresses: Vec<IpAddr>,
    pub trust_policy_ref: Option<Uuid>,
    pub updated_at: String,
}

impl SqliteRuntimeStateStore {
    pub async fn get_workbench_zenkb_config(&self) -> Result<Option<StoredWorkbenchZenKbConfig>> {
        let row = sqlx::query(
            r#"
            SELECT revision, enabled, base_url, auth_mode, api_key_env, secret_hint,
                   default_kb_ids_json, retrieval_json, expected_instance_id,
                   allowed_addresses_json, trust_policy_ref, updated_at
            FROM workbench_zenkb_config
            WHERE id = 1
            "#,
        )
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_workbench_zenkb_row).transpose()
    }

    /// Persist the singleton workbench ZenKB config row with optimistic concurrency.
    ///
    /// When no row exists yet, the implicit current revision is `0`, so
    /// `expected_revision == 0` inserts the row with `revision = 1`.
    /// When a row exists, `expected_revision` must match the stored revision and
    /// is incremented by `1`.
    pub async fn upsert_workbench_zenkb_config_checked(
        &self,
        expected_revision: u64,
        mut next: StoredWorkbenchZenKbConfig,
    ) -> std::result::Result<StoredWorkbenchZenKbConfig, ProviderProfileMutationError> {
        let mut tx = self.pool.begin().await?;
        let existing: Option<i64> =
            sqlx::query_scalar("SELECT revision FROM workbench_zenkb_config WHERE id = 1")
                .fetch_optional(&mut *tx)
                .await?;

        let current_revision = match existing {
            Some(rev) => u64::try_from(rev).map_err(|_| {
                ProviderProfileMutationError::Storage(anyhow!("revision out of range: {rev}"))
            })?,
            None => 0,
        };
        if current_revision != expected_revision {
            return Err(ProviderProfileMutationError::RevisionConflict { current_revision });
        }

        let next_revision = current_revision.saturating_add(1);
        let updated_at = format_timestamp(OffsetDateTime::now_utc())?;
        let default_kb_ids_json =
            serde_json::to_string(&next.default_kb_ids).map_err(anyhow::Error::from)?;
        let retrieval_json = serde_json::to_string(&next.retrieval).map_err(anyhow::Error::from)?;
        let allowed_addresses_json =
            serde_json::to_string(&next.allowed_addresses).map_err(anyhow::Error::from)?;
        let expected_instance_id = next.expected_instance_id.map(|id| id.to_string());
        let trust_policy_ref = next.trust_policy_ref.map(|id| id.to_string());

        sqlx::query(
            r#"
            INSERT INTO workbench_zenkb_config (
                id,
                revision,
                enabled,
                base_url,
                auth_mode,
                api_key_env,
                secret_hint,
                default_kb_ids_json,
                retrieval_json,
                expected_instance_id,
                allowed_addresses_json,
                trust_policy_ref,
                updated_at
            )
            VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            ON CONFLICT(id) DO UPDATE SET
                revision = excluded.revision,
                enabled = excluded.enabled,
                base_url = excluded.base_url,
                auth_mode = excluded.auth_mode,
                api_key_env = excluded.api_key_env,
                secret_hint = excluded.secret_hint,
                default_kb_ids_json = excluded.default_kb_ids_json,
                retrieval_json = excluded.retrieval_json,
                expected_instance_id = excluded.expected_instance_id,
                allowed_addresses_json = excluded.allowed_addresses_json,
                trust_policy_ref = excluded.trust_policy_ref,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(i64::try_from(next_revision).map_err(|_| anyhow!("revision overflow"))?)
        .bind(if next.enabled { 1_i64 } else { 0_i64 })
        .bind(&next.base_url)
        .bind(&next.auth_mode)
        .bind(&next.api_key_env)
        .bind(&next.secret_hint)
        .bind(default_kb_ids_json)
        .bind(retrieval_json)
        .bind(expected_instance_id)
        .bind(allowed_addresses_json)
        .bind(trust_policy_ref)
        .bind(&updated_at)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        next.revision = next_revision;
        next.updated_at = updated_at;
        Ok(next)
    }
}

fn map_workbench_zenkb_row(row: sqlx::sqlite::SqliteRow) -> Result<StoredWorkbenchZenKbConfig> {
    let revision_raw = row.get::<i64, _>("revision");
    let revision = u64::try_from(revision_raw)
        .map_err(|_| anyhow!("workbench_zenkb_config revision out of range: {revision_raw}"))?;
    let enabled = row.get::<i64, _>("enabled") != 0;
    let default_kb_ids: Vec<String> =
        serde_json::from_str(row.get::<&str, _>("default_kb_ids_json"))?;
    let retrieval_raw = row.get::<&str, _>("retrieval_json");
    let retrieval = if retrieval_raw.trim().is_empty() || retrieval_raw.trim() == "{}" {
        StoredZenKbRetrievalConfig::default()
    } else {
        serde_json::from_str(retrieval_raw)?
    };
    let expected_instance_id = row
        .get::<Option<String>, _>("expected_instance_id")
        .filter(|s| !s.trim().is_empty())
        .map(|s| Uuid::parse_str(&s))
        .transpose()?;
    let allowed_addresses: Vec<IpAddr> =
        serde_json::from_str(row.get::<&str, _>("allowed_addresses_json"))?;
    let trust_policy_ref = row
        .get::<Option<String>, _>("trust_policy_ref")
        .filter(|s| !s.trim().is_empty())
        .map(|s| Uuid::parse_str(&s))
        .transpose()?;

    Ok(StoredWorkbenchZenKbConfig {
        revision,
        enabled,
        base_url: row.get("base_url"),
        auth_mode: row.get("auth_mode"),
        api_key_env: row.get("api_key_env"),
        secret_hint: row.get("secret_hint"),
        default_kb_ids,
        retrieval,
        expected_instance_id,
        allowed_addresses,
        trust_policy_ref,
        updated_at: row.get("updated_at"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use zen_agent_domain::{
        ApprovalTtlPolicy, ProviderApiFormat, ProviderAuthSource, ProviderModelDescriptor,
        ProviderProfile, ProviderProfileId, ProviderProfileName, ProviderProfileReadinessState,
    };

    fn test_profile(name: &str) -> ProviderProfile {
        ProviderProfile::new(
            ProviderProfileId(Uuid::new_v4()),
            ProviderProfileName::new(name).unwrap(),
            "stub".to_owned(),
            ProviderApiFormat::Stub,
            ProviderAuthSource::None,
            None,
            None,
            None,
            "stub".to_owned(),
            "stub".to_owned(),
            vec![ProviderModelDescriptor::new(
                "stub",
                "Stub",
                Some(8000),
                true,
                true,
            )],
            "supported".to_owned(),
            None,
            "supported".to_owned(),
            None,
            8000,
            6000,
            ProviderProfileReadinessState::Ready,
            None,
        )
        .unwrap()
    }

    #[tokio::test]
    async fn workbench_zenkb_store_enforces_optimistic_concurrency() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("runtime.sqlite3");
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db, ttl)
            .await
            .unwrap();

        assert!(store.get_workbench_zenkb_config().await.unwrap().is_none());

        let instance_id = Uuid::new_v4();
        let cfg = StoredWorkbenchZenKbConfig {
            revision: 0,
            enabled: true,
            base_url: "http://127.0.0.1:8080".to_owned(),
            auth_mode: "bearer_secret".to_owned(),
            api_key_env: None,
            secret_hint: Some("zkb...1234".to_owned()),
            default_kb_ids: vec![Uuid::new_v4().to_string()],
            retrieval: StoredZenKbRetrievalConfig::default(),
            expected_instance_id: Some(instance_id),
            allowed_addresses: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
            trust_policy_ref: Some(Uuid::new_v4()),
            updated_at: String::new(),
        };

        // Wrong expected revision on insert fails.
        assert!(matches!(
            store
                .upsert_workbench_zenkb_config_checked(1, cfg.clone())
                .await,
            Err(ProviderProfileMutationError::RevisionConflict {
                current_revision: 0
            })
        ));

        let rev1 = store
            .upsert_workbench_zenkb_config_checked(0, cfg.clone())
            .await
            .unwrap();
        assert_eq!(rev1.revision, 1);
        assert_eq!(rev1.secret_hint.as_deref(), Some("zkb...1234"));

        // Stale update fails.
        assert!(matches!(
            store
                .upsert_workbench_zenkb_config_checked(0, cfg.clone())
                .await,
            Err(ProviderProfileMutationError::RevisionConflict {
                current_revision: 1
            })
        ));

        let mut next = rev1.clone();
        next.enabled = false;
        let rev2 = store
            .upsert_workbench_zenkb_config_checked(1, next)
            .await
            .unwrap();
        assert_eq!(rev2.revision, 2);
        assert!(!rev2.enabled);
    }

    #[tokio::test]
    async fn provider_profile_checked_mutations_enforce_revision_active_guard_and_secret_hint() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("runtime.sqlite3");
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db, ttl)
            .await
            .unwrap();

        let p1 = store
            .upsert_provider_profile_checked(
                test_profile("primary"),
                Some(0),
                Some(Some("sk-...abcd".to_owned())),
            )
            .await
            .unwrap();
        assert_eq!(p1.revision, 1);
        assert!(p1.is_active);
        assert_eq!(p1.secret_hint.as_deref(), Some("sk-...abcd"));

        // Preserve secret_hint when update passes None.
        let p1_v2 = store
            .upsert_provider_profile_checked(test_profile("primary"), Some(1), None)
            .await
            .unwrap();
        assert_eq!(p1_v2.revision, 2);
        assert_eq!(p1_v2.secret_hint.as_deref(), Some("sk-...abcd"));

        // Clear secret_hint when update passes Some(None).
        let p1_v3 = store
            .upsert_provider_profile_checked(test_profile("primary"), Some(2), Some(None))
            .await
            .unwrap();
        assert_eq!(p1_v3.revision, 3);
        assert!(p1_v3.secret_hint.is_none());

        // Stale revision rejected.
        assert!(matches!(
            store
                .upsert_provider_profile_checked(test_profile("primary"), Some(2), None)
                .await,
            Err(ProviderProfileMutationError::RevisionConflict {
                current_revision: 3
            })
        ));

        // Active profile cannot be deleted.
        assert!(matches!(
            store
                .delete_provider_profile_checked(&ProviderProfileName::new("primary").unwrap(), 3)
                .await,
            Err(ProviderProfileMutationError::ActiveProfileProtected)
        ));

        let p2 = store
            .upsert_provider_profile_checked(test_profile("secondary"), None, None)
            .await
            .unwrap();
        assert!(!p2.is_active);
        assert_eq!(p2.revision, 1);

        // Wrong revision delete fails.
        assert!(matches!(
            store
                .delete_provider_profile_checked(&ProviderProfileName::new("secondary").unwrap(), 2)
                .await,
            Err(ProviderProfileMutationError::RevisionConflict {
                current_revision: 1
            })
        ));

        // Missing profile delete fails.
        assert!(matches!(
            store
                .delete_provider_profile_checked(&ProviderProfileName::new("missing").unwrap(), 1)
                .await,
            Err(ProviderProfileMutationError::NotFound)
        ));

        store
            .delete_provider_profile_checked(&ProviderProfileName::new("secondary").unwrap(), 1)
            .await
            .unwrap();
        assert!(store
            .get_provider_profile_with_meta(&ProviderProfileName::new("secondary").unwrap())
            .await
            .unwrap()
            .is_none());
    }
}
