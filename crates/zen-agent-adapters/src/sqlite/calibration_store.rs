use anyhow::{ensure, Result};
use async_trait::async_trait;
use sqlx::{Row, SqliteConnection};
use zen_agent_domain::{advance_calibration_state, CalibrationKey, CalibrationState};
use zen_agent_ports::{
    CalibrationObservationDisposition, CalibrationStoreError, CalibrationStorePort,
    ObserveCalibrationSampleOutcome, ObserveCalibrationSampleRequest,
};

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl CalibrationStorePort for SqliteRuntimeStateStore {
    async fn get_calibration_state(
        &self,
        key: &CalibrationKey,
        policy_revision: u16,
    ) -> Result<Option<CalibrationState>> {
        let row = sqlx::query(
            r#"
            SELECT provider_id, model_id, estimator_revision, policy_revision,
                   sample_count, ewma_ratio_millis, last_observed_ratio_millis, updated_at
            FROM calibration_states
            WHERE provider_id = ?1 AND model_id = ?2
              AND estimator_revision = ?3 AND policy_revision = ?4
            "#,
        )
        .bind(&key.provider_id)
        .bind(&key.model_id)
        .bind(i64::from(key.estimator_revision))
        .bind(i64::from(policy_revision))
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_state_row).transpose()
    }

    async fn observe_valid_sample(
        &self,
        request: ObserveCalibrationSampleRequest,
    ) -> Result<ObserveCalibrationSampleOutcome> {
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = observe_locked(&mut connection, request).await;
        finish_transaction(&mut connection, result).await
    }
}

