use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use zen_agent_domain::{
    absolute_error, advance_calibration_state, relative_error, resolve_calibrated_input_units,
    signed_error, underestimation_ratio, validate_calibration_record, CalibrationKey,
    CalibrationPolicyV1, CalibrationRatio, CalibrationState, ProviderUsageCalibrationRecord,
};

const PROMOTION_MANIFEST: &str = include_str!("fixtures/v0192_m3_calibration_promotion_keys.json");
const REPLAY_CORPUS: &str = include_str!("fixtures/v0192_m3_calibration_replay.json");

#[derive(Debug, Clone, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
struct PromotionKey {
    provider_id: String,
    model_id: String,
    estimator_revision: u16,
}

#[derive(Debug, Deserialize)]
struct PromotionManifest {
    schema_revision: u16,
    source_profile_sha256: String,
    keys: Vec<PromotionKey>,
}

#[derive(Debug, Deserialize)]
struct CandidatePolicy {
    id: String,
    floor: u64,
    new_weight_num: u32,
    weight_den: u32,
    sample_min: u32,
    sample_max: u32,
    effective_min: u32,
    effective_max: u32,
}

#[derive(Debug, Deserialize)]
struct ReplaySample {
    invocation_id: String,
    estimated_input_units: u32,
    actual_input_tokens: u32,
}

