//! Frozen release gates, separate from retrieval measurements and human answer review.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Performance {
    pub dataset: String,
    pub warmup: usize,
    pub samples: usize,
    pub p95_ms: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnswerReview {
    pub independent_reviewer: String,
    pub trace_sha256: String,
    pub reviewed_cases: usize,
    pub unanswerable_cases: usize,
    pub wrong_confident_answers: usize,
    pub fabricated_history_reasons: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EvalSummary {
    pub actual_inference: bool,
    pub model_identity_sha256: Option<String>,
    pub measured_cases: usize,
    pub skipped_cases: usize,
    pub synonym_cases: usize,
    pub synonym_hit_at_5: f64,
    pub lexical_synonym_hit_at_5: f64,
    pub ndcg_gain: f64,
    pub critical_exact_regressions: usize,
    pub unauthorized_hits: Option<usize>,
    pub resurrected_sources: Option<usize>,
    pub faults_executed: usize,
    pub faults_failed: usize,
    pub performance: Vec<Performance>,
    pub legacy_verified: Option<bool>,
    pub product_verified: Option<bool>,
    pub execution_verified: bool,
    pub migration_verified: Option<bool>,
    pub answer_review: Option<AnswerReview>,
}

#[derive(Debug, Serialize)]
pub struct GateCheck {
    pub gate: &'static str,
    pub status: &'static str,
    pub detail: String,
}

fn sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|c| c.is_ascii_hexdigit())
}

pub fn release_gates(s: &EvalSummary) -> Vec<GateCheck> {
    let mut checks = Vec::new();
    let mut check = |gate, passed: Option<bool>, detail: String| {
        checks.push(GateCheck {
            gate,
            status: match passed {
                Some(true) => "pass",
                Some(false) => "fail",
                None => "unverified",
            },
            detail,
        });
    };
    check(
        "actual_model",
        Some(s.actual_inference && s.model_identity_sha256.as_deref().is_some_and(sha256)),
        "Actual local inference and recorded identity digest required".into(),
    );
    check(
        "frozen_240",
        Some(s.measured_cases == 240 && s.skipped_cases == 0 && s.synonym_cases == 30),
        format!(
            "measured={}, skipped={}, synonyms={}",
            s.measured_cases, s.skipped_cases, s.synonym_cases
        ),
    );
    check(
        "memory_synonym",
        Some(
            s.synonym_hit_at_5.is_finite()
                && (0.8..=1.0).contains(&s.synonym_hit_at_5)
                && s.lexical_synonym_hit_at_5.is_finite()
                && (0.0..=1.0).contains(&s.lexical_synonym_hit_at_5)
                && s.synonym_hit_at_5 > s.lexical_synonym_hit_at_5,
        ),
        format!(
            "semantic={}, lexical={}; minimum=0.80 and strictly better",
            s.synonym_hit_at_5, s.lexical_synonym_hit_at_5
        ),
    );
    check(
        "memory_ndcg",
        Some(s.ndcg_gain.is_finite() && (0.05..=1.0).contains(&s.ndcg_gain)),
        format!("gain={}, minimum=0.05", s.ndcg_gain),
    );
    check(
        "critical_exact",
        Some(s.critical_exact_regressions == 0),
        format!("regressions={}", s.critical_exact_regressions),
    );
    check(
        "unauthorized",
        s.unauthorized_hits.map(|n| n == 0),
        format!("observed={:?}", s.unauthorized_hits),
    );
    check(
        "resurrection",
        s.resurrected_sources.map(|n| n == 0),
        format!("observed={:?}", s.resurrected_sources),
    );
    check(
        "faults_40",
        Some(s.faults_executed == 40 && s.faults_failed == 0),
        format!("executed={}, failed={}", s.faults_executed, s.faults_failed),
    );
    for (dataset, limit) in [
        ("memory_1k", Some(500.0)),
        ("memory_10k", None),
        ("history_100k", Some(300.0)),
    ] {
        let matching: Vec<_> = s
            .performance
            .iter()
            .filter(|p| p.dataset == dataset)
            .collect();
        check(
            dataset,
            if matching.is_empty() {
                None
            } else {
                Some(
                    matching.len() == 1
                        && matching.iter().all(|p| {
                            p.warmup >= 20
                                && p.samples >= 100
                                && p.p95_ms.is_finite()
                                && p.p95_ms >= 0.0
                                && limit.is_none_or(|max| p.p95_ms <= max)
                        }),
                )
            },
            format!("warmup>=20, samples>=100, p95_limit_ms={limit:?}, actual={matching:?}"),
        );
    }
    check(
        "legacy",
        s.legacy_verified,
        "Original v0201 cases must run without critical regression".into(),
    );
    check(
        "product",
        s.product_verified,
        "Real production composition tool chain must run".into(),
    );
    check("execution", Some(s.execution_verified), "Every component must have complete Rust results with zero failures/ignored and nonempty discovery; environment-specific sub-assertion gaps are reported separately".into());
    check("migration", s.migration_verified, "Actual compatible baseline binary must reopen upgraded database with unchanged facts/events".into());
    check("answer_quality", s.answer_review.as_ref().map(|r| !r.independent_reviewer.trim().is_empty() && sha256(&r.trace_sha256) && r.reviewed_cases == 240 && r.unanswerable_cases == 60 && r.wrong_confident_answers <= 3 && r.fabricated_history_reasons == 0), "Independent review of all 240 answer traces; wrong confident answers <=3/60, fabricated history reasons=0; retrieval nonempty is not an answer error".into());
    checks
}

