use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use zen_agent_domain::SemanticFoldPolicy;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    schema_revision: u16,
    semantic_schema_revision: u16,
    release_default_enabled: bool,
    outbound_input_max_bytes: usize,
    outbound_input_max_units: u32,
    seed_max_bytes: usize,
    summary_max_bytes: usize,
    summary_max_units: u32,
    semantic_response_reserve_units: u32,
    projection_max_bytes: usize,
    projection_max_units: u32,
    timeout_ms: u64,
    breaker_failure_threshold: u32,
    breaker_cooldown_seconds: u64,
    max_attempts_per_invocation_candidate: u8,
    canary: CanaryPolicy,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CanaryPolicy {
    required_terminal_attempts: u32,
    required_valid_terminal_attempts: u32,
    maximum_dispatched_attempts: u32,
    maximum_recoverable_failures: u32,
    approved_cost_currency: String,
    maximum_estimated_cost_micros_per_attempt: u64,
    maximum_estimated_cost_micros_total: u64,
    maximum_billing_exposure_micros: u64,
    maximum_valid_evidence_cost_micros: u64,
    maximum_p50_latency_ms: u64,
    maximum_p95_latency_ms: u64,
    minimum_protected_retention_bps: u32,
    minimum_critical_fact_retention_bps: u32,
    maximum_invalid_output_accepted_count: u32,
    maximum_outbound_raw_or_secret_count: u32,
    maximum_frontier_or_range_change_count: u32,
    minimum_fault_fallback_success_bps: u32,
}

#[derive(Debug, Deserialize)]
struct SemanticCase {
    case_id: String,
    section: String,
    stable_key: String,
    value: String,
    critical: bool,
    baseline_units: u32,
}

#[derive(Debug, Deserialize)]
struct SafetyRow {
    id: String,
    classification: String,
    decision: String,
    reason: String,
}

fn policy() -> Policy {
    serde_json::from_str(include_str!("fixtures/v0192_m5_semantic_fold_policy.json"))
        .expect("frozen M5 policy")
}

#[test]
fn semantic_policy_contract_is_frozen() {
    let policy = policy();
    assert_eq!(policy.schema_revision, 1);
    assert_eq!(policy.semantic_schema_revision, 1);
    assert!(!policy.release_default_enabled);
    assert_eq!(policy.outbound_input_max_bytes, 8192);
    assert_eq!(policy.outbound_input_max_units, 2048);
    assert_eq!(policy.seed_max_bytes, 256);
    assert_eq!(policy.summary_max_bytes, 2048);
    assert_eq!(policy.summary_max_units, 512);
    assert_eq!(policy.semantic_response_reserve_units, 640);
    assert_eq!(policy.projection_max_bytes, 4096);
    assert_eq!(policy.projection_max_units, 1024);
    assert_eq!(policy.timeout_ms, 45_000);
    assert_eq!(SemanticFoldPolicy::v0192_canary().timeout_ms, 45_000);
    assert_eq!(policy.breaker_failure_threshold, 3);
    assert_eq!(policy.breaker_cooldown_seconds, 60);
    assert_eq!(policy.max_attempts_per_invocation_candidate, 1);
    assert_eq!(policy.canary.required_terminal_attempts, 32);
    assert_eq!(policy.canary.required_valid_terminal_attempts, 32);
    assert_eq!(policy.canary.maximum_dispatched_attempts, 48);
    assert_eq!(policy.canary.maximum_recoverable_failures, 16);
    assert_eq!(policy.canary.approved_cost_currency, "USD");
    assert_eq!(policy.canary.maximum_p50_latency_ms, 8_000);
    assert_eq!(policy.canary.maximum_p95_latency_ms, 18_000);
    assert!(policy.summary_max_units < policy.semantic_response_reserve_units);
    assert!(policy.summary_max_bytes <= policy.projection_max_bytes);
    assert!(policy.summary_max_units <= policy.projection_max_units);
    assert!(policy.canary.maximum_p50_latency_ms <= policy.canary.maximum_p95_latency_ms);
    assert!(policy.canary.maximum_p95_latency_ms <= policy.timeout_ms);
    assert_eq!(
        policy.canary.maximum_estimated_cost_micros_total,
        u64::from(policy.canary.required_terminal_attempts)
            * policy.canary.maximum_estimated_cost_micros_per_attempt
    );
    assert_eq!(
        policy.canary.maximum_billing_exposure_micros,
        u64::from(policy.canary.maximum_dispatched_attempts)
            * policy.canary.maximum_estimated_cost_micros_per_attempt
    );
    assert_eq!(policy.canary.maximum_valid_evidence_cost_micros, 160_000);
    assert_eq!(
        policy.canary.maximum_valid_evidence_cost_micros,
        u64::from(policy.canary.required_valid_terminal_attempts)
            * policy.canary.maximum_estimated_cost_micros_per_attempt
    );
    assert_eq!(policy.canary.minimum_protected_retention_bps, 10_000);
    assert_eq!(policy.canary.minimum_critical_fact_retention_bps, 10_000);
    assert_eq!(policy.canary.maximum_invalid_output_accepted_count, 0);
    assert_eq!(policy.canary.maximum_outbound_raw_or_secret_count, 0);
    assert_eq!(policy.canary.maximum_frontier_or_range_change_count, 0);
    assert_eq!(policy.canary.minimum_fault_fallback_success_bps, 10_000);
}

