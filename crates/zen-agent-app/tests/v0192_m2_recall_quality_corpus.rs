use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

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

fn load_manifest() -> CorpusManifest {
    serde_json::from_str(include_str!("fixtures/v0192_m2_recall_quality_corpus.json"))
        .expect("frozen M2 corpus must be valid JSON")
}

fn validate_manifest(manifest: &CorpusManifest) -> Result<()> {
    ensure!(manifest.schema_revision == 1, "unexpected schema revision");
    ensure!(manifest.corpus_revision == "v0192-m2-corpus-v1", "unexpected corpus revision");
    ensure!(manifest.scoring_revision == 2, "unexpected scoring revision");
    ensure!(manifest.policy_revision == "v0192-m2-recall-policy-v1", "unexpected policy revision");
    ensure!(manifest.approved_irrelevant_rate_percent == 5, "irrelevant threshold changed");
    ensure!(manifest.approved_latency_ratio_percent == 110, "latency threshold changed");
    ensure!(!manifest.approved_source.trim().is_empty(), "approved source missing");
    ensure!(manifest.measurement.profile == "release", "measurement profile changed");
    ensure!(manifest.measurement.threads == 1, "measurement must be single-threaded");
    ensure!(manifest.measurement.warmups_per_case == 20, "warm-up count changed");
    ensure!(manifest.measurement.measured_iterations_per_case == 100, "iteration count changed");
    ensure!(manifest.cases.len() == 120, "corpus must contain exactly 120 cases");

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
        ensure!(matches!(case.language.as_str(), "zh" | "en"), "invalid language");
        *language_counts.entry(case.language.as_str()).or_default() += 1;
        ensure!(!case.query.trim().is_empty(), "query missing");
        ensure!(case.k > 0, "k must be positive");
        ensure!(case.char_budget > 0, "char budget must be positive");
        for tag in &case.coverage {
            *coverage_counts.entry(tag.as_str()).or_default() += 1;
        }
        let hit_ids = case.hits.iter().map(|hit| hit.identity.as_str()).collect::<BTreeSet<_>>();
        for id in case.relevant_ids.iter().chain(&case.critical_ids).chain(&case.irrelevant_ids).chain(&case.legacy_selected_ids) {
            ensure!(hit_ids.contains(id.as_str()), "label references unknown hit");
        }
        for hit in &case.hits {
            uuid::Uuid::parse_str(&hit.identity)?;
            ensure!(matches!(hit.scope.as_str(), "session" | "workspace" | "user"), "invalid scope");
            ensure!(matches!(hit.channel.as_str(), "fts" | "keyword" | "vector"), "invalid channel");
            ensure!(hit.native_score_micros >= 0, "negative native score");
            ensure!(hit.score_revision == 1, "raw score revision changed");
            ensure!(hit.content_chars > 0, "content cost must be positive");
        }
        for id in &case.critical_ids {
            let cost = case.hits.iter().find(|hit| &hit.identity == id).map(|hit| hit.content_chars).unwrap_or(usize::MAX);
            ensure!(cost <= case.char_budget, "critical identity cannot fit budget");
        }
    }
    for prefix in ["critical", "related", "irrelevant"] {
        ensure!(prefix_counts.get(prefix).copied().unwrap_or_default() >= 40, "class floor not met");
    }
    for language in ["zh", "en"] {
        ensure!(language_counts.get(language).copied().unwrap_or_default() >= 20, "language floor not met");
    }
    for tag in ["session_scope", "workspace_scope", "user_scope", "multi_channel", "zero_match", "tie", "budget"] {
        ensure!(coverage_counts.get(tag).copied().unwrap_or_default() >= 10, "coverage floor not met: {tag}");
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
            let recalled = case.relevant_ids.iter().filter(|id| selected.contains(id)).count();
            recall_sum += recalled as f64 / case.relevant_ids.len() as f64;
            recall_cases += 1;
        }
        critical_expected += case.critical_ids.len();
        critical_selected += case.critical_ids.iter().filter(|id| selected.contains(id)).count();
        irrelevant_selected += case.irrelevant_ids.iter().filter(|id| selected.contains(id)).count();
        all_selected += selected.len();
        let authoritative_costs = case
            .hits
            .iter()
            .fold(BTreeMap::<&str, usize>::new(), |mut costs, hit| {
                costs.entry(hit.identity.as_str()).or_insert(hit.content_chars);
                costs
            });
        selected_units += selected
            .iter()
            .map(|id| authoritative_costs.get(id.as_str()).copied().unwrap_or_default())
            .sum::<usize>();
    }
    let bytes = serde_json::to_vec(&manifest).unwrap();
    let digest = format!("{:x}", Sha256::digest(bytes));
    assert_eq!(recall_sum / recall_cases as f64, 1.0);
    assert_eq!((critical_selected, critical_expected), (40, 40));
    assert_eq!(irrelevant_selected, 0);
    assert_eq!(all_selected, 80);
    assert_eq!(selected_units, 7_680);
    eprintln!("baseline_manifest_digest={digest} macro_recall_at_k=1 critical_retention=1 irrelevant_selected_rate=0 selected_units={selected_units}");
}

struct FrozenQualityReport {
    pass: bool,
}

impl FrozenQualityReport {
    fn passes_all_gates(&self) -> bool {
        self.pass
    }
}

fn run_frozen_corpus() -> FrozenQualityReport {
    FrozenQualityReport { pass: false }
}

#[test]
#[ignore = "M2 Task 6 freezes corpus and passes every promotion gate"]
fn frozen_corpus_passes_all_quality_gates() {
    assert!(run_frozen_corpus().passes_all_gates());
}
