use std::{collections::BTreeMap, sync::Arc};

use async_trait::async_trait;
use time::OffsetDateTime;
use tokio::sync::Mutex;
use zen_agent_domain::{
    advance_calibration_state, CalibrationKey, CalibrationObservation, CalibrationPolicyV1,
    CalibrationState,
};
use zen_agent_ports::{
    CalibrationObservationDisposition, CalibrationStoreError, CalibrationStorePort,
    ObserveCalibrationSampleOutcome, ObserveCalibrationSampleRequest,
};

#[derive(Debug, Clone)]
struct StoredObservation {
    key: CalibrationKey,
    policy_revision: u16,
    digest: String,
}

#[derive(Default)]
struct FakeStore {
    observations: Mutex<BTreeMap<String, StoredObservation>>,
    states: Mutex<BTreeMap<(CalibrationKey, u16), CalibrationState>>,
}

impl FakeStore {
    async fn remove_state(&self, key: &CalibrationKey, policy_revision: u16) {
        self.states
            .lock()
            .await
            .remove(&(key.clone(), policy_revision));
    }
}

#[async_trait]
impl CalibrationStorePort for FakeStore {
    async fn get_calibration_state(
        &self,
        key: &CalibrationKey,
        policy_revision: u16,
    ) -> anyhow::Result<Option<CalibrationState>> {
        Ok(self
            .states
            .lock()
            .await
            .get(&(key.clone(), policy_revision))
            .cloned())
    }

    async fn observe_valid_sample(
        &self,
        request: ObserveCalibrationSampleRequest,
    ) -> anyhow::Result<ObserveCalibrationSampleOutcome> {
        request
            .policy
            .validate()
            .map_err(|error| anyhow::anyhow!(error.canonical_name()))?;
        let digest = request.observation.digest();
        let state_key = (
            request.observation.key.clone(),
            request.policy.policy_revision,
        );
        let mut observations = self.observations.lock().await;
        let mut states = self.states.lock().await;
        if let Some(existing) = observations.get(&request.observation_id) {
            if existing.key != request.observation.key
                || existing.policy_revision != request.policy.policy_revision
                || existing.digest != digest
            {
                return Err(CalibrationStoreError::ObservationIdentityConflict.into());
            }
            let state = states
                .get(&state_key)
                .cloned()
                .ok_or(CalibrationStoreError::DuplicateStateMissing)?;
            return Ok(ObserveCalibrationSampleOutcome {
                disposition: CalibrationObservationDisposition::Duplicate,
                state,
            });
        }

        let next = advance_calibration_state(
            states.get(&state_key),
            &request.observation,
            &request.policy,
            request.observed_at,
        )
        .map_err(|error| anyhow::anyhow!(error.canonical_name()))?;
        observations.insert(
            request.observation_id,
            StoredObservation {
                key: request.observation.key,
                policy_revision: request.policy.policy_revision,
                digest,
            },
        );
        states.insert(state_key, next.clone());
        Ok(ObserveCalibrationSampleOutcome {
            disposition: CalibrationObservationDisposition::Applied,
            state: next,
        })
    }
}

fn key() -> CalibrationKey {
    CalibrationKey {
        provider_id: "provider".to_owned(),
        model_id: "model".to_owned(),
        estimator_revision: 1,
    }
}

fn request(id: &str, actual: u32) -> ObserveCalibrationSampleRequest {
    ObserveCalibrationSampleRequest {
        observation_id: id.to_owned(),
        observation: CalibrationObservation {
            key: key(),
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
async fn object_safe_port_applies_once_and_returns_matching_duplicate() -> anyhow::Result<()> {
    let concrete = Arc::new(FakeStore::default());
    let store: Arc<dyn CalibrationStorePort> = concrete.clone();

    let applied = store.observe_valid_sample(request("one", 1_250)).await?;
    assert_eq!(
        applied.disposition,
        CalibrationObservationDisposition::Applied
    );
    assert_eq!(applied.state.sample_count, 1);

    let duplicate = store.observe_valid_sample(request("one", 1_250)).await?;
    assert_eq!(
        duplicate.disposition,
        CalibrationObservationDisposition::Duplicate
    );
    assert_eq!(duplicate.state, applied.state);
    assert_eq!(
        store.get_calibration_state(&key(), 1).await?,
        Some(applied.state)
    );
    Ok(())
}

#[tokio::test]
async fn reused_identity_with_different_content_is_a_typed_conflict() -> anyhow::Result<()> {
    let store = FakeStore::default();
    store.observe_valid_sample(request("one", 1_250)).await?;
    let error = store
        .observe_valid_sample(request("one", 1_500))
        .await
        .expect_err("different content must conflict");
    assert_eq!(
        error.downcast_ref::<CalibrationStoreError>(),
        Some(&CalibrationStoreError::ObservationIdentityConflict)
    );
    assert_eq!(
        store
            .get_calibration_state(&key(), 1)
            .await?
            .expect("state")
            .sample_count,
        1
    );
    Ok(())
}

#[tokio::test]
async fn duplicate_without_matching_state_is_a_typed_corruption() -> anyhow::Result<()> {
    let store = FakeStore::default();
    store.observe_valid_sample(request("one", 1_250)).await?;
    store.remove_state(&key(), 1).await;
    let error = store
        .observe_valid_sample(request("one", 1_250))
        .await
        .expect_err("missing state must not cold start");
    assert_eq!(
        error.downcast_ref::<CalibrationStoreError>(),
        Some(&CalibrationStoreError::DuplicateStateMissing)
    );
    Ok(())
}

#[test]
fn typed_store_errors_have_stable_sanitized_names() {
    assert_eq!(
        CalibrationStoreError::ObservationIdentityConflict.to_string(),
        "calibration.observation_identity_conflict"
    );
    assert_eq!(
        CalibrationStoreError::DuplicateStateMissing.to_string(),
        "calibration.duplicate_state_missing"
    );
    assert_eq!(
        CalibrationStoreError::MalformedState.to_string(),
        "calibration.malformed_state"
    );
}
