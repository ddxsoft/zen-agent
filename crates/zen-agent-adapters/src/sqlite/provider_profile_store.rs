use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    CredentialReference, ProviderApiFormat, ProviderAuthSource, ProviderProfile, ProviderProfileId,
    ProviderProfileName, ProviderProfileReadinessState,
};
use zen_agent_ports::{
    ProviderProfileStorePort, SwitchActiveModelRequest, SwitchActiveProfileRequest,
};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderProfileRecordMeta {
    pub profile: ProviderProfile,
    pub revision: u64,
    pub secret_hint: Option<String>,
    pub is_active: bool,
}

#[derive(Debug)]
pub enum ProviderProfileMutationError {
    NotFound,
    RevisionConflict { current_revision: u64 },
    ActiveProfileProtected,
    InvalidInput(String),
    Storage(anyhow::Error),
}

impl std::fmt::Display for ProviderProfileMutationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => formatter.write_str("provider profile not found"),
            Self::RevisionConflict { current_revision } => {
                write!(
                    formatter,
                    "revision conflict (current revision: {current_revision})"
                )
            }
            Self::ActiveProfileProtected => {
                formatter.write_str("cannot delete the currently active provider profile")
            }
            Self::InvalidInput(message) => formatter.write_str(message),
            Self::Storage(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for ProviderProfileMutationError {}

impl From<anyhow::Error> for ProviderProfileMutationError {
    fn from(error: anyhow::Error) -> Self {
        Self::Storage(error)
    }
}

impl From<sqlx::Error> for ProviderProfileMutationError {
    fn from(error: sqlx::Error) -> Self {
        Self::Storage(error.into())
    }
}

impl SqliteRuntimeStateStore {
    pub async fn list_provider_profiles_with_meta(
        &self,
    ) -> Result<Vec<ProviderProfileRecordMeta>> {
        let rows = sqlx::query(
            r#"
            SELECT profile_id, profile_name, provider, api_format, auth_source, credential_ref,
                   base_url, base_url_host_summary, api_version, default_model, active_model,
                   allowed_models_json, tool_calls_state, tool_calls_unsupported_reason,
                   streaming_state, streaming_unsupported_reason, max_context_units,
                   auto_compact_threshold, readiness_state, trust_policy_ref, is_active,
                   revision, secret_hint, created_at, updated_at
            FROM provider_profiles
            ORDER BY is_active DESC, profile_name ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(map_provider_profile_meta_row)
            .collect()
    }

    pub async fn get_provider_profile_with_meta(
        &self,
        name: &ProviderProfileName,
    ) -> Result<Option<ProviderProfileRecordMeta>> {
        let row = sqlx::query(
            r#"
            SELECT profile_id, profile_name, provider, api_format, auth_source, credential_ref,
                   base_url, base_url_host_summary, api_version, default_model, active_model,
                   allowed_models_json, tool_calls_state, tool_calls_unsupported_reason,
                   streaming_state, streaming_unsupported_reason, max_context_units,
                   auto_compact_threshold, readiness_state, trust_policy_ref, is_active,
                   revision, secret_hint, created_at, updated_at
            FROM provider_profiles
            WHERE profile_name = ?1
            "#,
        )
        .bind(name.as_str())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_provider_profile_meta_row).transpose()
    }

    /// Create or update a provider profile with transactional optimistic concurrency.
    ///
    /// - When the profile exists, `expected_revision` must match the stored revision;
    ///   `revision` is incremented by 1 and `created_at` / `is_active` are preserved.
    /// - When the profile does not exist, `expected_revision` must be `None` or `Some(0)`;
    ///   `revision` starts at 1 and `is_active` becomes true only if no active profile exists.
    /// - `secret_hint_update`: `None` preserves existing hint, `Some(None)` clears it,
    ///   `Some(Some(h))` replaces it.
    pub async fn upsert_provider_profile_checked(
        &self,
        profile: ProviderProfile,
        expected_revision: Option<u64>,
        secret_hint_update: Option<Option<String>>,
    ) -> std::result::Result<ProviderProfileRecordMeta, ProviderProfileMutationError> {
        profile
            .validate()
            .map_err(|error| ProviderProfileMutationError::InvalidInput(error.to_string()))?;

        let mut tx = self.pool.begin().await?;
        let existing = sqlx::query(
            r#"
            SELECT profile_id, is_active, created_at, revision, secret_hint
            FROM provider_profiles
            WHERE profile_name = ?1
            "#,
        )
        .bind(profile.profile_name.as_str())
        .fetch_optional(&mut *tx)
        .await?;

        let (profile_id, is_active, created_at, next_revision, secret_hint) =
            if let Some(row) = existing {
                let current_revision = i64_to_u64(row.get::<i64, _>("revision"), "revision")?;
                if expected_revision != Some(current_revision) {
                    return Err(ProviderProfileMutationError::RevisionConflict {
                        current_revision,
                    });
                }
                let preserved_id = row.get::<String, _>("profile_id");
                let is_active = row.get::<i64, _>("is_active") == 1;
                let created_at = row.get::<String, _>("created_at");
                let existing_hint = row.get::<Option<String>, _>("secret_hint");
                let secret_hint = match secret_hint_update {
                    Some(next) => next,
                    None => existing_hint,
                };
                (
                    preserved_id,
                    is_active,
                    created_at,
                    current_revision.saturating_add(1),
                    secret_hint,
                )
            } else {
                if expected_revision.is_some_and(|rev| rev != 0) {
                    return Err(ProviderProfileMutationError::RevisionConflict {
                        current_revision: 0,
                    });
                }
                let active_count: i64 =
                    sqlx::query_scalar("SELECT COUNT(*) FROM provider_profiles WHERE is_active = 1")
                        .fetch_one(&mut *tx)
                        .await?;
                let secret_hint = secret_hint_update.flatten();
                (
                    profile.profile_id.0.to_string(),
                    active_count == 0,
                    format_timestamp(profile.created_at)?,
                    1_u64,
                    secret_hint,
                )
            };

        let now = OffsetDateTime::now_utc();
        let updated_at = format_timestamp(now)?;
        sqlx::query(
            r#"
            INSERT INTO provider_profiles (
                profile_id,
                profile_name,
                provider,
                api_format,
                auth_source,
                credential_ref,
                base_url,
                base_url_host_summary,
                api_version,
                default_model,
                active_model,
                allowed_models_json,
                tool_calls_state,
                tool_calls_unsupported_reason,
                streaming_state,
                streaming_unsupported_reason,
                max_context_units,
                auto_compact_threshold,
                readiness_state,
                trust_policy_ref,
                is_active,
                revision,
                secret_hint,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25)
            ON CONFLICT(profile_name) DO UPDATE SET
                profile_id = excluded.profile_id,
                provider = excluded.provider,
                api_format = excluded.api_format,
                auth_source = excluded.auth_source,
                credential_ref = excluded.credential_ref,
                base_url = excluded.base_url,
                base_url_host_summary = excluded.base_url_host_summary,
                api_version = excluded.api_version,
                default_model = excluded.default_model,
                active_model = excluded.active_model,
                allowed_models_json = excluded.allowed_models_json,
                tool_calls_state = excluded.tool_calls_state,
                tool_calls_unsupported_reason = excluded.tool_calls_unsupported_reason,
                streaming_state = excluded.streaming_state,
                streaming_unsupported_reason = excluded.streaming_unsupported_reason,
                max_context_units = excluded.max_context_units,
                auto_compact_threshold = excluded.auto_compact_threshold,
                readiness_state = excluded.readiness_state,
                trust_policy_ref = excluded.trust_policy_ref,
                is_active = excluded.is_active,
                revision = excluded.revision,
                secret_hint = excluded.secret_hint,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(profile_id)
        .bind(profile.profile_name.as_str())
        .bind(profile.provider.clone())
        .bind(profile.api_format.as_str())
        .bind(profile.auth_source.as_str())
        .bind(
            profile
                .credential_ref
                .as_ref()
                .map(|credential_ref| credential_ref.as_str().to_owned()),
        )
        .bind(profile.base_url.clone())
        .bind(profile.base_url_host_summary.clone())
        .bind(profile.api_version.clone())
        .bind(profile.default_model.clone())
        .bind(profile.active_model.clone())
        .bind(serde_json::to_string(&profile.allowed_models).map_err(anyhow::Error::from)?)
        .bind(profile.tool_calls_state.clone())
        .bind(profile.tool_calls_unsupported_reason.clone())
        .bind(profile.streaming_state.clone())
        .bind(profile.streaming_unsupported_reason.clone())
        .bind(i64::from(profile.max_context_units))
        .bind(i64::from(profile.auto_compact_threshold))
        .bind(profile.readiness_state.as_str())
        .bind(profile.trust_policy_ref.clone())
        .bind(if is_active { 1_i64 } else { 0_i64 })
        .bind(i64::try_from(next_revision).map_err(|_| anyhow!("revision overflow"))?)
        .bind(secret_hint)
        .bind(created_at)
        .bind(updated_at)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        self.get_provider_profile_with_meta(&profile.profile_name)
            .await?
            .ok_or_else(|| {
                ProviderProfileMutationError::Storage(anyhow!(
                    "provider profile missing after checked upsert"
                ))
            })
    }

    pub async fn delete_provider_profile_checked(
        &self,
        name: &ProviderProfileName,
        expected_revision: u64,
    ) -> std::result::Result<(), ProviderProfileMutationError> {
        let mut tx = self.pool.begin().await?;
        let existing = sqlx::query(
            r#"
            SELECT is_active, revision
            FROM provider_profiles
            WHERE profile_name = ?1
            "#,
        )
        .bind(name.as_str())
        .fetch_optional(&mut *tx)
        .await?;

        let Some(row) = existing else {
            return Err(ProviderProfileMutationError::NotFound);
        };
        let is_active = row.get::<i64, _>("is_active") == 1;
        let current_revision = i64_to_u64(row.get::<i64, _>("revision"), "revision")?;
        if is_active {
            return Err(ProviderProfileMutationError::ActiveProfileProtected);
        }
        if current_revision != expected_revision {
            return Err(ProviderProfileMutationError::RevisionConflict { current_revision });
        }

        sqlx::query("DELETE FROM provider_profiles WHERE profile_name = ?1")
            .bind(name.as_str())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

async fn open_readonly_provider_profile_pool(
    database_url: &str,
) -> Result<Option<sqlx::SqlitePool>> {
    let path = database_url
        .strip_prefix("sqlite://")
        .ok_or_else(|| anyhow!("provider profile store requires a sqlite:// database URL"))?;
    if path.is_empty() || path.contains(['?', '#']) {
        return Err(anyhow!(
            "provider profile store requires a plain SQLite filesystem path"
        ));
    }
    if !std::path::Path::new(path).is_file() {
        return Ok(None);
    }
    let options = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .create_if_missing(false)
        .busy_timeout(std::time::Duration::from_secs(5));
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(5))
        .connect_with(options)
        .await?;
    Ok(Some(pool))
}

async fn query_provider_profiles_readonly(
    database_url: &str,
    active_only: bool,
) -> Result<Vec<ProviderProfile>> {
    let Some(pool) = open_readonly_provider_profile_pool(database_url).await? else {
        return Ok(Vec::new());
    };
    let sql = if active_only {
        r#"
        SELECT profile_id, profile_name, provider, api_format, auth_source, credential_ref,
               base_url, base_url_host_summary, api_version, default_model, active_model,
               allowed_models_json, tool_calls_state, tool_calls_unsupported_reason,
               streaming_state, streaming_unsupported_reason, max_context_units,
               auto_compact_threshold, readiness_state, trust_policy_ref, created_at,
               updated_at
        FROM provider_profiles
        WHERE is_active = 1
        LIMIT 1
        "#
    } else {
        r#"
        SELECT profile_id, profile_name, provider, api_format, auth_source, credential_ref,
               base_url, base_url_host_summary, api_version, default_model, active_model,
               allowed_models_json, tool_calls_state, tool_calls_unsupported_reason,
               streaming_state, streaming_unsupported_reason, max_context_units,
               auto_compact_threshold, readiness_state, trust_policy_ref, created_at,
               updated_at
        FROM provider_profiles
        ORDER BY is_active DESC, profile_name ASC
        "#
    };
    let result = sqlx::query(sql).fetch_all(&pool).await;
    pool.close().await;
    let rows = match result {
        Ok(rows) => rows,
        Err(error) if error.to_string().to_ascii_lowercase().contains("no such table") => {
            return Ok(Vec::new())
        }
        Err(error) => return Err(error.into()),
    };
    rows.into_iter().map(map_provider_profile_row).collect()
}

pub async fn read_provider_profiles_readonly(
    database_url: &str,
) -> Result<Vec<ProviderProfile>> {
    query_provider_profiles_readonly(database_url, false).await
}

pub async fn read_active_provider_profile_readonly(
    database_url: &str,
) -> Result<Option<ProviderProfile>> {
    Ok(query_provider_profiles_readonly(database_url, true)
        .await?
        .into_iter()
        .next())
}

#[async_trait]
impl ProviderProfileStorePort for SqliteRuntimeStateStore {
    async fn upsert_provider_profile(&self, profile: ProviderProfile) -> Result<ProviderProfile> {
        profile.validate()?;
        let existing = sqlx::query(
            r#"
            SELECT is_active, created_at
            FROM provider_profiles
            WHERE profile_name = ?1
            "#,
        )
        .bind(profile.profile_name.as_str())
        .fetch_optional(&self.pool)
        .await?;

        let active_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM provider_profiles WHERE is_active = 1")
                .fetch_one(&self.pool)
                .await?;
        let is_active = existing
            .as_ref()
            .map(|row| row.get::<i64, _>("is_active") == 1)
            .unwrap_or(active_count == 0);
        let created_at = existing
            .as_ref()
            .map(|row| row.get::<&str, _>("created_at").to_owned())
            .unwrap_or(format_timestamp(profile.created_at)?);
        let now = OffsetDateTime::now_utc();

        sqlx::query(
            r#"
            INSERT INTO provider_profiles (
                profile_id,
                profile_name,
                provider,
                api_format,
                auth_source,
                credential_ref,
                base_url,
                base_url_host_summary,
                api_version,
                default_model,
                active_model,
                allowed_models_json,
                tool_calls_state,
                tool_calls_unsupported_reason,
                streaming_state,
                streaming_unsupported_reason,
                max_context_units,
                auto_compact_threshold,
                readiness_state,
                trust_policy_ref,
                is_active,
                created_at,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)
            ON CONFLICT(profile_name) DO UPDATE SET
                profile_id = excluded.profile_id,
                provider = excluded.provider,
                api_format = excluded.api_format,
                auth_source = excluded.auth_source,
                credential_ref = excluded.credential_ref,
                base_url = excluded.base_url,
                base_url_host_summary = excluded.base_url_host_summary,
                api_version = excluded.api_version,
                default_model = excluded.default_model,
                active_model = excluded.active_model,
                allowed_models_json = excluded.allowed_models_json,
                tool_calls_state = excluded.tool_calls_state,
                tool_calls_unsupported_reason = excluded.tool_calls_unsupported_reason,
                streaming_state = excluded.streaming_state,
                streaming_unsupported_reason = excluded.streaming_unsupported_reason,
                max_context_units = excluded.max_context_units,
                auto_compact_threshold = excluded.auto_compact_threshold,
                readiness_state = excluded.readiness_state,
                trust_policy_ref = excluded.trust_policy_ref,
                is_active = excluded.is_active,
                revision = provider_profiles.revision + 1,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(profile.profile_id.0.to_string())
        .bind(profile.profile_name.as_str())
        .bind(profile.provider.clone())
        .bind(profile.api_format.as_str())
        .bind(profile.auth_source.as_str())
        .bind(
            profile
                .credential_ref
                .as_ref()
                .map(|credential_ref| credential_ref.as_str().to_owned()),
        )
        .bind(profile.base_url.clone())
        .bind(profile.base_url_host_summary.clone())
        .bind(profile.api_version.clone())
        .bind(profile.default_model.clone())
        .bind(profile.active_model.clone())
        .bind(serde_json::to_string(&profile.allowed_models)?)
        .bind(profile.tool_calls_state.clone())
        .bind(profile.tool_calls_unsupported_reason.clone())
        .bind(profile.streaming_state.clone())
        .bind(profile.streaming_unsupported_reason.clone())
        .bind(i64::from(profile.max_context_units))
        .bind(i64::from(profile.auto_compact_threshold))
        .bind(profile.readiness_state.as_str())
        .bind(profile.trust_policy_ref.clone())
        .bind(if is_active { 1_i64 } else { 0_i64 })
        .bind(created_at)
        .bind(format_timestamp(now)?)
        .execute(&self.pool)
        .await?;

        self.get_provider_profile_by_name(&profile.profile_name)
            .await?
            .ok_or_else(|| anyhow!("provider profile missing after upsert"))
    }

    async fn list_provider_profiles(&self) -> Result<Vec<ProviderProfile>> {
        let rows = sqlx::query(
            r#"
            SELECT profile_id, profile_name, provider, api_format, auth_source, credential_ref,
                   base_url, base_url_host_summary, api_version, default_model, active_model,
                   allowed_models_json, tool_calls_state, tool_calls_unsupported_reason,
                   streaming_state, streaming_unsupported_reason, max_context_units,
                   auto_compact_threshold, readiness_state, trust_policy_ref, created_at,
                   updated_at
            FROM provider_profiles
            ORDER BY is_active DESC, profile_name ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_provider_profile_row).collect()
    }

    async fn get_provider_profile_by_name(
        &self,
        name: &ProviderProfileName,
    ) -> Result<Option<ProviderProfile>> {
        let row = sqlx::query(
            r#"
            SELECT profile_id, profile_name, provider, api_format, auth_source, credential_ref,
                   base_url, base_url_host_summary, api_version, default_model, active_model,
                   allowed_models_json, tool_calls_state, tool_calls_unsupported_reason,
                   streaming_state, streaming_unsupported_reason, max_context_units,
                   auto_compact_threshold, readiness_state, trust_policy_ref, created_at,
                   updated_at
            FROM provider_profiles
            WHERE profile_name = ?1
            "#,
        )
        .bind(name.as_str())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_provider_profile_row).transpose()
    }

    async fn get_active_provider_profile(&self) -> Result<Option<ProviderProfile>> {
        let row = sqlx::query(
            r#"
            SELECT profile_id, profile_name, provider, api_format, auth_source, credential_ref,
                   base_url, base_url_host_summary, api_version, default_model, active_model,
                   allowed_models_json, tool_calls_state, tool_calls_unsupported_reason,
                   streaming_state, streaming_unsupported_reason, max_context_units,
                   auto_compact_threshold, readiness_state, trust_policy_ref, created_at,
                   updated_at
            FROM provider_profiles
            WHERE is_active = 1
            LIMIT 1
            "#,
        )
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_provider_profile_row).transpose()
    }

    async fn switch_active_provider_profile(
        &self,
        request: SwitchActiveProfileRequest,
    ) -> Result<Option<ProviderProfile>> {
        if self
            .get_provider_profile_by_name(&request.profile_name)
            .await?
            .is_none()
        {
            return Ok(None);
        }

        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE provider_profiles SET is_active = 0 WHERE is_active = 1")
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            r#"
            UPDATE provider_profiles
            SET is_active = 1, updated_at = ?2
            WHERE profile_name = ?1
            "#,
        )
        .bind(request.profile_name.as_str())
        .bind(format_timestamp(OffsetDateTime::now_utc())?)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        self.get_provider_profile_by_name(&request.profile_name)
            .await
    }

    async fn switch_active_model(
        &self,
        request: SwitchActiveModelRequest,
    ) -> Result<Option<ProviderProfile>> {
        let Some(mut profile) = self
            .get_provider_profile_by_name(&request.profile_name)
            .await?
        else {
            return Ok(None);
        };
        if !profile
            .allowed_models
            .iter()
            .any(|model| model.model == request.model)
        {
            return Err(anyhow!("requested model is not configured"));
        }

        profile.active_model = request.model;
        profile.updated_at = OffsetDateTime::now_utc();
        profile.validate()?;

        sqlx::query(
            r#"
            UPDATE provider_profiles
            SET active_model = ?2, revision = revision + 1, updated_at = ?3
            WHERE profile_name = ?1
            "#,
        )
        .bind(profile.profile_name.as_str())
        .bind(profile.active_model.clone())
        .bind(format_timestamp(profile.updated_at)?)
        .execute(&self.pool)
        .await?;

        self.get_provider_profile_by_name(&profile.profile_name)
            .await
    }
}

fn map_provider_profile_row(row: sqlx::sqlite::SqliteRow) -> Result<ProviderProfile> {
    let profile = ProviderProfile {
        profile_id: ProviderProfileId(Uuid::parse_str(row.get::<&str, _>("profile_id"))?),
        profile_name: ProviderProfileName::new(row.get::<&str, _>("profile_name"))?,
        provider: row.get("provider"),
        api_format: parse_api_format(row.get::<&str, _>("api_format"))?,
        auth_source: parse_auth_source(row.get::<&str, _>("auth_source"))?,
        credential_ref: row
            .get::<Option<String>, _>("credential_ref")
            .map(CredentialReference::new)
            .transpose()?,
        base_url: row.get("base_url"),
        base_url_host_summary: row.get("base_url_host_summary"),
        api_version: row.get("api_version"),
        default_model: row.get("default_model"),
        active_model: row.get("active_model"),
        allowed_models: serde_json::from_str(row.get::<&str, _>("allowed_models_json"))?,
        tool_calls_state: row.get("tool_calls_state"),
        tool_calls_unsupported_reason: row.get("tool_calls_unsupported_reason"),
        streaming_state: row.get("streaming_state"),
        streaming_unsupported_reason: row.get("streaming_unsupported_reason"),
        max_context_units: i64_to_u32(row.get::<i64, _>("max_context_units"), "max_context_units")?,
        auto_compact_threshold: i64_to_u32(
            row.get::<i64, _>("auto_compact_threshold"),
            "auto_compact_threshold",
        )?,
        readiness_state: parse_readiness_state(row.get::<&str, _>("readiness_state"))?,
        trust_policy_ref: row.get("trust_policy_ref"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    };
    profile.validate()?;
    Ok(profile)
}

fn parse_api_format(value: &str) -> Result<ProviderApiFormat> {
    match value {
        "stub" => Ok(ProviderApiFormat::Stub),
        "openai_compatible" => Ok(ProviderApiFormat::OpenAiCompatible),
        "anthropic_compatible" => Ok(ProviderApiFormat::AnthropicCompatible),
        _ => Err(anyhow!("unknown provider api format: {value}")),
    }
}

fn parse_auth_source(value: &str) -> Result<ProviderAuthSource> {
    match value {
        "none" => Ok(ProviderAuthSource::None),
        "credential_ref" => Ok(ProviderAuthSource::CredentialRef),
        _ => Err(anyhow!("unknown provider auth source: {value}")),
    }
}

fn parse_readiness_state(value: &str) -> Result<ProviderProfileReadinessState> {
    match value {
        "ready" => Ok(ProviderProfileReadinessState::Ready),
        "warning" => Ok(ProviderProfileReadinessState::Warning),
        "blocked" => Ok(ProviderProfileReadinessState::Blocked),
        _ => Err(anyhow!("unknown provider profile readiness state: {value}")),
    }
}

fn map_provider_profile_meta_row(row: sqlx::sqlite::SqliteRow) -> Result<ProviderProfileRecordMeta> {
    let is_active = row.get::<i64, _>("is_active") == 1;
    let revision = i64_to_u64(row.get::<i64, _>("revision"), "revision")?;
    let secret_hint = row.get::<Option<String>, _>("secret_hint");
    let profile = map_provider_profile_row(row)?;
    Ok(ProviderProfileRecordMeta {
        profile,
        revision,
        secret_hint,
        is_active,
    })
}

fn i64_to_u32(value: i64, field: &str) -> Result<u32> {
    u32::try_from(value).map_err(|_| anyhow!("{field} out of range: {value}"))
}

fn i64_to_u64(value: i64, field: &str) -> Result<u64> {
    u64::try_from(value).map_err(|_| anyhow!("{field} out of range: {value}"))
}