async fn observe_locked(
    connection: &mut SqliteConnection,
    request: ObserveCalibrationSampleRequest,
) -> Result<ObserveCalibrationSampleOutcome> {
    ensure!(
        !request.observation_id.trim().is_empty(),
        "calibration observation id must not be empty"
    );
    request
        .policy
        .validate()
        .map_err(|error| anyhow::anyhow!(error.canonical_name()))?;
    let observation_digest = request.observation.digest();
    let key = &request.observation.key;

    let existing = sqlx::query(
        r#"
        SELECT observation_digest, provider_id, model_id,
               estimator_revision, policy_revision
        FROM calibration_observations
        WHERE observation_id = ?1
        "#,
    )
    .bind(&request.observation_id)
    .fetch_optional(&mut *connection)
    .await?;
    if let Some(existing) = existing {
        let estimator_revision = row_u16(&existing, "estimator_revision")?;
        let policy_revision = row_u16(&existing, "policy_revision")?;
        let matches = existing.get::<String, _>("observation_digest") == observation_digest
            && existing.get::<String, _>("provider_id") == key.provider_id
            && existing.get::<String, _>("model_id") == key.model_id
            && estimator_revision == key.estimator_revision
            && policy_revision == request.policy.policy_revision;
        if !matches {
            return Err(CalibrationStoreError::ObservationIdentityConflict.into());
        }
        let state = load_state_locked(connection, key, request.policy.policy_revision)
            .await?
            .ok_or(CalibrationStoreError::DuplicateStateMissing)?;
        return Ok(ObserveCalibrationSampleOutcome {
            disposition: CalibrationObservationDisposition::Duplicate,
            state,
        });
    }

    let current = load_state_locked(connection, key, request.policy.policy_revision).await?;
    let next = advance_calibration_state(
        current.as_ref(),
        &request.observation,
        &request.policy,
        request.observed_at,
    )
    .map_err(|error| anyhow::anyhow!(error.canonical_name()))?;

    sqlx::query(
        r#"
        INSERT INTO calibration_observations (
            observation_id, observation_digest, provider_id, model_id,
            estimator_revision, policy_revision, observed_ratio_millis, observed_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
        "#,
    )
    .bind(&request.observation_id)
    .bind(&observation_digest)
    .bind(&key.provider_id)
    .bind(&key.model_id)
    .bind(i64::from(key.estimator_revision))
    .bind(i64::from(request.policy.policy_revision))
    .bind(i64::from(request.observation.observed_ratio_millis))
    .bind(format_timestamp(request.observed_at)?)
    .execute(&mut *connection)
    .await?;

    sqlx::query(
        r#"
        INSERT INTO calibration_states (
            provider_id, model_id, estimator_revision, policy_revision,
            sample_count, ewma_ratio_millis, last_observed_ratio_millis, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
        ON CONFLICT(provider_id, model_id, estimator_revision, policy_revision) DO UPDATE SET
            sample_count = excluded.sample_count,
            ewma_ratio_millis = excluded.ewma_ratio_millis,
            last_observed_ratio_millis = excluded.last_observed_ratio_millis,
            updated_at = excluded.updated_at
        "#,
    )
    .bind(&next.key.provider_id)
    .bind(&next.key.model_id)
    .bind(i64::from(next.key.estimator_revision))
    .bind(i64::from(next.policy_revision))
    .bind(i64::try_from(next.sample_count)?)
    .bind(i64::from(next.ewma_ratio_millis))
    .bind(i64::from(next.last_observed_ratio_millis))
    .bind(format_timestamp(next.updated_at)?)
    .execute(&mut *connection)
    .await?;

    Ok(ObserveCalibrationSampleOutcome {
        disposition: CalibrationObservationDisposition::Applied,
        state: next,
    })
}

async fn load_state_locked(
    connection: &mut SqliteConnection,
    key: &CalibrationKey,
    policy_revision: u16,
) -> Result<Option<CalibrationState>> {
    let row = sqlx::query(
        r#"
        SELECT provider_id, model_id, estimator_revision, policy_revision,
               sample_count, ewma_ratio_millis, last_observed_ratio_millis, updated_at
        FROM calibration_states
        WHERE provider_id = ?1 AND model_id = ?2
          AND estimator_revision = ?3 AND policy_revision = ?4
        "#,
    )
    .bind(&key.provider_id)
    .bind(&key.model_id)
    .bind(i64::from(key.estimator_revision))
    .bind(i64::from(policy_revision))
    .fetch_optional(&mut *connection)
    .await?;
    row.map(map_state_row).transpose()
}

fn map_state_row(row: sqlx::sqlite::SqliteRow) -> Result<CalibrationState> {
    let updated_at = parse_timestamp(row.get::<&str, _>("updated_at"))
        .map_err(|_| CalibrationStoreError::MalformedState)?;
    Ok(CalibrationState {
        key: CalibrationKey {
            provider_id: row.get("provider_id"),
            model_id: row.get("model_id"),
            estimator_revision: row_u16(&row, "estimator_revision")?,
        },
        policy_revision: row_u16(&row, "policy_revision")?,
        sample_count: row_u64(&row, "sample_count")?,
        ewma_ratio_millis: row_u32(&row, "ewma_ratio_millis")?,
        last_observed_ratio_millis: row_u32(&row, "last_observed_ratio_millis")?,
        updated_at,
    })
}

fn row_u16(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<u16> {
    u16::try_from(row.get::<i64, _>(column))
        .map_err(|_| CalibrationStoreError::MalformedState.into())
}

fn row_u32(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<u32> {
    u32::try_from(row.get::<i64, _>(column))
        .map_err(|_| CalibrationStoreError::MalformedState.into())
}

fn row_u64(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<u64> {
    u64::try_from(row.get::<i64, _>(column))
        .map_err(|_| CalibrationStoreError::MalformedState.into())
}

async fn finish_transaction<T>(connection: &mut SqliteConnection, result: Result<T>) -> Result<T> {
    match result {
        Ok(value) => {
            sqlx::query("COMMIT").execute(connection).await?;
            Ok(value)
        }
        Err(error) => {
            let _ = sqlx::query("ROLLBACK").execute(connection).await;
            Err(error)
        }
    }
}