#[derive(Debug, Deserialize)]
struct ReplayKey {
    provider_id: String,
    model_id: String,
    estimator_revision: u16,
    promotion: bool,
    training_sample_count: usize,
    evaluation_sample_count: usize,
    expected_raw_metrics: ExpectedMetrics,
    samples: Vec<ReplaySample>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
struct ExpectedMetrics {
    p50_absolute_error_units: u32,
    p95_absolute_error_units: u32,
    p50_relative_error_bps: u32,
    p95_relative_error_bps: u32,
    p99_underestimation_ratio_bps: u32,
}

#[derive(Debug, Deserialize)]
struct IsolationControl {
    class: String,
    expected: String,
}

#[derive(Debug, Deserialize)]
struct ReplayCorpus {
    schema_revision: u16,
    corpus_revision: String,
    policy_revision: u16,
    approved_p99_underestimation_ratio_bps: u16,
    minimum_valid_samples_per_key: usize,
    promotion_key_manifest_digest: String,
    candidate_policies: Vec<CandidatePolicy>,
    keys: Vec<ReplayKey>,
    isolation_controls: Vec<IsolationControl>,
}

fn canonical_json(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => serde_json::to_string(value).expect("serialize string"),
        Value::Array(values) => format!(
            "[{}]",
            values
                .iter()
                .map(canonical_json)
                .collect::<Vec<_>>()
                .join(",")
        ),
        Value::Object(values) => {
            let sorted = values.iter().collect::<BTreeMap<_, _>>();
            format!(
                "{{{}}}",
                sorted
                    .into_iter()
                    .map(|(key, value)| format!(
                        "{}:{}",
                        serde_json::to_string(key).expect("serialize key"),
                        canonical_json(value)
                    ))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl CandidatePolicy {
    fn domain_policy(&self, policy_revision: u16) -> CalibrationPolicyV1 {
        CalibrationPolicyV1 {
            policy_revision,
            active_sample_floor: self.floor,
            new_sample_weight_num: self.new_weight_num,
            weight_den: self.weight_den,
            observed_ratio_min_millis: self.sample_min,
            observed_ratio_max_millis: self.sample_max,
            effective_ratio_min_millis: self.effective_min,
            effective_ratio_max_millis: self.effective_max,
        }
    }
}

#[test]
fn manifest_contract_freezes_non_secret_unique_promotion_keys() {
    let manifest: PromotionManifest = serde_json::from_str(PROMOTION_MANIFEST).expect("manifest");
    let corpus: ReplayCorpus = serde_json::from_str(REPLAY_CORPUS).expect("corpus");
    let manifest_value: Value = serde_json::from_str(PROMOTION_MANIFEST).expect("manifest value");

    assert_eq!(manifest.schema_revision, 1);
    assert_eq!(corpus.schema_revision, 1);
    assert_eq!(corpus.corpus_revision, "v0192-m3-calibration-corpus-v1");
    assert_eq!(corpus.policy_revision, 1);
    assert_eq!(corpus.approved_p99_underestimation_ratio_bps, 0);
    assert_eq!(corpus.minimum_valid_samples_per_key, 100);
    assert_eq!(manifest.source_profile_sha256.len(), 64);
    assert!(manifest
        .source_profile_sha256
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
    assert!(!manifest.keys.is_empty());
    assert_eq!(
        manifest.keys.iter().collect::<BTreeSet<_>>().len(),
        manifest.keys.len()
    );
    assert!(manifest.keys.iter().all(|key| {
        !key.provider_id.trim().is_empty()
            && key.provider_id != "stub"
            && !key.model_id.trim().is_empty()
            && key.estimator_revision == 1
    }));

    let promotion_keys = corpus
        .keys
        .iter()
        .filter(|key| key.promotion)
        .map(|key| PromotionKey {
            provider_id: key.provider_id.clone(),
            model_id: key.model_id.clone(),
            estimator_revision: key.estimator_revision,
        })
        .collect::<BTreeSet<_>>();
    assert_eq!(
        promotion_keys,
        manifest.keys.iter().cloned().collect::<BTreeSet<_>>()
    );
    assert_eq!(
        corpus.promotion_key_manifest_digest,
        sha256_hex(canonical_json(&manifest_value).as_bytes())
    );

    let forbidden = ["api_key", "credential", "prompt", "payload", "response"];
    let manifest_lower = PROMOTION_MANIFEST.to_ascii_lowercase();
    let corpus_lower = REPLAY_CORPUS.to_ascii_lowercase();
    for token in forbidden {
        assert!(!manifest_lower.contains(token), "manifest leaked {token}");
        assert!(!corpus_lower.contains(token), "corpus leaked {token}");
    }
}

#[test]
fn manifest_contract_requires_explicit_stable_samples_and_controls() {
    let corpus: ReplayCorpus = serde_json::from_str(REPLAY_CORPUS).expect("corpus");
    assert_eq!(corpus.candidate_policies.len(), 4);
    assert_eq!(
        corpus
            .candidate_policies
            .iter()
            .map(|candidate| candidate.id.as_str())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "fast-16-1of4",
            "provisional-32-1of8",
            "slow-64-1of16",
            "tight-32-1of8",
        ])
    );
    assert!(corpus.candidate_policies.iter().all(|candidate| {
        candidate.floor > 0
            && candidate.new_weight_num > 0
            && candidate.new_weight_num < candidate.weight_den
            && candidate.sample_min <= candidate.sample_max
            && candidate.effective_min >= 1_000
            && candidate.effective_min <= candidate.effective_max
    }));

    for key in corpus.keys.iter().filter(|key| key.promotion) {
        assert!(key.samples.len() >= corpus.minimum_valid_samples_per_key);
        let ids = key
            .samples
            .iter()
            .map(|sample| sample.invocation_id.as_str())
            .collect::<BTreeSet<_>>();
        assert_eq!(ids.len(), key.samples.len());
        assert!(key
            .samples
            .iter()
            .all(|sample| { sample.estimated_input_units > 0 && sample.actual_input_tokens > 0 }));
    }

    let classes = corpus
        .isolation_controls
        .iter()
        .map(|control| (control.class.as_str(), control.expected.as_str()))
        .collect::<BTreeSet<_>>();
    for class in [
        "provider_mismatch",
        "model_mismatch",
        "estimator_revision_change",
        "zero_estimate",
        "zero_actual",
        "missing_usage",
        "arithmetic_overflow",
        "outlier",
        "under_floor",
    ] {
        assert!(classes.iter().any(|(actual, _)| *actual == class));
    }
}

#[test]
fn metric_formula_matches_hand_computed_examples() {
    assert_eq!(signed_error(120, 100), 20);
    assert_eq!(absolute_error(80, 100), 20);
    assert_eq!(relative_error(80, 100), CalibrationRatio::new(1, 5));
    assert_eq!(underestimation_ratio(80, 100), CalibrationRatio::new(1, 5));
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CandidateResult {
    id: String,
    metrics: ExpectedMetrics,
    state_ratio_millis: u32,
}

fn percentile(sorted: &mut [u32], percentile: usize) -> u32 {
    sorted.sort_unstable();
    let rank = (sorted.len() * percentile).div_ceil(100).max(1);
    sorted[rank - 1]
}

fn metrics(estimates: impl Iterator<Item = (u32, u32)>) -> ExpectedMetrics {
    let pairs = estimates.collect::<Vec<_>>();
    let mut absolute = pairs
        .iter()
        .map(|(estimate, actual)| absolute_error(*estimate, *actual))
        .collect::<Vec<_>>();
    let mut relative = pairs
        .iter()
        .map(|(estimate, actual)| relative_error(*estimate, *actual).basis_points_ceil())
        .collect::<Vec<_>>();
    let mut under = pairs
        .iter()
        .map(|(estimate, actual)| underestimation_ratio(*estimate, *actual).basis_points_ceil())
        .collect::<Vec<_>>();
    ExpectedMetrics {
        p50_absolute_error_units: percentile(&mut absolute.clone(), 50),
        p95_absolute_error_units: percentile(&mut absolute, 95),
        p50_relative_error_bps: percentile(&mut relative.clone(), 50),
        p95_relative_error_bps: percentile(&mut relative, 95),
        p99_underestimation_ratio_bps: percentile(&mut under, 99),
    }
}

fn evaluate_candidate(
    corpus: &ReplayCorpus,
    candidate: &CandidatePolicy,
    key: &ReplayKey,
) -> CandidateResult {
    assert_eq!(
        key.training_sample_count + key.evaluation_sample_count,
        key.samples.len()
    );
    let policy = candidate.domain_policy(corpus.policy_revision);
    policy.validate().expect("candidate policy");
    let calibration_key = CalibrationKey {
        provider_id: key.provider_id.clone(),
        model_id: key.model_id.clone(),
        estimator_revision: key.estimator_revision,
    };
    let mut state: Option<CalibrationState> = None;
    for sample in key.samples.iter().take(key.training_sample_count) {
        let record = ProviderUsageCalibrationRecord {
            provider_id: calibration_key.provider_id.clone(),
            model_id: calibration_key.model_id.clone(),
            estimator_revision: calibration_key.estimator_revision,
            invocation_id: sample.invocation_id.clone(),
            estimated_input_units: sample.estimated_input_units,
            actual_input_tokens: sample.actual_input_tokens,
            observed_ratio_millis: 0,
        };
        let observation = validate_calibration_record(&record, &policy).expect("valid replay row");
        state = Some(
            advance_calibration_state(
                state.as_ref(),
                &observation,
                &policy,
                OffsetDateTime::UNIX_EPOCH,
            )
            .expect("advance replay state"),
        );
    }
    let state = state.expect("training state");
    let metrics = metrics(
        key.samples
            .iter()
            .skip(key.training_sample_count)
            .map(|sample| {
                let decision = resolve_calibrated_input_units(
                    sample.estimated_input_units,
                    Some(&state),
                    &policy,
                );
                (decision.effective_input_units, sample.actual_input_tokens)
            }),
    );
    CandidateResult {
        id: candidate.id.clone(),
        metrics,
        state_ratio_millis: state.ewma_ratio_millis,
    }
}

fn result_digest(results: &[CandidateResult], selected: &str) -> String {
    let mut ordered = results.to_vec();
    ordered.sort_by(|left, right| left.id.cmp(&right.id));
    let body = ordered
        .iter()
        .map(|result| {
            format!(
                "{}:{}:{}:{}:{}:{}:{}",
                result.id,
                result.state_ratio_millis,
                result.metrics.p50_absolute_error_units,
                result.metrics.p95_absolute_error_units,
                result.metrics.p50_relative_error_bps,
                result.metrics.p95_relative_error_bps,
                result.metrics.p99_underestimation_ratio_bps
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    sha256_hex(format!("v0192-m3-calibration-result-v1\n{selected}\n{body}").as_bytes())
}

#[test]
fn offline_policy_selection_is_deterministic_and_freezes_provisional_candidate() {
    let corpus: ReplayCorpus = serde_json::from_str(REPLAY_CORPUS).expect("corpus");
    let corpus_value: Value = serde_json::from_str(REPLAY_CORPUS).expect("corpus value");
    let promotion_keys = corpus
        .keys
        .iter()
        .filter(|key| key.promotion)
        .collect::<Vec<_>>();
    assert!(!promotion_keys.is_empty());
    assert!(promotion_keys.iter().all(|key| {
        key.samples.len() >= corpus.minimum_valid_samples_per_key && key.evaluation_sample_count > 0
    }));
    assert_eq!(
        corpus
            .isolation_controls
            .iter()
            .filter(|control| control.expected == "accepted")
            .count(),
        0,
        "invalid controls must never be accepted"
    );

    let key = promotion_keys[0];
    let raw = metrics(
        key.samples
            .iter()
            .skip(key.training_sample_count)
            .map(|sample| (sample.estimated_input_units, sample.actual_input_tokens)),
    );
    assert_eq!(raw, key.expected_raw_metrics);

    let results = corpus
        .candidate_policies
        .iter()
        .map(|candidate| evaluate_candidate(&corpus, candidate, key))
        .collect::<Vec<_>>();
    let mut eligible = results
        .iter()
        .filter(|result| {
            result.metrics.p50_absolute_error_units <= raw.p50_absolute_error_units
                && result.metrics.p95_absolute_error_units <= raw.p95_absolute_error_units
                && result.metrics.p50_relative_error_bps <= raw.p50_relative_error_bps
                && result.metrics.p95_relative_error_bps < raw.p95_relative_error_bps
                && result.metrics.p99_underestimation_ratio_bps
                    <= u32::from(corpus.approved_p99_underestimation_ratio_bps)
        })
        .collect::<Vec<_>>();
    eligible.sort_by_key(|result| {
        (
            result.metrics.p95_relative_error_bps,
            result.metrics.p95_absolute_error_units,
            result.metrics.p99_underestimation_ratio_bps,
            result.id.as_str(),
        )
    });
    let selected = eligible.first().expect("eligible policy");
    assert_eq!(selected.id, "provisional-32-1of8");
    assert_eq!(
        corpus
            .candidate_policies
            .iter()
            .find(|candidate| candidate.id == selected.id)
            .expect("selected candidate")
            .domain_policy(corpus.policy_revision),
        CalibrationPolicyV1::v0192_m3_selected()
    );

    let digest = result_digest(&results, &selected.id);
    let mut reversed = results.clone();
    reversed.reverse();
    assert_eq!(digest, result_digest(&reversed, &selected.id));

    println!(
        "corpus_digest={}",
        sha256_hex(canonical_json(&corpus_value).as_bytes())
    );
    println!(
        "policy_digest={}",
        CalibrationPolicyV1::v0192_m3_selected().digest()
    );
    println!("result_digest={digest}");
    for result in results {
        println!(
            "candidate={} state_ratio={} p95_abs={} p95_rel_bps={} p99_under_bps={}",
            result.id,
            result.state_ratio_millis,
            result.metrics.p95_absolute_error_units,
            result.metrics.p95_relative_error_bps,
            result.metrics.p99_underestimation_ratio_bps
        );
    }
}
