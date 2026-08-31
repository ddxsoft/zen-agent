use std::{path::PathBuf, str::FromStr};

use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{CalibrationKey, CalibrationObservation, CalibrationPolicyV1};
use zen_agent_ports::{
    CalibrationObservationDisposition, CalibrationStoreError, CalibrationStorePort,
    ObserveCalibrationSampleRequest,
};

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}

fn key(provider: &str, model: &str) -> CalibrationKey {
    CalibrationKey {
        provider_id: provider.to_owned(),
        model_id: model.to_owned(),
        estimator_revision: 1,
    }
}

fn request(id: &str, key: CalibrationKey, actual: u32) -> ObserveCalibrationSampleRequest {
    ObserveCalibrationSampleRequest {
        observation_id: id.to_owned(),
        observation: CalibrationObservation {
            key,
            invocation_id: format!("invocation-{id}"),
            estimated_input_units: 1_000,
            actual_input_tokens: actual,
            observed_ratio_millis: actual,
        },
        policy: CalibrationPolicyV1::v0192_m3_selected(),
        observed_at: OffsetDateTime::UNIX_EPOCH,
    }
}

#[tokio::test]
async fn fresh_and_pre_m3_databases_receive_additive_calibration_schema() -> anyhow::Result<()> {
    let fresh_url = temp_sqlite_database_url("m3-calibration-fresh");
    let fresh = SqliteRuntimeStateStore::connect(&fresh_url).await?;
    assert!(fresh.busy_timeout_ms().await? >= 30_000);
    drop(fresh);
    assert_calibration_schema(&fresh_url).await?;

    let legacy_url = temp_sqlite_database_url("m3-calibration-legacy");
    let options =
        sqlx::sqlite::SqliteConnectOptions::from_str(&legacy_url)?.create_if_missing(true);
    let legacy = sqlx::SqlitePool::connect_with(options).await?;
    sqlx::query("CREATE TABLE legacy_m3_sentinel (value TEXT NOT NULL)")
        .execute(&legacy)
        .await?;
    sqlx::query("INSERT INTO legacy_m3_sentinel(value) VALUES ('preserved')")
        .execute(&legacy)
        .await?;
    drop(legacy);

    let migrated = SqliteRuntimeStateStore::connect(&legacy_url).await?;
    drop(migrated);
    assert_calibration_schema(&legacy_url).await?;
    let inspection = sqlx::SqlitePool::connect(&legacy_url).await?;
    let sentinel: String = sqlx::query_scalar("SELECT value FROM legacy_m3_sentinel")
        .fetch_one(&inspection)
        .await?;
    assert_eq!(sentinel, "preserved");
    Ok(())
}

#[tokio::test]
async fn observation_survives_restart_and_duplicate_is_idempotent() -> anyhow::Result<()> {
    let db_url = temp_sqlite_database_url("m3-calibration-restart");
    let calibration_key = key("provider", "model");
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let applied = first
        .observe_valid_sample(request("restart", calibration_key.clone(), 1_250))
        .await?;
    assert_eq!(
        applied.disposition,
        CalibrationObservationDisposition::Applied
    );
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let state = reopened
        .get_calibration_state(&calibration_key, 1)
        .await?
        .expect("persisted state");
    assert_eq!(state.sample_count, 1);
    assert_eq!(state.ewma_ratio_millis, 1_250);
    let duplicate = reopened
        .observe_valid_sample(request("restart", calibration_key, 1_250))
        .await?;
    assert_eq!(
        duplicate.disposition,
        CalibrationObservationDisposition::Duplicate
    );
    assert_eq!(duplicate.state.sample_count, 1);
    Ok(())
}

#[tokio::test]
async fn immediate_transaction_serializes_unique_and_duplicate_concurrency() -> anyhow::Result<()> {
    let db_url = temp_sqlite_database_url("m3-calibration-concurrency");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let calibration_key = key("provider", "model");
    let mut unique = Vec::new();
    for index in 0..64 {
        let store = store.clone();
        let calibration_key = calibration_key.clone();
        unique.push(tokio::spawn(async move {
            store
                .observe_valid_sample(request(
                    &format!("unique-{index:02}"),
                    calibration_key,
                    1_250,
                ))
                .await
        }));
    }
    for call in unique {
        let outcome = call.await??;
        assert_eq!(
            outcome.disposition,
            CalibrationObservationDisposition::Applied
        );
    }
    assert_eq!(
        store
            .get_calibration_state(&calibration_key, 1)
            .await?
            .expect("unique state")
            .sample_count,
        64
    );

    let duplicate_key = key("provider", "duplicate-model");
    let mut duplicates = Vec::new();
    for _ in 0..16 {
        let store = store.clone();
        let duplicate_key = duplicate_key.clone();
        duplicates.push(tokio::spawn(async move {
            store
                .observe_valid_sample(request("same-id", duplicate_key, 1_500))
                .await
        }));
    }
    let mut applied_count = 0;
    let mut duplicate_count = 0;
    for call in duplicates {
        match call.await??.disposition {
            CalibrationObservationDisposition::Applied => applied_count += 1,
            CalibrationObservationDisposition::Duplicate => duplicate_count += 1,
        }
    }
    assert_eq!(applied_count, 1);
    assert_eq!(duplicate_count, 15);
    assert_eq!(
        store
            .get_calibration_state(&duplicate_key, 1)
            .await?
            .expect("duplicate state")
            .sample_count,
        1
    );
    assert_eq!(
        store
            .get_calibration_state(&calibration_key, 1)
            .await?
            .expect("isolated unique state")
            .sample_count,
        64
    );
    Ok(())
}

