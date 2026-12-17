use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::hint::black_box;
use std::time::Instant;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    build_recall_candidate_boosts, finalize_recall_selection, merge_recall_fusion_shadow,
    normalize_and_gate_recall_candidates, RecallFusionShadowInput, RecallScoreNormalizer,
};
use zen_agent_domain::{
    MemoryId, MemoryIdentity, MemoryRecallQuery, MemoryRecord, MemoryScope, RecallCandidate,
    RecallChannel, RecallChannelBatch, RecallChannelHit, RecallChannelRequest, RecallChannelScore,
    RecallScoringPolicyV1, RecallSelectionPolicy, SessionId,
};

#[derive(Debug, Deserialize, Serialize)]
struct CorpusManifest {
    schema_revision: u16,
    corpus_revision: String,
    scoring_revision: u16,
    policy_revision: String,
    approved_irrelevant_rate_percent: u8,
    approved_latency_ratio_percent: u16,
    approved_source: String,
    measurement: Measurement,
    cases: Vec<CorpusCase>,
}

#[derive(Debug, Deserialize, Serialize)]
struct Measurement {
    profile: String,
    threads: usize,
    warmups_per_case: usize,
    measured_iterations_per_case: usize,
}

#[derive(Debug, Deserialize, Serialize)]
struct CorpusCase {
    case_id: String,
    language: String,
    coverage: Vec<String>,
    query: String,
    k: usize,
    char_budget: usize,
    relevant_ids: Vec<String>,
    critical_ids: Vec<String>,
    irrelevant_ids: Vec<String>,
    legacy_selected_ids: Vec<String>,
    hits: Vec<CorpusHit>,
}

#[derive(Debug, Deserialize, Serialize)]
struct CorpusHit {
    identity: String,
    scope: String,
    channel: String,
    native_score_micros: i64,
    score_revision: u16,
    content_chars: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
struct Ratio {
    numerator: u64,
    denominator: u64,
}

impl Ratio {
    const ZERO: Self = Self {
        numerator: 0,
        denominator: 1,
    };
    const ONE: Self = Self {
        numerator: 1,
        denominator: 1,
    };

    fn new(numerator: u64, denominator: u64) -> Self {
        assert!(denominator > 0, "ratio denominator must be positive");
        let divisor = gcd(numerator, denominator);
        Self {
            numerator: numerator / divisor,
            denominator: denominator / divisor,
        }
    }

    fn add(self, other: Self) -> Self {
        let numerator = u128::from(self.numerator) * u128::from(other.denominator)
            + u128::from(other.numerator) * u128::from(self.denominator);
        let denominator = u128::from(self.denominator) * u128::from(other.denominator);
        Self::new(
            u64::try_from(numerator).expect("quality ratio numerator remains bounded"),
            u64::try_from(denominator).expect("quality ratio denominator remains bounded"),
        )
    }

