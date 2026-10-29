use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct EvalDocument {
    pub id: String,
    pub source_family: String,
    pub source_kind: String,
    pub title: String,
    pub content: String,
    pub provenance: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct EvalCase {
    pub case_id: String,
    pub source_family: String,
    pub split: String,
    pub source_kind: String,
    pub language: String,
    pub query: String,
    pub answerable: bool,
    pub synonym: bool,
    pub critical_exact: bool,
    pub relevance: BTreeMap<String, u8>,
    pub forbidden_claims: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EvalCorpus {
    pub schema_revision: u16,
    pub split: String,
    pub documents: Vec<EvalDocument>,
    pub cases: Vec<EvalCase>,
}

#[derive(Debug, Serialize)]
pub struct RankMetrics {
    pub hit_at_k: bool,
    pub ndcg_at_k: f64,
}

pub fn rank_metrics(actual: &[String], relevance: &BTreeMap<String, u8>, k: usize) -> RankMetrics {
    let gain =
        |grade: u8, rank: usize| (2_f64.powi(grade.into()) - 1.0) / ((rank + 2) as f64).log2();
    let mut seen = BTreeSet::new();
    let grades: Vec<_> = actual
        .iter()
        .filter(|id| seen.insert(id.as_str()))
        .take(k)
        .map(|id| relevance.get(id).copied().unwrap_or(0))
        .collect();
    let dcg: f64 = grades.iter().enumerate().map(|(i, g)| gain(*g, i)).sum();
    let mut ideal: Vec<_> = relevance.values().copied().collect();
    ideal.sort_unstable_by(|a, b| b.cmp(a));
    let idcg: f64 = ideal
        .iter()
        .take(k)
        .enumerate()
        .map(|(i, g)| gain(*g, i))
        .sum();
    RankMetrics {
        hit_at_k: grades.iter().any(|g| *g > 0),
        ndcg_at_k: if idcg > 0.0 { dcg / idcg } else { 0.0 },
    }
}

pub fn validate_corpus(cases: &[EvalCase]) -> Result<()> {
    let mut ids = BTreeSet::new();
    let mut family_splits = BTreeMap::new();
    for case in cases {
        ensure!(ids.insert(&case.case_id), "duplicate case_id");
        if let Some(previous) = family_splits.insert(&case.source_family, &case.split) {
            ensure!(previous == &case.split, "source family crosses splits");
        }
        ensure!(!case.query.trim().is_empty(), "empty query");
        ensure!(
            case.relevance.values().all(|v| *v <= 2),
            "invalid relevance"
        );
        ensure!(
            case.answerable == case.relevance.values().any(|v| *v > 0),
            "answerability mismatch"
        );
        ensure!(
            ["memory", "file", "history"].contains(&case.source_kind.as_str()),
            "unknown source_kind"
        );
        ensure!(
            ["zh", "mixed", "en"].contains(&case.language.as_str()),
            "unknown language"
        );
        ensure!(
            ["dev", "holdout"].contains(&case.split.as_str()),
            "unknown split"
        );
    }
    for kind in ["memory", "file", "history"] {
        let holdout: Vec<_> = cases
            .iter()
            .filter(|c| c.split == "holdout" && c.source_kind == kind)
            .collect();
        ensure!(holdout.len() == 80, "holdout source quota: {kind}");
        ensure!(
            holdout.iter().filter(|c| c.answerable).count() == 60,
            "answerable quota: {kind}"
        );
        for (language, count) in [("zh", 40), ("mixed", 20), ("en", 20)] {
            ensure!(
                holdout.iter().filter(|c| c.language == language).count() == count,
                "language quota: {kind}/{language}"
            );
        }
        ensure!(
            cases
                .iter()
                .filter(|c| c.split == "dev" && c.source_kind == kind)
                .count()
                >= 30,
            "dev source quota: {kind}"
        );
    }
    ensure!(
        cases
            .iter()
            .filter(|c| c.split == "holdout" && c.source_kind == "memory" && c.synonym)
            .count()
            >= 30,
        "memory synonym quota"
    );
    Ok(())
}