#[tokio::test]
async fn conflicting_or_corrupt_duplicates_are_typed_and_change_no_rows() -> anyhow::Result<()> {
    let db_url = temp_sqlite_database_url("m3-calibration-duplicates");
    let calibration_key = key("provider", "model");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .observe_valid_sample(request("identity", calibration_key.clone(), 1_250))
        .await?;

    let conflict = store
        .observe_valid_sample(request("identity", calibration_key.clone(), 1_500))
        .await
        .expect_err("same identity with different content must conflict");
    assert_eq!(
        conflict.downcast_ref::<CalibrationStoreError>(),
        Some(&CalibrationStoreError::ObservationIdentityConflict)
    );
    assert_eq!(
        store
            .get_calibration_state(&calibration_key, 1)
            .await?
            .expect("unchanged state")
            .sample_count,
        1
    );

    let inspection = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query(
        "DELETE FROM calibration_states
         WHERE provider_id = ?1 AND model_id = ?2 AND estimator_revision = 1 AND policy_revision = 1",
    )
    .bind(&calibration_key.provider_id)
    .bind(&calibration_key.model_id)
    .execute(&inspection)
    .await?;
    let missing = store
        .observe_valid_sample(request("identity", calibration_key, 1_250))
        .await
        .expect_err("duplicate without state must be typed corruption");
    assert_eq!(
        missing.downcast_ref::<CalibrationStoreError>(),
        Some(&CalibrationStoreError::DuplicateStateMissing)
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM calibration_observations WHERE observation_id = 'identity'",
    )
    .fetch_one(&inspection)
    .await?;
    assert_eq!(count, 1);
    Ok(())
}

#[tokio::test]
async fn malformed_state_rolls_back_new_observation_and_does_not_cold_start() -> anyhow::Result<()>
{
    let db_url = temp_sqlite_database_url("m3-calibration-malformed");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let calibration_key = key("provider", "malformed-model");
    let inspection = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query(
        "INSERT INTO calibration_states (
           provider_id, model_id, estimator_revision, policy_revision, sample_count,
           ewma_ratio_millis, last_observed_ratio_millis, updated_at
         ) VALUES (?1, ?2, 1, 1, -1, 1250, 1250, '1970-01-01T00:00:00Z')",
    )
    .bind(&calibration_key.provider_id)
    .bind(&calibration_key.model_id)
    .execute(&inspection)
    .await?;

    let error = store
        .observe_valid_sample(request("rollback", calibration_key, 1_250))
        .await
        .expect_err("malformed state must fail closed");
    assert_eq!(
        error.downcast_ref::<CalibrationStoreError>(),
        Some(&CalibrationStoreError::MalformedState)
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM calibration_observations WHERE observation_id = 'rollback'",
    )
    .fetch_one(&inspection)
    .await?;
    assert_eq!(count, 0);
    Ok(())
}

async fn assert_calibration_schema(database_url: &str) -> anyhow::Result<()> {
    let pool = sqlx::SqlitePool::connect(database_url).await?;
    let tables = sqlx::query_scalar::<_, String>(
        "SELECT name FROM sqlite_master
         WHERE type = 'table' AND name LIKE 'calibration_%' ORDER BY name",
    )
    .fetch_all(&pool)
    .await?;
    assert_eq!(
        tables,
        vec![
            "calibration_observations".to_owned(),
            "calibration_states".to_owned()
        ]
    );
    let state_columns = sqlx::query_scalar::<_, String>(
        "SELECT name FROM pragma_table_info('calibration_states') ORDER BY cid",
    )
    .fetch_all(&pool)
    .await?;
    assert_eq!(
        state_columns,
        vec![
            "provider_id",
            "model_id",
            "estimator_revision",
            "policy_revision",
            "sample_count",
            "ewma_ratio_millis",
            "last_observed_ratio_millis",
            "updated_at",
        ]
    );
    Ok(())
}