    fn divide_by(self, denominator: u64) -> Self {
        Self::new(self.numerator, self.denominator.saturating_mul(denominator))
    }
}

impl PartialOrd for Ratio {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Ratio {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (u128::from(self.numerator) * u128::from(other.denominator))
            .cmp(&(u128::from(other.numerator) * u128::from(self.denominator)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct AggregateMetrics {
    macro_recall_at_k: Ratio,
    critical_retention: Ratio,
    irrelevant_rate: Ratio,
    selected_count: u64,
    selected_units: u64,
}

struct MetricCase<'a> {
    selected: Vec<&'a str>,
    relevant: Vec<&'a str>,
    critical: Vec<&'a str>,
    irrelevant: Vec<&'a str>,
    k: usize,
    costs: BTreeMap<&'a str, usize>,
}

fn aggregate_metrics(cases: &[MetricCase<'_>]) -> AggregateMetrics {
    let mut recall_sum = Ratio::ZERO;
    let mut recall_case_count = 0_u64;
    let mut selected_critical = 0_u64;
    let mut expected_critical = 0_u64;
    let mut selected_irrelevant = 0_u64;
    let mut selected_count = 0_u64;
    let mut selected_units = 0_u64;

    for case in cases {
        let selected = case
            .selected
            .iter()
            .take(case.k)
            .copied()
            .collect::<BTreeSet<_>>();
        if !case.relevant.is_empty() {
            let recalled = case
                .relevant
                .iter()
                .filter(|identity| selected.contains(**identity))
                .count() as u64;
            recall_sum = recall_sum.add(Ratio::new(recalled, case.relevant.len() as u64));
            recall_case_count += 1;
        }
        expected_critical += case.critical.len() as u64;
        selected_critical += case
            .critical
            .iter()
            .filter(|identity| selected.contains(**identity))
            .count() as u64;
        selected_irrelevant += case
            .irrelevant
            .iter()
            .filter(|identity| selected.contains(**identity))
            .count() as u64;
        selected_count += selected.len() as u64;
        selected_units += selected
            .iter()
            .map(|identity| case.costs.get(identity).copied().unwrap_or_default() as u64)
            .sum::<u64>();
    }

    AggregateMetrics {
        macro_recall_at_k: if recall_case_count == 0 {
            Ratio::ZERO
        } else {
            recall_sum.divide_by(recall_case_count)
        },
        critical_retention: Ratio::new(selected_critical, expected_critical.max(1)),
        irrelevant_rate: Ratio::new(selected_irrelevant, selected_count.max(1)),
        selected_count,
        selected_units,
    }
}

fn selected_units_delta(normalized: u64, legacy: u64) -> i64 {
    i64::try_from(normalized).unwrap_or(i64::MAX) - i64::try_from(legacy).unwrap_or(i64::MAX)
}

const fn gcd(mut left: u64, mut right: u64) -> u64 {
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    if left == 0 {
        1
    } else {
        left
    }
}

fn load_manifest() -> CorpusManifest {
    serde_json::from_str(include_str!("fixtures/v0192_m2_recall_quality_corpus.json"))
        .expect("frozen M2 corpus must be valid JSON")
}

fn validate_manifest(manifest: &CorpusManifest) -> Result<()> {
    ensure!(manifest.schema_revision == 1, "unexpected schema revision");
    ensure!(
        manifest.corpus_revision == "v0192-m2-corpus-v1",
        "unexpected corpus revision"
    );
    ensure!(
        manifest.scoring_revision == 2,
        "unexpected scoring revision"
    );
    ensure!(
        manifest.policy_revision == "v0192-m2-recall-policy-v1",
        "unexpected policy revision"
    );
    ensure!(
        manifest.approved_irrelevant_rate_percent == 5,
        "irrelevant threshold changed"
    );
    ensure!(
        manifest.approved_latency_ratio_percent == 110,
        "latency threshold changed"
    );
    ensure!(
        !manifest.approved_source.trim().is_empty(),
        "approved source missing"
    );
    ensure!(
        manifest.measurement.profile == "release",
        "measurement profile changed"
    );
    ensure!(
        manifest.measurement.threads == 1,
        "measurement must be single-threaded"
    );
    ensure!(
        manifest.measurement.warmups_per_case == 20,
        "warm-up count changed"
    );
    ensure!(
        manifest.measurement.measured_iterations_per_case == 100,
        "iteration count changed"
    );
    ensure!(
        manifest.cases.len() == 120,
        "corpus must contain exactly 120 cases"
    );

    let mut case_ids = BTreeSet::new();
    let mut prefix_counts = BTreeMap::<&str, usize>::new();
    let mut language_counts = BTreeMap::<&str, usize>::new();
    let mut coverage_counts = BTreeMap::<&str, usize>::new();
    for case in &manifest.cases {
        ensure!(case_ids.insert(case.case_id.as_str()), "duplicate case id");
        let prefix = ["critical", "related", "irrelevant"]
            .into_iter()
            .find(|prefix| case.case_id.starts_with(prefix))
            .ok_or_else(|| anyhow::anyhow!("invalid case prefix"))?;
        *prefix_counts.entry(prefix).or_default() += 1;
        ensure!(
            matches!(case.language.as_str(), "zh" | "en"),
            "invalid language"
        );
        *language_counts.entry(case.language.as_str()).or_default() += 1;
        ensure!(!case.query.trim().is_empty(), "query missing");
        ensure!(case.k > 0, "k must be positive");
        ensure!(case.char_budget > 0, "char budget must be positive");
        for tag in &case.coverage {
            *coverage_counts.entry(tag.as_str()).or_default() += 1;
        }
        let hit_ids = case
            .hits
            .iter()
            .map(|hit| hit.identity.as_str())
            .collect::<BTreeSet<_>>();
        for id in case
            .relevant_ids
            .iter()
            .chain(&case.critical_ids)
            .chain(&case.irrelevant_ids)
            .chain(&case.legacy_selected_ids)
        {
            ensure!(
                hit_ids.contains(id.as_str()),
                "label references unknown hit"
            );
        }
        let mut authoritative_shape = BTreeMap::<&str, (&str, usize)>::new();
        for hit in &case.hits {
            uuid::Uuid::parse_str(&hit.identity)?;
            ensure!(
                matches!(hit.scope.as_str(), "session" | "workspace" | "user"),
                "invalid scope"
            );
            ensure!(
                matches!(hit.channel.as_str(), "fts" | "keyword" | "vector"),
                "invalid channel"
            );
            ensure!(hit.native_score_micros >= 0, "negative native score");
            ensure!(hit.score_revision == 1, "raw score revision changed");
            ensure!(hit.content_chars > 0, "content cost must be positive");
            if let Some((scope, content_chars)) = authoritative_shape.insert(
                hit.identity.as_str(),
                (hit.scope.as_str(), hit.content_chars),
            ) {
                ensure!(
                    scope == hit.scope.as_str() && content_chars == hit.content_chars,
                    "duplicate channel hit changed authoritative shape"
                );
            }
        }
        for id in &case.critical_ids {
            let cost = case
                .hits
                .iter()
                .find(|hit| &hit.identity == id)
                .map(|hit| hit.content_chars)
                .unwrap_or(usize::MAX);
            ensure!(
                cost <= case.char_budget,
                "critical identity cannot fit budget"
            );
        }
    }
    for prefix in ["critical", "related", "irrelevant"] {
        ensure!(
            prefix_counts.get(prefix).copied().unwrap_or_default() >= 40,
            "class floor not met"
        );
    }
    for language in ["zh", "en"] {
        ensure!(
            language_counts.get(language).copied().unwrap_or_default() >= 20,
            "language floor not met"
        );
    }
    for tag in [
        "session_scope",
        "workspace_scope",
        "user_scope",
        "multi_channel",
        "zero_match",
        "tie",
        "budget",
    ] {
        ensure!(
            coverage_counts.get(tag).copied().unwrap_or_default() >= 10,
            "coverage floor not met: {tag}"
        );
    }
    Ok(())
}

#[test]
fn manifest_contract() {
    let manifest = load_manifest();
    validate_manifest(&manifest).expect("frozen M2 manifest must satisfy its contract");
}

#[test]
fn baseline_legacy_metrics_are_frozen() {
    let manifest = load_manifest();
    validate_manifest(&manifest).unwrap();
    let mut recall_sum = 0.0f64;
    let mut recall_cases = 0usize;
    let mut critical_selected = 0usize;
    let mut critical_expected = 0usize;
    let mut irrelevant_selected = 0usize;
    let mut all_selected = 0usize;
    let mut selected_units = 0usize;
    for case in &manifest.cases {
        let selected = case.legacy_selected_ids.iter().collect::<BTreeSet<_>>();
        if !case.relevant_ids.is_empty() {
            let recalled = case
                .relevant_ids
                .iter()
                .filter(|id| selected.contains(id))
                .count();
            recall_sum += recalled as f64 / case.relevant_ids.len() as f64;
            recall_cases += 1;
        }
        critical_expected += case.critical_ids.len();
        critical_selected += case
            .critical_ids
            .iter()
            .filter(|id| selected.contains(id))
            .count();
        irrelevant_selected += case
            .irrelevant_ids
            .iter()
            .filter(|id| selected.contains(id))
            .count();
        all_selected += selected.len();
        let authoritative_costs =
            case.hits
                .iter()
                .fold(BTreeMap::<&str, usize>::new(), |mut costs, hit| {
                    costs
                        .entry(hit.identity.as_str())
                        .or_insert(hit.content_chars);
                    costs
                });
        selected_units += selected
            .iter()
            .map(|id| {
                authoritative_costs
                    .get(id.as_str())
                    .copied()
                    .unwrap_or_default()
            })
            .sum::<usize>();
    }
    let bytes = serde_json::to_vec(&manifest).unwrap();
    let digest = format!("{:x}", Sha256::digest(bytes));
    assert_eq!(
        digest,
        "8d1f15692bdcc37672569568a9a5100606ab685d811f7d2827978d2db06c316d"
    );
    assert_eq!(recall_sum / recall_cases as f64, 1.0);
    assert_eq!((critical_selected, critical_expected), (40, 40));
    assert_eq!(irrelevant_selected, 0);
    assert_eq!(all_selected, 80);
    assert_eq!(selected_units, 7_680);
    eprintln!("baseline_manifest_digest={digest} macro_recall_at_k=1 critical_retention=1 irrelevant_selected_rate=0 selected_units={selected_units}");
}

#[test]
fn metric_formula_uses_exact_macro_ratios_and_unique_selected_units() {
    let cases = vec![
        MetricCase {
            selected: vec!["a", "x", "a"],
            relevant: vec!["a", "b"],
            critical: vec!["a", "b"],
            irrelevant: vec!["x"],
            k: 3,
            costs: BTreeMap::from([("a", 10), ("x", 5)]),
        },
        MetricCase {
            selected: vec!["c"],
            relevant: vec!["c"],
            critical: Vec::new(),
            irrelevant: Vec::new(),
            k: 1,
            costs: BTreeMap::from([("c", 7)]),
        },
        MetricCase {
            selected: Vec::new(),
            relevant: Vec::new(),
            critical: Vec::new(),
            irrelevant: vec!["z"],
            k: 1,
            costs: BTreeMap::new(),
        },
    ];

    let metrics = aggregate_metrics(&cases);

    assert_eq!(metrics.macro_recall_at_k, Ratio::new(3, 4));
    assert_eq!(metrics.critical_retention, Ratio::new(1, 2));
    assert_eq!(metrics.irrelevant_rate, Ratio::new(1, 3));
    assert_eq!(metrics.selected_units, 22);
    assert_eq!(selected_units_delta(22, 30), -8);
    assert!(Ratio::new(5, 100) <= Ratio::new(1, 10));
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct EnvironmentFingerprint {
    os: String,
    arch: String,
    cpu: String,
    rustc: String,
    cargo: String,
    profile: String,
    thread_count: usize,
    load_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct RecallQualityReport {
    corpus_digest: String,
    policy_digest: String,
    scoring_digest: String,
    result_digest: String,
    scoring_revision: u16,
    legacy: AggregateMetrics,
    normalized: AggregateMetrics,
    duplicate_selection_count: u64,
    deterministic_diff_count: u64,
    baseline_p50_micros: u64,
    baseline_p95_micros: u64,
    normalized_p50_micros: u64,
    normalized_p95_micros: u64,
    environment: EnvironmentFingerprint,
}

impl RecallQualityReport {
    fn validate(&self, manifest: &CorpusManifest) -> Result<()> {
        ensure!(!self.corpus_digest.is_empty(), "corpus digest missing");
        ensure!(!self.policy_digest.is_empty(), "policy digest missing");
        ensure!(!self.scoring_digest.is_empty(), "scoring digest missing");
        ensure!(!self.result_digest.is_empty(), "result digest missing");
        ensure!(self.scoring_revision > 0, "scoring revision missing");
        ensure!(
            manifest.measurement.warmups_per_case == 20,
            "warm-up protocol changed"
        );
        ensure!(
            manifest.measurement.measured_iterations_per_case == 100,
            "measurement protocol changed"
        );
        for (label, value) in [
            ("os", self.environment.os.as_str()),
            ("arch", self.environment.arch.as_str()),
            ("cpu", self.environment.cpu.as_str()),
            ("rustc", self.environment.rustc.as_str()),
            ("cargo", self.environment.cargo.as_str()),
            ("profile", self.environment.profile.as_str()),
            ("load_note", self.environment.load_note.as_str()),
        ] {
            ensure!(!value.trim().is_empty(), "environment {label} missing");
        }
        ensure!(
            self.environment.thread_count > 0,
            "environment thread count missing"
        );
        Ok(())
    }

    fn passes_all_gates(&self, manifest: &CorpusManifest) -> bool {
        self.validate(manifest).is_ok()
            && self.duplicate_selection_count == 0
            && self.normalized.critical_retention == Ratio::ONE
            && self.normalized.macro_recall_at_k >= self.legacy.macro_recall_at_k
            && self.normalized.irrelevant_rate <= self.legacy.irrelevant_rate
            && self.normalized.irrelevant_rate
                <= Ratio::new(u64::from(manifest.approved_irrelevant_rate_percent), 100)
            && self.normalized.selected_units <= self.legacy.selected_units
            && self.deterministic_diff_count == 0
    }
}

#[derive(Debug)]
struct CaseRun {
    selected_ids: Vec<String>,
    reason_evidence: Vec<u8>,
}

fn run_frozen_corpus(manifest: &CorpusManifest) -> RecallQualityReport {
    validate_manifest(manifest).expect("frozen corpus contract");
    let policy = RecallScoringPolicyV1 {
        scoring_revision: 2,
        channel_score_revision: 1,
        ..RecallScoringPolicyV1::release_default()
    };
    let normalizer = RecallScoreNormalizer::new(policy.clone()).expect("frozen policy");
    let mut normalized_selections = Vec::with_capacity(manifest.cases.len());
    let mut duplicate_selection_count = 0_u64;
    let mut deterministic_diff_count = 0_u64;
    let mut result_binding = Vec::new();

    for case in &manifest.cases {
        let original = run_case(case, case.hits.iter().collect(), &normalizer, &policy);
        let reversed = run_case(case, case.hits.iter().rev().collect(), &normalizer, &policy);
        let mut rotated_hits = case.hits.iter().collect::<Vec<_>>();
        if !rotated_hits.is_empty() {
            let shift = case.case_id.bytes().map(usize::from).sum::<usize>() % rotated_hits.len();
            rotated_hits.rotate_left(shift);
        }
        let rotated = run_case(case, rotated_hits, &normalizer, &policy);
        for variant in [&reversed, &rotated] {
            if variant.selected_ids != original.selected_ids
                || variant.reason_evidence != original.reason_evidence
            {
                deterministic_diff_count += 1;
            }
        }
        let unique = original.selected_ids.iter().collect::<BTreeSet<_>>();
        duplicate_selection_count +=
            original.selected_ids.len().saturating_sub(unique.len()) as u64;
        result_binding.extend_from_slice(case.case_id.as_bytes());
        result_binding.extend_from_slice(&serde_json::to_vec(&original.selected_ids).unwrap());
        result_binding.extend_from_slice(&original.reason_evidence);
        normalized_selections.push(original.selected_ids);
    }

    let legacy_selections = manifest
        .cases
        .iter()
        .map(|case| case.legacy_selected_ids.clone())
        .collect::<Vec<_>>();
    let legacy = aggregate_manifest_metrics(manifest, &legacy_selections);
    let normalized = aggregate_manifest_metrics(manifest, &normalized_selections);
    let corpus_digest = sha256_json(manifest);
    let policy_digest = policy.digest().expect("validated policy digest");
    let scoring_digest =
        sha256_bytes(format!("{}:{policy_digest}", manifest.scoring_revision).as_bytes());
    RecallQualityReport {
        corpus_digest,
        policy_digest,
        scoring_digest,
        result_digest: sha256_bytes(&result_binding),
        scoring_revision: manifest.scoring_revision,
        legacy,
        normalized,
        duplicate_selection_count,
        deterministic_diff_count,
        baseline_p50_micros: 0,
        baseline_p95_micros: 0,
        normalized_p50_micros: 0,
        normalized_p95_micros: 0,
        environment: EnvironmentFingerprint {
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            cpu: std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_else(|_| "unknown-cpu".to_owned()),
            rustc: "rustc-1.91.1".to_owned(),
            cargo: "cargo-1.91.1".to_owned(),
            profile: "debug-quality-gate".to_owned(),
            thread_count: 1,
            load_note: "deterministic pure planning; latency measured separately".to_owned(),
        },
    }
}

fn run_case(
    case: &CorpusCase,
    hits: Vec<&CorpusHit>,
    normalizer: &RecallScoreNormalizer,
    policy: &RecallScoringPolicyV1,
) -> CaseRun {
    let session_id = SessionId(Uuid::from_u128(1));
    let query = MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "quality-corpus".to_owned(),
        session_id: Some(session_id.clone()),
        scopes: vec![
            MemoryScope::Session,
            MemoryScope::Workspace,
            MemoryScope::User,
        ],
        external_scope: None,
        prompt: case.query.clone(),
        limit: case.k,
        char_budget: case.char_budget,
        min_score: None,
        now: OffsetDateTime::UNIX_EPOCH,
    };
    let mut grouped = BTreeMap::<&str, Vec<&CorpusHit>>::new();
    for hit in hits {
        grouped.entry(hit.identity.as_str()).or_default().push(hit);
    }
    let candidates = grouped
        .into_iter()
        .map(|(identity, hits)| {
            let first = hits[0];
            let memory_id = MemoryId(Uuid::parse_str(identity).expect("validated corpus UUID"));
            let scope = parse_scope(&first.scope);
            let mut record = match scope {
                MemoryScope::Session => MemoryRecord::new_session(
                    "quality-corpus".to_owned(),
                    session_id.clone(),
                    None,
                    String::new(),
                    "x".repeat(first.content_chars),
                    OffsetDateTime::UNIX_EPOCH,
                ),
                MemoryScope::Workspace => MemoryRecord::new_workspace(
                    "quality-corpus".to_owned(),
                    String::new(),
                    "x".repeat(first.content_chars),
                    OffsetDateTime::UNIX_EPOCH,
                ),
                MemoryScope::User => MemoryRecord::new_user(
                    String::new(),
                    "x".repeat(first.content_chars),
                    OffsetDateTime::UNIX_EPOCH,
                ),
            };
            record.memory_id = memory_id.clone();
            RecallCandidate::unscored_shadow(
                MemoryIdentity(memory_id),
                record,
                hits.into_iter()
                    .map(|hit| RecallChannelScore {
                        channel: parse_channel(&hit.channel),
                        native_score_micros: hit.native_score_micros,
                        score_revision: hit.score_revision,
                        matched_terms: Vec::new(),
                        index_revision: (hit.channel == "vector").then_some(1),
                        source_digest: None,
                    })
                    .collect(),
            )
        })
        .collect();
    let gated = normalize_and_gate_recall_candidates(normalizer, &query, candidates);
    let gate_reasons = gated.reason_counts.clone();
    let boosts = build_recall_candidate_boosts(&gated.admitted, &query, &[], &[], policy);
    let selected = finalize_recall_selection(
        gated.admitted,
        &boosts,
        policy,
        RecallSelectionPolicy {
            top_k: case.k,
            char_budget: case.char_budget,
        },
    );
    CaseRun {
        selected_ids: selected
            .selected
            .iter()
            .map(|candidate| candidate.identity.0 .0.to_string())
            .collect(),
        reason_evidence: serde_json::to_vec(&(gate_reasons, selected.reason_counts))
            .expect("reason evidence serialization"),
    }
}

fn aggregate_manifest_metrics(
    manifest: &CorpusManifest,
    selections: &[Vec<String>],
) -> AggregateMetrics {
    let metric_cases = manifest
        .cases
        .iter()
        .zip(selections)
        .map(|(case, selected)| MetricCase {
            selected: selected.iter().map(String::as_str).collect(),
            relevant: case.relevant_ids.iter().map(String::as_str).collect(),
            critical: case.critical_ids.iter().map(String::as_str).collect(),
            irrelevant: case.irrelevant_ids.iter().map(String::as_str).collect(),
            k: case.k,
            costs: case.hits.iter().fold(BTreeMap::new(), |mut costs, hit| {
                costs
                    .entry(hit.identity.as_str())
                    .or_insert(hit.content_chars);
                costs
            }),
        })
        .collect::<Vec<_>>();
    aggregate_metrics(&metric_cases)
}

fn parse_scope(scope: &str) -> MemoryScope {
    match scope {
        "session" => MemoryScope::Session,
        "workspace" => MemoryScope::Workspace,
        "user" => MemoryScope::User,
        _ => panic!("validated corpus scope"),
    }
}

fn parse_channel(channel: &str) -> RecallChannel {
    match channel {
        "fts" => RecallChannel::Fts,
        "keyword" => RecallChannel::Keyword,
        "vector" => RecallChannel::Vector,
        _ => panic!("validated corpus channel"),
    }
}

fn sha256_json(value: &impl Serialize) -> String {
    sha256_bytes(&serde_json::to_vec(value).expect("canonical JSON serialization"))
}

fn sha256_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[test]
fn frozen_corpus_passes_all_quality_gates() {
    let manifest = load_manifest();
    let report = run_frozen_corpus(&manifest);
    eprintln!("{}", serde_json::to_string_pretty(&report).unwrap());
    assert!(
        report.passes_all_gates(&manifest),
        "quality report: {report:#?}"
    );
    assert_eq!(report.duplicate_selection_count, 0);
    assert_eq!(report.normalized.critical_retention, Ratio::ONE);
    assert!(report.normalized.macro_recall_at_k >= report.legacy.macro_recall_at_k);
    assert!(report.normalized.irrelevant_rate <= report.legacy.irrelevant_rate);
    assert!(report.normalized.selected_units <= report.legacy.selected_units);
    assert_eq!(report.deterministic_diff_count, 0);
}

#[test]
#[ignore = "release-profile latency evidence runs explicitly with one test thread"]
fn measure_recall_planning_latency() {
    let manifest = load_manifest();
    validate_manifest(&manifest).expect("frozen corpus contract");
    let policy = RecallScoringPolicyV1 {
        scoring_revision: 2,
        channel_score_revision: 1,
        ..RecallScoringPolicyV1::release_default()
    };
    let normalizer = RecallScoreNormalizer::new(policy.clone()).expect("frozen policy");
    let mut baseline_nanos = Vec::new();
    let mut normalized_nanos = Vec::new();
    const TIMER_AMPLIFICATION: u32 = 64;

    for case in &manifest.cases {
        let input = fusion_input(case);
        for _ in 0..manifest.measurement.warmups_per_case {
            black_box(run_m1_fusion_baseline(input.clone()));
            black_box(run_m2_planning(input.clone(), &normalizer, &policy));
        }
        for _ in 0..manifest.measurement.measured_iterations_per_case {
            let started = Instant::now();
            for _ in 0..TIMER_AMPLIFICATION {
                black_box(run_m1_fusion_baseline(input.clone()));
            }
            baseline_nanos.push(
                (started.elapsed().as_nanos() / u128::from(TIMER_AMPLIFICATION)).max(1) as u64,
            );

            let started = Instant::now();
            for _ in 0..TIMER_AMPLIFICATION {
                black_box(run_m2_planning(input.clone(), &normalizer, &policy));
            }
            normalized_nanos.push(
                (started.elapsed().as_nanos() / u128::from(TIMER_AMPLIFICATION)).max(1) as u64,
            );
        }
    }

    let baseline_p50_nanos = percentile(&mut baseline_nanos, 50);
    let baseline_p95_nanos = percentile(&mut baseline_nanos, 95);
    let normalized_p50_nanos = percentile(&mut normalized_nanos, 50);
    let normalized_p95_nanos = percentile(&mut normalized_nanos, 95);
    let baseline_p50 = baseline_p50_nanos.div_ceil(1_000);
    let baseline_p95 = baseline_p95_nanos.div_ceil(1_000);
    let normalized_p50 = normalized_p50_nanos.div_ceil(1_000);
    let normalized_p95 = normalized_p95_nanos.div_ceil(1_000);
    eprintln!(
        "baseline_p50_micros={baseline_p50} baseline_p95_micros={baseline_p95} normalized_p50_micros={normalized_p50} normalized_p95_micros={normalized_p95} baseline_p95_nanos={baseline_p95_nanos} normalized_p95_nanos={normalized_p95_nanos} samples={} timer_amplification={TIMER_AMPLIFICATION} os={} arch={} cpu={} profile=release threads=1 load_note=single-test-process",
        baseline_nanos.len(),
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_else(|_| "unknown-cpu".to_owned()),
    );
    assert!(baseline_p50 > 0 && baseline_p95 > 0);
    assert!(normalized_p50 > 0 && normalized_p95 > 0);
    assert!(
        u128::from(normalized_p95) * 100
            <= u128::from(baseline_p95) * u128::from(manifest.approved_latency_ratio_percent),
        "normalized p95 {normalized_p95}us exceeds approved M1 ratio over {baseline_p95}us"
    );
}

fn run_m1_fusion_baseline(input: RecallFusionShadowInput) -> usize {
    let top_k = input.request.query.limit;
    let char_budget = input.request.query.char_budget;
    let mut candidates = merge_recall_fusion_shadow(input).candidates;
    candidates.sort_by(|left, right| {
        let left_score = left
            .channel_scores
            .iter()
            .map(|score| score.native_score_micros)
            .max()
            .unwrap_or_default();
        let right_score = right
            .channel_scores
            .iter()
            .map(|score| score.native_score_micros)
            .max()
            .unwrap_or_default();
        right_score
            .cmp(&left_score)
            .then_with(|| left.identity.cmp(&right.identity))
    });
    let mut used = 0usize;
    candidates
        .into_iter()
        .filter(|candidate| {
            let cost = candidate
                .record
                .title
                .len()
                .saturating_add(candidate.record.content.len());
            if used.saturating_add(cost) > char_budget {
                return false;
            }
            used = used.saturating_add(cost);
            true
        })
        .take(top_k)
        .count()
}

fn run_m2_planning(
    input: RecallFusionShadowInput,
    normalizer: &RecallScoreNormalizer,
    policy: &RecallScoringPolicyV1,
) -> usize {
    let query = input.request.query.clone();
    let merged = merge_recall_fusion_shadow(input);
    let gated = normalize_and_gate_recall_candidates(normalizer, &query, merged.candidates);
    let boosts = build_recall_candidate_boosts(&gated.admitted, &query, &[], &[], policy);
    finalize_recall_selection(
        gated.admitted,
        &boosts,
        policy,
        RecallSelectionPolicy {
            top_k: query.limit,
            char_budget: query.char_budget,
        },
    )
    .selected
    .len()
}

fn fusion_input(case: &CorpusCase) -> RecallFusionShadowInput {
    let session_id = SessionId(Uuid::from_u128(1));
    let query = MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "quality-corpus".to_owned(),
        session_id: Some(session_id.clone()),
        scopes: vec![
            MemoryScope::Session,
            MemoryScope::Workspace,
            MemoryScope::User,
        ],
        external_scope: None,
        prompt: case.query.clone(),
        limit: case.k,
        char_budget: case.char_budget,
        min_score: None,
        now: OffsetDateTime::UNIX_EPOCH,
    };
    let mut batches = BTreeMap::<RecallChannel, Vec<RecallChannelHit>>::new();
    let mut records = BTreeMap::<MemoryIdentity, MemoryRecord>::new();
    for hit in &case.hits {
        let identity = MemoryIdentity(MemoryId(
            Uuid::parse_str(&hit.identity).expect("validated corpus UUID"),
        ));
        batches
            .entry(parse_channel(&hit.channel))
            .or_default()
            .push(RecallChannelHit {
                identity: identity.clone(),
                score: RecallChannelScore {
                    channel: parse_channel(&hit.channel),
                    native_score_micros: hit.native_score_micros,
                    score_revision: hit.score_revision,
                    matched_terms: Vec::new(),
                    index_revision: (hit.channel == "vector").then_some(1),
                    source_digest: None,
                },
            });
        records.entry(identity.clone()).or_insert_with(|| {
            let mut record = match parse_scope(&hit.scope) {
                MemoryScope::Session => MemoryRecord::new_session(
                    "quality-corpus".to_owned(),
                    session_id.clone(),
                    None,
                    String::new(),
                    "x".repeat(hit.content_chars),
                    OffsetDateTime::UNIX_EPOCH,
                ),
                MemoryScope::Workspace => MemoryRecord::new_workspace(
                    "quality-corpus".to_owned(),
                    String::new(),
                    "x".repeat(hit.content_chars),
                    OffsetDateTime::UNIX_EPOCH,
                ),
                MemoryScope::User => MemoryRecord::new_user(
                    String::new(),
                    "x".repeat(hit.content_chars),
                    OffsetDateTime::UNIX_EPOCH,
                ),
            };
            record.memory_id = identity.0.clone();
            record
        });
    }
    RecallFusionShadowInput {
        request: RecallChannelRequest::for_query(query),
        batches: batches
            .into_iter()
            .map(|(channel, hits)| RecallChannelBatch {
                channel,
                scanned_count: hits.len() as u32,
                hits,
                truncated: false,
                degraded_reason: None,
            })
            .collect(),
        authoritative_records: records.into_values().collect(),
        authoritative_store_degraded: false,
    }
}

fn percentile(samples: &mut [u64], percent: usize) -> u64 {
    samples.sort_unstable();
    let index = samples
        .len()
        .saturating_mul(percent)
        .div_ceil(100)
        .saturating_sub(1);
    samples[index]
}
