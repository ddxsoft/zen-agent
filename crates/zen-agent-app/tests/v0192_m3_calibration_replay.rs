use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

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
    samples: Vec<ReplaySample>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ratio {
    numerator: u32,
    denominator: u32,
}

impl Ratio {
    fn new(numerator: u32, denominator: u32) -> Self {
        let divisor = gcd(numerator, denominator);
        Self {
            numerator: numerator / divisor,
            denominator: denominator / divisor,
        }
    }
}

fn gcd(mut left: u32, mut right: u32) -> u32 {
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left.max(1)
}

fn signed_error(estimate: i32, actual: i32) -> i32 {
    estimate - actual
}

fn absolute_error(estimate: u32, actual: u32) -> u32 {
    estimate.abs_diff(actual)
}

fn relative_error(estimate: u32, actual: u32) -> Ratio {
    Ratio::new(estimate.abs_diff(actual), actual)
}

fn underestimation_ratio(estimate: u32, actual: u32) -> Ratio {
    Ratio::new(actual.saturating_sub(estimate), actual)
}

#[test]
fn metric_formula_matches_hand_computed_examples() {
    assert_eq!(signed_error(120, 100), 20);
    assert_eq!(absolute_error(80, 100), 20);
    assert_eq!(relative_error(80, 100), Ratio::new(1, 5));
    assert_eq!(underestimation_ratio(80, 100), Ratio::new(1, 5));
}
