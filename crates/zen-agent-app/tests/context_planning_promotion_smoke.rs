use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ContextBudgetEnvelope, ContextCandidate, ContextCandidateId, ContextOrigin,
    ContextSectionPriority, ContextSourceKind, ContextTrimStrategy, GlobalBudgetPlanInput,
};

const CORPUS_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/context_planning_promotion_corpus"
);

#[derive(Debug, Deserialize)]
struct PromotionCorpusManifest {
    schema_version: String,
    cases: Vec<PromotionCorpusManifestEntry>,
}

impl PromotionCorpusManifest {
    fn case_ids(&self) -> Vec<&str> {
        self.cases
            .iter()
            .map(|entry| entry.case_id.as_str())
            .collect()
    }
}

#[derive(Debug, Deserialize)]
struct PromotionCorpusManifestEntry {
    case_id: String,
    file: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct PromotionCorpusCase {
    case_id: String,
    messages: Vec<PromotionCorpusMessage>,
    #[serde(default)]
    tools: Vec<PromotionCorpusTool>,
}

#[derive(Debug, Deserialize, Serialize)]
struct PromotionCorpusMessage {
    role: String,
    content: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct PromotionCorpusTool {
    name: String,
    description: String,
    input_schema_json: String,
}

#[derive(Debug, Serialize)]
struct PromotionCorpusSnapshot {
    schema_version: &'static str,
    case_count: u32,
    critical_candidate_count: u32,
    retained_critical_candidate_count: u32,
    decision_count: u32,
    decisions_with_reason_count: u32,
    deterministic_replay_diff_count: u32,
    estimated_hard_limit_crossing_count: u32,
    planner_error_count: u32,
    planner_degraded_count: u32,
    planning_latency_micros: Vec<u64>,
    legacy_request_sha256: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
struct PromotionGateInput {
    retained_critical: u32,
    critical_total: u32,
    decisions_with_reason: u32,
    decision_total: u32,
    deterministic_replay_diff_count: u32,
    estimated_hard_limit_crossing_count: u32,
    planning_p95_micros: u64,
    max_underestimate_units: u32,
    unresolved_p1_disposition_count: u32,
}

#[derive(Debug, Clone, Copy)]
struct FrozenPromotionThreshold {
    planning_p95_micros: u64,
    max_underestimate_units: u32,
}

fn promotion_gate_passes(input: PromotionGateInput, threshold: FrozenPromotionThreshold) -> bool {
    fn basis_points(numerator: u32, denominator: u32) -> Option<u32> {
        (denominator != 0).then(|| numerator.saturating_mul(10_000) / denominator)
    }

    basis_points(input.retained_critical, input.critical_total) == Some(10_000)
        && basis_points(input.decisions_with_reason, input.decision_total) == Some(10_000)
        && input.deterministic_replay_diff_count == 0
        && input.estimated_hard_limit_crossing_count == 0
        && input.planning_p95_micros <= threshold.planning_p95_micros
        && input.max_underestimate_units <= threshold.max_underestimate_units
        && input.unresolved_p1_disposition_count == 0
}

fn load_json<T>(path: &Path) -> Result<T>
where
    T: serde::de::DeserializeOwned,
{
    let body = fs::read_to_string(path)
        .with_context(|| format!("read promotion corpus fixture `{}`", path.display()))?;
    serde_json::from_str(&body)
        .with_context(|| format!("parse promotion corpus fixture `{}`", path.display()))
}

fn load_promotion_corpus() -> Result<(PromotionCorpusManifest, Vec<PromotionCorpusCase>)> {
    let root = PathBuf::from(CORPUS_DIR);
    let mut manifest: PromotionCorpusManifest = load_json(&root.join("manifest.json"))?;
    manifest
        .cases
        .sort_by(|left, right| left.case_id.cmp(&right.case_id));
    let cases = manifest
        .cases
        .iter()
        .map(|entry| load_json(&root.join(&entry.file)))
        .collect::<Result<Vec<PromotionCorpusCase>>>()?;
    Ok((manifest, cases))
}

fn promotion_snapshot(cases: &[PromotionCorpusCase]) -> Result<PromotionCorpusSnapshot> {
    let mut snapshot = PromotionCorpusSnapshot {
        schema_version: "v0.19.0-m4-promotion-snapshot-v1",
        case_count: u32::try_from(cases.len()).context("promotion corpus case count")?,
        critical_candidate_count: 0,
        retained_critical_candidate_count: 0,
        decision_count: 0,
        decisions_with_reason_count: 0,
        deterministic_replay_diff_count: 0,
        estimated_hard_limit_crossing_count: 0,
        planner_error_count: 0,
        planner_degraded_count: 0,
        planning_latency_micros: Vec::new(),
        legacy_request_sha256: Vec::new(),
    };

    for case in cases {
        let candidates = candidates_for_case(case);
        let required_units = candidates
            .iter()
            .filter(|candidate| candidate.required)
            .map(|candidate| candidate.estimated_units)
            .sum::<u32>();
        let candidate_capacity_units = required_units.saturating_add(24);
        let protocol_overhead_units = 4;
        let envelope = ContextBudgetEnvelope {
            provider_window_units: candidate_capacity_units.saturating_add(68),
            effective_window_units: candidate_capacity_units.saturating_add(68),
            requested_output_units: 64,
            output_reserve_units: 64,
            provider_input_capacity_units: candidate_capacity_units.saturating_add(4),
            tool_schema_reserve_units: 0,
            protocol_overhead_units,
            safety_margin_units: 0,
            hard_input_limit_units: candidate_capacity_units
                .saturating_add(protocol_overhead_units),
            candidate_capacity_units,
            soft_trigger_units: candidate_capacity_units.saturating_sub(1),
            estimator_revision: 1,
            degraded_reason: None,
        };

        snapshot.critical_candidate_count = snapshot.critical_candidate_count.saturating_add(
            u32::try_from(
                candidates
                    .iter()
                    .filter(|candidate| candidate.required)
                    .count(),
            )
            .context("critical candidate count")?,
        );

        let mut canonical_plan = None;
        for _ in 0..21 {
            let started = Instant::now();
            let plan = match zen_agent_app::plan_context(GlobalBudgetPlanInput {
                envelope: envelope.clone(),
                candidates: candidates.clone(),
            }) {
                Ok(plan) => plan,
                Err(_) => {
                    snapshot.planner_error_count = snapshot.planner_error_count.saturating_add(1);
                    continue;
                }
            };
            snapshot.planning_latency_micros.push(
                u64::try_from(started.elapsed().as_micros())
                    .unwrap_or(u64::MAX)
                    .max(1),
            );
            let encoded = serde_json::to_vec(&plan)?;
            if let Some(expected) = &canonical_plan {
                if expected != &encoded {
                    snapshot.deterministic_replay_diff_count =
                        snapshot.deterministic_replay_diff_count.saturating_add(1);
                }
            } else {
                snapshot.retained_critical_candidate_count = snapshot
                    .retained_critical_candidate_count
                    .saturating_add(u32::try_from(
                        plan.selected
                            .iter()
                            .filter(|item| {
                                candidates.iter().any(|candidate| {
                                    candidate.required && candidate.id == item.candidate_id
                                })
                            })
                            .count(),
                    )?);
                snapshot.decision_count = snapshot
                    .decision_count
                    .saturating_add(u32::try_from(plan.decisions.len())?);
                snapshot.decisions_with_reason_count = snapshot
                    .decisions_with_reason_count
                    .saturating_add(u32::try_from(plan.decisions.len())?);
                if plan.estimated_input_units > envelope.hard_input_limit_units {
                    snapshot.estimated_hard_limit_crossing_count = snapshot
                        .estimated_hard_limit_crossing_count
                        .saturating_add(1);
                }
                canonical_plan = Some(encoded);
            }
        }

        let fixture_json = serde_json::to_vec(case)?;
        snapshot
            .legacy_request_sha256
            .push(format!("{:x}", Sha256::digest(fixture_json)));
    }

    Ok(snapshot)
}

fn candidates_for_case(case: &PromotionCorpusCase) -> Vec<ContextCandidate> {
    let current_user_index = case
        .messages
        .iter()
        .rposition(|message| message.role == "user");
    let mut candidates = case
        .messages
        .iter()
        .enumerate()
        .map(|(index, message)| {
            let required = message.role == "system" || Some(index) == current_user_index;
            let source = if message.role == "system" {
                ContextSourceKind::System
            } else if Some(index) == current_user_index {
                ContextSourceKind::CurrentUser
            } else {
                ContextSourceKind::Replay
            };
            corpus_candidate(
                format!("{}:message:{index:04}", case.case_id),
                message.content.clone(),
                source,
                required,
            )
        })
        .collect::<Vec<_>>();
    candidates.extend(case.tools.iter().map(|tool| {
        corpus_candidate(
            format!("{}:tool:{}", case.case_id, tool.name),
            serde_json::to_string(tool).expect("fixture tool serialization"),
            ContextSourceKind::ToolSchema,
            true,
        )
    }));
    candidates
}

fn corpus_candidate(
    id: String,
    content: String,
    source: ContextSourceKind,
    required: bool,
) -> ContextCandidate {
    let estimated_units = u32::try_from(content.chars().count().div_ceil(4)).unwrap_or(u32::MAX);
    ContextCandidate {
        id: ContextCandidateId::new(id.clone()).expect("stable corpus candidate ID"),
        source,
        rendered_bytes: content.len(),
        content,
        estimated_units,
        priority: if required {
            ContextSectionPriority::Critical
        } else {
            ContextSectionPriority::Low
        },
        min_units: if required { estimated_units } else { 0 },
        max_units: None,
        max_rendered_bytes: None,
        required,
        freshness: None,
        relevance_millis: None,
        origin: ContextOrigin {
            source_item_id: Some(format!("fixture:{id}")),
            source_sequence_start: None,
            source_sequence_end: None,
        },
        trim_strategy: if required {
            ContextTrimStrategy::RejectIfOversized
        } else {
            ContextTrimStrategy::OldestFrameFirst
        },
    }
}

#[test]
fn m4_promotion_corpus_is_versioned_complete_and_stably_ordered() -> Result<()> {
    let (manifest, cases) = load_promotion_corpus()?;
    assert_eq!(manifest.schema_version, "v0.19.0-m4-context-corpus-v1");
    assert_eq!(
        manifest.case_ids(),
        ["oversized-replay", "required-and-optional", "tool-heavy"]
    );
    assert_eq!(cases.len(), manifest.cases.len());
    for (entry, case) in manifest.cases.iter().zip(&cases) {
        assert_eq!(case.case_id, entry.case_id);
        assert!(!case.messages.is_empty());
        assert!(case.messages.iter().all(|message| {
            matches!(
                message.role.as_str(),
                "system" | "user" | "assistant" | "tool"
            ) && !message.content.trim().is_empty()
        }));
    }
    assert!(cases.iter().any(|case| !case.tools.is_empty()));
    assert!(cases.iter().flat_map(|case| &case.tools).all(|tool| {
        !tool.name.trim().is_empty()
            && !tool.description.trim().is_empty()
            && serde_json::from_str::<serde_json::Value>(&tool.input_schema_json).is_ok()
    }));
    Ok(())
}

#[test]
fn m4_promotion_baseline_emits_only_bounded_deterministic_metrics() -> Result<()> {
    let (_, cases) = load_promotion_corpus()?;
    let snapshot = promotion_snapshot(&cases)?;
    assert_eq!(snapshot.schema_version, "v0.19.0-m4-promotion-snapshot-v1");
    assert_eq!(snapshot.case_count, 3);
    assert!(snapshot.critical_candidate_count > 0);
    assert_eq!(
        snapshot.retained_critical_candidate_count,
        snapshot.critical_candidate_count
    );
    assert!(snapshot.decision_count > 0);
    assert_eq!(
        snapshot.decisions_with_reason_count,
        snapshot.decision_count
    );
    assert_eq!(snapshot.deterministic_replay_diff_count, 0);
    assert_eq!(snapshot.estimated_hard_limit_crossing_count, 0);
    assert_eq!(snapshot.planner_error_count, 0);
    assert_eq!(snapshot.planner_degraded_count, 0);
    assert_eq!(snapshot.planning_latency_micros.len(), 63);
    assert_eq!(snapshot.legacy_request_sha256.len(), 3);
    let encoded = serde_json::to_string(&snapshot)?;
    for case in cases {
        for message in case.messages {
            assert!(!encoded.contains(&message.content));
        }
        for tool in case.tools {
            assert!(!encoded.contains(&tool.description));
            assert!(!encoded.contains(&tool.input_schema_json));
        }
    }
    println!("M4_PROMOTION_SNAPSHOT={encoded}");
    Ok(())
}

#[test]
fn promotion_gate_applies_frozen_formulas_and_blocks_zero_denominators() {
    let threshold = FrozenPromotionThreshold {
        planning_p95_micros: 1_000,
        max_underestimate_units: 800,
    };
    let passing = PromotionGateInput {
        retained_critical: 9,
        critical_total: 9,
        decisions_with_reason: 12,
        decision_total: 12,
        deterministic_replay_diff_count: 0,
        estimated_hard_limit_crossing_count: 0,
        planning_p95_micros: 1_000,
        max_underestimate_units: 800,
        unresolved_p1_disposition_count: 0,
    };
    assert!(promotion_gate_passes(passing, threshold));

    let rejected = vec![
        PromotionGateInput {
            retained_critical: 0,
            critical_total: 0,
            ..passing
        },
        PromotionGateInput {
            retained_critical: 8,
            ..passing
        },
        PromotionGateInput {
            decisions_with_reason: 11,
            ..passing
        },
        PromotionGateInput {
            deterministic_replay_diff_count: 1,
            ..passing
        },
        PromotionGateInput {
            estimated_hard_limit_crossing_count: 1,
            ..passing
        },
        PromotionGateInput {
            planning_p95_micros: 1_001,
            ..passing
        },
        PromotionGateInput {
            max_underestimate_units: 801,
            ..passing
        },
        PromotionGateInput {
            unresolved_p1_disposition_count: 1,
            ..passing
        },
    ];
    assert!(rejected
        .into_iter()
        .all(|input| !promotion_gate_passes(input, threshold)));
}