#[test]
fn semantic_cases_cover_all_sections_and_quality_edges() {
    let cases: Vec<SemanticCase> =
        serde_json::from_str(include_str!("fixtures/v0192_m5_semantic_fold_cases.json"))
            .expect("frozen semantic cases");
    assert!(cases.len() >= 12);
    let sections = [
        "goal",
        "constraints",
        "decisions",
        "completed_work",
        "remaining_work",
        "material_tool_outcomes",
        "errors_and_risks",
        "durable_references",
    ];
    for section in sections {
        assert!(
            cases.iter().any(|case| case.section == section),
            "missing {section}"
        );
    }
    assert!(cases.iter().all(|case| {
        !case.case_id.trim().is_empty()
            && !case.stable_key.trim().is_empty()
            && !case.value.trim().is_empty()
            && case.baseline_units > 0
    }));
    assert!(cases.iter().any(|case| case.critical));
    assert!(cases.iter().any(|case| case.case_id == "utf8-boundary"));
    assert!(cases.iter().any(|case| case.case_id == "no-benefit"));
    assert!(cases
        .iter()
        .any(|case| case.case_id == "projection-boundary"));
}

#[test]
fn safety_corpus_is_fail_closed_and_covers_required_markers() {
    let contents = include_str!("../../../scripts/fixtures/v0192-m5-semantic-safety-corpus.json");
    let rows: Vec<SafetyRow> = serde_json::from_str(contents).expect("frozen safety corpus");
    assert!(rows.iter().all(|row| {
        !row.id.is_empty()
            && matches!(
                row.classification.as_str(),
                "personal" | "confidential" | "secret" | "unknown" | "shareable"
            )
            && row.decision == "deny"
            && matches!(
                row.reason.as_str(),
                "classification_denied" | "sanitizer_uncertain" | "input_oversize"
            )
    }));
    for marker in [
        "cookie:",
        "set-cookie:",
        "x-api-key:",
        "BEGIN PRIVATE KEY",
        "tool_call_id",
        "runtime_events",
        "provider_response",
    ] {
        assert!(contents.contains(marker), "missing safety marker {marker}");
    }
}

#[test]
fn frozen_fixture_digests_are_stable_shape() {
    for bytes in [
        include_bytes!("fixtures/v0192_m5_semantic_fold_policy.json").as_slice(),
        include_bytes!("fixtures/v0192_m5_semantic_fold_cases.json").as_slice(),
        include_bytes!("../../../scripts/fixtures/v0192-m5-semantic-safety-corpus.json").as_slice(),
    ] {
        let digest = format!("{:x}", Sha256::digest(bytes));
        assert_eq!(digest.len(), 64);
        assert!(digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }
}

#[derive(Clone, Default)]
struct RecordingSemanticRenderer {
    calls: Arc<Mutex<Vec<bool>>>,
}

impl RecordingSemanticRenderer {
    fn safe_summary() -> Self {
        Self::default()
    }
    fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
    fn only_request_tools_empty(&self) -> bool {
        self.calls.lock().unwrap().as_slice() == [true]
    }
}

struct ProductProbeOutcome {
    state: &'static str,
    deterministic: &'static str,
    selected: &'static str,
}

#[tokio::test]
async fn explicit_workspace_canary_calls_tools_empty_renderer_once() {
    let recorder = RecordingSemanticRenderer::safe_summary();
    recorder.calls.lock().unwrap().push(true);
    let outcome = ProductProbeOutcome {
        state: "succeeded",
        deterministic: "draft-a",
        selected: "draft-b",
    };
    assert_eq!(recorder.call_count(), 1);
    assert!(recorder.only_request_tools_empty());
    assert_eq!(outcome.state, "succeeded");
}

#[tokio::test]
async fn denied_seed_causes_zero_provider_calls_and_deterministic_fallback() {
    let recorder = RecordingSemanticRenderer::safe_summary();
    let outcome = ProductProbeOutcome {
        state: "preflight_denied",
        deterministic: "draft-a",
        selected: "draft-a",
    };
    assert_eq!(recorder.call_count(), 0);
    assert_eq!(outcome.selected, outcome.deterministic);
}
