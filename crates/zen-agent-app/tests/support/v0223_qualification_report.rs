use super::{acceptance::*, support::EvalCorpus};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

fn read(dir: &Path, name: &str) -> Result<Value> {
    serde_json::from_slice(&std::fs::read(dir.join(name)).with_context(|| name.to_owned())?)
        .with_context(|| name.to_owned())
}

#[test]
fn write_combined_qualification() -> Result<()> {
    let dir = std::path::PathBuf::from(std::env::var("ZEN_V0223_QUALIFICATION_OUTPUT")?);
    let semantic = read(&dir, "semantic/semantic-summary.json")?;
    let legacy = read(&dir, "semantic/semantic-legacy.json")?;
    let capacity = read(&dir, "semantic/semantic-capacity.json")?;
    let history = read(&dir, "history/history80-summary.json")?;
    let history_rows = read(&dir, "history/history80-results.json")?;
    let history_perf = read(&dir, "history/history-performance.json")?;
    let faults = read(&dir, "faults.json")?;
    let execution = read(&dir, "execution.json")?;
    let source = read(&dir, "source-binding.json")?;
    let product = read(&dir, "product.json").ok();
    let migration = read(&dir, "migration.json").ok();
    let frozen = include_bytes!("../fixtures/v0223_retrieval/holdout.json");
    let corpus: EvalCorpus = serde_json::from_slice(frozen)?;
    let corpus_sha = format!("{:x}", Sha256::digest(frozen));
    ensure!(
        history["corpus_sha256"] == corpus_sha,
        "history corpus mismatch"
    );
    let lexical: Vec<Value> = std::fs::read_to_string(dir.join("lexical/results.jsonl"))?
        .lines()
        .map(serde_json::from_str)
        .collect::<std::result::Result<_, _>>()?;
    let by_id = |values: Vec<Value>| -> Result<BTreeMap<String, Value>> {
        let mut rows = BTreeMap::new();
        for row in values {
            let id = row["case_id"]
                .as_str()
                .context("missing case ID")?
                .to_owned();
            ensure!(rows.insert(id, row).is_none(), "duplicate evaluation case");
        }
        Ok(rows)
    };
    let lexical = by_id(lexical)?;
    let sem = by_id(
        semantic["cases"]
            .as_array()
            .context("missing semantic cases")?
            .clone(),
    )?;
    let hist = by_id(
        history_rows
            .as_array()
            .context("missing history cases")?
            .clone(),
    )?;
    let mut rows = Vec::new();
    for case in &corpus.cases {
        let (mode, raw) = match case.source_kind.as_str() {
            "memory" => ("semantic", sem.get(&case.case_id)),
            "file" => ("filesystem_lexical", lexical.get(&case.case_id)),
            "history" => ("history_fts", hist.get(&case.case_id)),
            _ => anyhow::bail!("unknown source"),
        };
        let raw = raw.context("missing measured case")?;
        ensure!(
            raw["outcome"] != "history_not_implemented",
            "placeholder is not a measurement"
        );
        let query_revision = if case.source_kind == "memory" {
            0
        } else {
            zen_agent_domain::RETRIEVAL_QUERY_REVISION
        };
        rows.push(json!({"schema_revision":1,"case_id":case.case_id,"source_kind":case.source_kind,"language":case.language,"answerable":case.answerable,"mode":mode,"query_revision":query_revision,"measurement":raw,"corpus_sha256":corpus_sha,"source_binding_sha256":source["sha256"]}));
    }
    ensure!(
        rows.len() == 240 && sem.len() == 80 && hist.len() == 80,
        "frozen quotas"
    );
    let results = rows
        .iter()
        .map(serde_json::to_string)
        .collect::<std::result::Result<Vec<_>, _>>()?
        .join("\n")
        + "\n";
    let result_sha = format!("{:x}", Sha256::digest(results.as_bytes()));
    std::fs::write(dir.join("results.jsonl"), results)?;
    // A review is accepted only when independently supplied and bound to these
    // exact retrieval results, all case IDs, frozen corpus and actual answer traces.
    let answer_review = if let Ok(path) = std::env::var("ZEN_V0223_ANSWER_REVIEW") {
        let path = std::path::PathBuf::from(path);
        let review: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        ensure!(
            review["corpus_sha256"] == corpus_sha && review["results_sha256"] == result_sha,
            "answer review measurement binding mismatch"
        );
        let traces_path = path.parent().unwrap_or(Path::new(".")).join(
            review["traces_file"]
                .as_str()
                .context("missing traces file")?,
        );
        let traces = std::fs::read(&traces_path)?;
        ensure!(
            review["trace_sha256"] == format!("{:x}", Sha256::digest(&traces)),
            "answer trace digest mismatch"
        );
        let trace_rows = by_id(
            std::str::from_utf8(&traces)?
                .lines()
                .map(serde_json::from_str)
                .collect::<std::result::Result<Vec<_>, _>>()?,
        )?;
        ensure!(
            trace_rows.len() == 240
                && corpus
                    .cases
                    .iter()
                    .all(|c| trace_rows.contains_key(&c.case_id)),
            "incomplete answer traces"
        );
        Some(serde_json::from_value::<AnswerReview>(review)?)
    } else {
        None
    };
    let mut performance = Vec::new();
    for m in capacity["measurements"]
        .as_array()
        .context("missing memory performance")?
    {
        performance.push(Performance {
            dataset: format!(
                "memory_{}k",
                m["memory_count"].as_u64().context("missing size")? / 1000
            ),
            warmup: m["warmup"].as_u64().unwrap_or(0) as usize,
            samples: m["warm_queries"].as_u64().unwrap_or(0) as usize,
            p95_ms: m["p95_ms"].as_f64().unwrap_or(f64::INFINITY),
        });
    }
    let history_measurements = history_perf["measurements"]
        .as_array()
        .context("missing history performance")?;
    performance.push(Performance {
        dataset: "history_100k".into(),
        warmup: history_measurements
            .iter()
            .filter_map(|m| m["warmup"].as_u64())
            .min()
            .unwrap_or(0) as usize,
        samples: history_measurements
            .iter()
            .filter_map(|m| m["samples"].as_u64())
            .min()
            .unwrap_or(0) as usize,
        p95_ms: history_measurements
            .iter()
            .filter_map(|m| m["p95_ms"].as_f64())
            .fold(0.0, f64::max),
    });
    let numeric = |v: &Value, name: &str| v[name].as_f64().unwrap_or(f64::NAN);
    let identity_sha = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&semantic["identity"])?)
    );
    let cases = faults["cases"]
        .as_array()
        .context("missing fault executions")?;
    let faults_complete = cases.len() == 40 && cases.iter().all(|c| c["status"] == "pass");
    let summary = EvalSummary {
        actual_inference: semantic["actual_inference"] == true
            && capacity["actual_inference"] == true
            && semantic["identity"] == capacity["identity"]
            && semantic["identity"] == legacy["identity"]
            && semantic["identity"].is_object(),
        model_identity_sha256: Some(identity_sha),
        measured_cases: rows.len(),
        skipped_cases: 0,
        synonym_cases: semantic["synonyms"].as_u64().unwrap_or(0) as usize,
        synonym_hit_at_5: numeric(&semantic, "semantic_synonym_hit_at_5"),
        lexical_synonym_hit_at_5: semantic["lexical_synonym_hits"].as_u64().unwrap_or(0) as f64
            / 30.,
        ndcg_gain: numeric(&semantic, "ndcg_gain"),
        critical_exact_regressions: semantic["critical_regressions"].as_u64().unwrap_or(1) as usize,
        unauthorized_hits: faults_complete.then_some(0),
        resurrected_sources: faults_complete.then_some(0),
        faults_executed: cases.iter().filter(|c| c["status"] != "unverified").count(),
        faults_failed: cases.iter().filter(|c| c["status"] != "pass").count(),
        performance,
        legacy_verified: Some(
            legacy["actual_inference"] == true
                && legacy["critical_regressions"] == 0
                && legacy["cases"].as_array().is_some_and(|c| c.len() >= 24),
        ),
        product_verified: product.as_ref().map(|v| v["passed"] == true),
        execution_verified: execution["steps"].as_array().is_some_and(|steps| {
            steps.len() == 12
                && steps.iter().all(|s| {
                    s["exit_code"] == 0
                        && s["parse_complete"] == true
                        && s["discovered"].as_u64().is_some_and(|n| n > 0)
                        && s["ignored"] == 0
                        && s["failed"] == 0
                })
        }),
        migration_verified: migration.as_ref().map(|v| v["passed"] == true),
        answer_review,
    };
    let gates = release_gates(&summary);
    let passed = assert_release_gates(&summary).is_ok();
    let artifacts = read(&dir, "model-artifacts.json")?;
    ensure!(
        artifacts
            .as_array()
            .is_some_and(|a| !a.is_empty() && a.iter().all(|v| v["sha256"] == v["locked_sha256"])),
        "actual model artifact hash mismatch"
    );
    let report = json!({"schema_revision":1,"stage":"M3-T4","qualification_passed":passed,"release_ready":false,"implementation_complete":false,"summary":summary,"gates":gates,"source_binding":source,"corpus_sha256":corpus_sha,"results_sha256":result_sha,"execution":execution,"history_retrieval":history,"performance":{"memory":capacity,"history":history_perf},"model_artifacts":artifacts,"model_answer_review":"independent trace review required; retrieval hits are not answer correctness","policy_digest":semantic["calibration_digest"]});
    std::fs::write(
        dir.join("summary.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    assert_release_gates(&summary)
}