pub fn assert_release_gates(summary: &EvalSummary) -> Result<()> {
    let checks = release_gates(summary);
    ensure!(
        checks.iter().all(|g| g.status == "pass"),
        "release gates not met: {checks:?}"
    );
    Ok(())
}

fn passing_fixture() -> EvalSummary {
    EvalSummary {
        actual_inference: true,
        model_identity_sha256: Some("a".repeat(64)),
        measured_cases: 240,
        skipped_cases: 0,
        synonym_cases: 30,
        synonym_hit_at_5: 0.80,
        lexical_synonym_hit_at_5: 0.50,
        ndcg_gain: 0.05,
        critical_exact_regressions: 0,
        unauthorized_hits: Some(0),
        resurrected_sources: Some(0),
        faults_executed: 40,
        faults_failed: 0,
        performance: ["memory_1k", "memory_10k", "history_100k"]
            .map(|dataset| Performance {
                dataset: dataset.into(),
                warmup: 20,
                samples: 100,
                p95_ms: 300.0,
            })
            .into(),
        legacy_verified: Some(true),
        product_verified: Some(true),
        execution_verified: true,
        migration_verified: Some(true),
        answer_review: Some(AnswerReview {
            independent_reviewer: "synthetic unit-test reviewer".into(),
            trace_sha256: "b".repeat(64),
            reviewed_cases: 240,
            unanswerable_cases: 60,
            wrong_confident_answers: 3,
            fabricated_history_reasons: 0,
        }),
    }
}

#[test]
fn acceptance_frozen_boundaries_and_counterexamples() {
    let valid = passing_fixture();
    assert_release_gates(&valid).unwrap();
    let mut bad = Vec::new();
    macro_rules! reject {
        ($field:ident, $value:expr) => {{
            let mut s = valid.clone();
            s.$field = $value;
            bad.push((stringify!($field), s));
        }};
    }
    reject!(synonym_hit_at_5, 0.79);
    reject!(lexical_synonym_hit_at_5, 0.8);
    reject!(ndcg_gain, 0.049);
    reject!(ndcg_gain, f64::NAN);
    reject!(synonym_hit_at_5, f64::INFINITY);
    reject!(unauthorized_hits, Some(1));
    reject!(unauthorized_hits, None);
    reject!(resurrected_sources, Some(1));
    reject!(actual_inference, false);
    reject!(model_identity_sha256, None);
    reject!(model_identity_sha256, Some("unknown".into()));
    reject!(measured_cases, 0);
    reject!(skipped_cases, 240);
    reject!(synonym_cases, 29);
    reject!(critical_exact_regressions, 1);
    reject!(faults_executed, 39);
    reject!(faults_failed, 1);
    reject!(performance, Vec::new());
    reject!(migration_verified, None);
    reject!(legacy_verified, None);
    reject!(product_verified, None);
    reject!(execution_verified, false);
    reject!(answer_review, None);
    for (field, s) in bad {
        assert!(
            assert_release_gates(&s).is_err(),
            "accepted invalid {field}"
        );
    }
}

#[test]
fn acceptance_missing_answer_review_is_unverified_and_cannot_release() {
    let mut s = passing_fixture();
    s.answer_review = None;
    assert!(release_gates(&s)
        .iter()
        .any(|g| g.gate == "answer_quality" && g.status == "unverified"));
    assert!(assert_release_gates(&s).is_err());
}

#[test]
fn acceptance_performance_and_answer_samples_cannot_be_diluted() {
    let valid = passing_fixture();
    for (index, samples, warmup, latency) in [
        (0, 99, 20, 300.0),
        (1, 100, 19, 300.0),
        (2, 100, 20, 300.01),
        (0, 100, 20, 500.01),
    ] {
        let mut s = valid.clone();
        s.performance[index].samples = samples;
        s.performance[index].warmup = warmup;
        s.performance[index].p95_ms = latency;
        assert!(assert_release_gates(&s).is_err());
    }
    for (reviewed, total, wrong, fabricated) in [
        (239, 60, 0, 0),
        (240, 61, 3, 0),
        (240, 60, 4, 0),
        (240, 60, 0, 1),
    ] {
        let mut s = valid.clone();
        let review = s.answer_review.as_mut().unwrap();
        review.reviewed_cases = reviewed;
        review.unanswerable_cases = total;
        review.wrong_confident_answers = wrong;
        review.fabricated_history_reasons = fabricated;
        assert!(assert_release_gates(&s).is_err());
    }
}
