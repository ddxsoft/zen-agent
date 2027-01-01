use super::*;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AttemptGroupKey {
    pub workspace_id: String,
    pub route_digest: String,
    pub budget_digest: String,
    pub reduction_digest: String,
    pub policy_source: String,
    pub invocation: String,
    pub request_source: String,
    pub effective_frontier_mode: String,
    pub semantic_fold_mode: String,
    pub estimator_revision: u16,
    pub calibration_revision: u16,
    pub ratio_millis: u32,
    pub hard_limit: u32,
    pub protocol: u32,
    pub reserve: u32,
    pub output_limit: Option<u32>,
}

#[derive(Debug)]
pub struct AttemptRollup {
    pub key: AttemptGroupKey,
    pub preparations: u64,
    pub p50_micros: u64,
    pub p95_micros: u64,
    pub reused: u64,
    pub projection_samples: u64,
    pub saved_units: i64,
    pub comparable_samples: u64,
    pub incomparable_samples: u64,
    pub overflow_calls: u64,
    pub recovered_calls: u64,
    pub cancelled_calls: u64,
    pub unresolved_calls: u64,
}

#[derive(Debug, Default)]
pub struct AttemptRollupReport {
    pub groups: Vec<AttemptRollup>,
    pub unclassified_attempts: u64,
}

#[derive(Default)]
struct Bucket {
    latencies: Vec<u64>,
    reused: u64,
    projections: u64,
    saved: i64,
    comparable: u64,
    overflow: u64,
    recovered: u64,
    cancelled: u64,
    pending: u64,
}

impl Bucket {
    fn finish(mut self, key: AttemptGroupKey) -> AttemptRollup {
        self.latencies.sort_unstable();
        let n = self.latencies.len();
        let percentile = |p: usize| self.latencies[(n * p).div_ceil(100) - 1];
        AttemptRollup {
            key,
            preparations: n as u64,
            p50_micros: percentile(50),
            p95_micros: percentile(95),
            reused: self.reused,
            projection_samples: self.projections,
            saved_units: self.saved,
            comparable_samples: self.comparable,
            incomparable_samples: n as u64 - self.comparable,
            overflow_calls: self.overflow,
            recovered_calls: self.recovered,
            cancelled_calls: self.cancelled,
            unresolved_calls: self.pending,
        }
    }
}

fn group(
    workspace: &str,
    g: &Value,
    v: &ContextAttemptView,
    protocol: u32,
    m: &ContextAttemptMetricsV1,
) -> Option<AttemptGroupKey> {
    let wire = &g["context_control_evidence_v2"];
    let b = &wire["budget"];
    let assembly = &wire["assembly"];
    let string = |p: &Value, k: &str| {
        key(p, k)
            .filter(|s| {
                matches!(
                    (k, *s),
                    (
                        "policy_source",
                        "workspace_override" | "provider_metadata" | "release_default" | "degraded"
                    ) | ("invocation", "submit_prompt" | "tool_loop_recheck")
                        | ("request_source", "legacy" | "planned" | "shadow")
                )
            })
            .map(str::to_owned)
    };
    let frontier = &wire["frontier"];
    let effective_frontier_mode = key(frontier, "effective_mode")
        .filter(|mode| matches!(*mode, "legacy" | "shadow" | "bounded"))?
        .to_owned();
    let semantic_fold_mode = match (m.semantic_fold_evaluated?, frontier.get("semantic_fold")) {
        (false, None) => "not_evaluated".to_owned(),
        (true, Some(fold)) if fold["evaluation"] == "evaluated" => {
            crate::SemanticFoldRuntimeMode::parse_canonical(key(fold, "mode")?)?
                .as_str()
                .to_owned()
        }
        _ => return None,
    };
    Some(AttemptGroupKey {
        effective_frontier_mode,
        semantic_fold_mode,
        workspace_id: workspace.into(),
        route_digest: m.route_digest.clone(),
        budget_digest: m.policy_digest.clone(),
        reduction_digest: m.reduction_policy_digest.clone()?,
        policy_source: string(assembly, "policy_source")?,
        invocation: string(&wire["reduction"], "invocation")?,
        request_source: string(assembly, "request_source")?,
        estimator_revision: v.estimator_revision?,
        calibration_revision: v.calibration_policy_revision?,
        ratio_millis: m.applied_ratio_millis?,
        hard_limit: v.hard_input_limit_units?,
        protocol,
        reserve: number(b, "output_reserve_units")?,
        output_limit: number(b, "output_limit_units"),
    })
}

#[derive(Default)]
struct Task {
    events: Vec<(i64, String, Value, bool)>,
}

struct Sample<'a> {
    sequence: i64,
    active: bool,
    guard: &'a Value,
    metrics: ContextAttemptMetricsV1,
    group: AttemptGroupKey,
}

impl Task {
    fn samples(&self, workspace: &str) -> Vec<Sample<'_>> {
        let mut starts = BTreeMap::<&str, Vec<(i64, &Value)>>::new();
        let mut guards = BTreeMap::<&str, u32>::new();
        for (seq, kind, p, _) in &self.events {
            if let Some(id) = key(p, "attempt_id") {
                match kind.as_str() {
                    START => starts.entry(id).or_default().push((*seq, p)),
                    GUARD => *guards.entry(id).or_default() += 1,
                    _ => (),
                }
            }
        }
        self.events
            .iter()
            .filter(|(_, k, _, _)| k == GUARD)
            .filter_map(|(seq, _, g, active)| {
                let id = key(g, "attempt_id")?;
                let [(start, s)] = starts.get(id)?.as_slice() else {
                    return None;
                };
                if start >= seq || guards.get(id) != Some(&1) || !same_snapshot(s, g) {
                    return None;
                }
                let (view, protocol) = project(g);
                let metrics = extension(g, &view, protocol)?;
                let group = group(workspace, g, &view, protocol?, &metrics)?;
                Some(Sample {
                    sequence: *seq,
                    active: *active,
                    guard: g,
                    metrics,
                    group,
                })
            })
            .collect()
    }

    fn aggregate(&self, workspace: &str, buckets: &mut BTreeMap<AttemptGroupKey, Bucket>) -> u64 {
        let samples = self.samples(workspace);
        let mut classified = 0;
        for s in samples.iter().filter(|s| s.active) {
            let b = buckets.entry(s.group.clone()).or_default();
            classified += 1;
            b.latencies.push(s.metrics.preparation_micros);
            if let Some(reused) = s.metrics.projection_reused {
                b.projections += 1;
                b.reused += u64::from(reused);
            }
            if let Some(saved) = s.metrics.saved_units {
                b.saved += saved;
                b.comparable += 1;
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for (seq, _, error, _) in self.events.iter().filter(|(_, k, e, _)| {
            k == "ProviderErrorClassified"
                && e["category"] == "prompt_too_long"
                && matches!(
                    key(e, "recovery_disposition"),
                    Some("CompactThenRetry" | "Fail")
                )
        }) {
            let Some(s) = samples.iter().find(|s| {
                s.sequence < *seq
                    && !s.metrics.locally_blocked
                    && same(error, s.guard, IDENTITY)
                    && error["route_digest"] == s.metrics.route_digest
            }) else {
                continue;
            };
            if !seen.insert(s.guard["model_call_id"].as_str()) || !s.active {
                continue;
            }
            let b = buckets.get_mut(&s.group).expect("active sample has bucket");
            // The denominator follows the first real overflow, even when
            // the retry budget is already spent. Never borrow a later call's
            // terminal result, including when it shares this task.
            b.overflow += 1;
            if error["recovery_disposition"] == "Fail" {
                continue;
            }
            let mut end = i64::MAX;
            let mut cancelled = false;
            let mut finished = false;
            for (n, k, p, _) in self.events.iter().filter(|(n, _, _, _)| n > seq) {
                if k == START && !same(p, s.guard, &["model_call_id"]) {
                    end = *n;
                    break;
                }
                if let Some(outcome) = task_outcome(k, p) {
                    end = *n;
                    cancelled = outcome == ContextTaskOutcome::Cancelled;
                    break;
                }
                if k == "ReactiveRetryAttemptRecorded"
                    && same(p, s.guard, &["model_call_id"])
                    && p["trigger_attempt_id"] == s.guard["attempt_id"]
                    && p["route_digest"] == s.metrics.route_digest
                    && matches!(
                        key(p, "result_state"),
                        Some("failed" | "exhausted" | "succeeded")
                    )
                {
                    finished = true;
                }
            }
            if cancelled && !finished {
                b.overflow -= 1;
                b.cancelled += 1;
                continue;
            }
            if !finished && end == i64::MAX {
                b.pending += 1;
            }
            let attempts: Vec<_> = self
                .events
                .iter()
                .filter(|(n, k, p, _)| {
                    n > seq && *n < end && k == GUARD && same(p, s.guard, &["model_call_id"])
                })
                .collect();
            let [(_, _, retry, _)] = attempts.as_slice() else {
                continue;
            };
            let Some(r) = samples.iter().find(|r| {
                r.group == s.group && !r.metrics.locally_blocked && same(r.guard, retry, IDENTITY)
            }) else {
                continue;
            };
            if self
                .events
                .iter()
                .any(|(_, k, p, _)| k == "ProviderErrorClassified" && same(p, retry, IDENTITY))
            {
                continue;
            }
            let records: Vec<_> = self
                .events
                .iter()
                .filter(|(n, k, p, _)| {
                    *n > r.sequence
                        && *n < end
                        && k == "ReactiveRetryAttemptRecorded"
                        && p["model_call_id"] == s.guard["model_call_id"]
                })
                .map(|(_, _, p, _)| p)
                .collect();
            if records.len() == 2
                && records[0]["result_state"] == "prepared"
                && records[1]["result_state"] == "succeeded"
                && records.iter().all(|p| {
                    p["trigger_error"] == "prompt_too_long"
                        && p["attempt_no"] == 1
                        && p["trigger_attempt_id"] == s.guard["attempt_id"]
                        && p["retry_attempt_id"] == retry["attempt_id"]
                        && p["route_digest"] == s.metrics.route_digest
                        && p["input_units_before"] == s.guard["estimated_input_units"]
                        && p["input_units_after"] == retry["estimated_input_units"]
                        && number(p, "input_units_before") == r.metrics.before_units
                })
            {
                b.recovered += 1;
            }
        }
        classified
    }
}

/// Workspace is fixed by the store's join. Membership in a half-open window
/// is determined by the guard, not by later error and completion timestamps.
pub fn aggregate_context_attempts<'a>(
    workspace: &str,
    events: impl IntoIterator<Item = (ContextAttemptEvent<'a>, bool)>,
) -> AttemptRollupReport {
    let mut identities = BTreeMap::<(&str, String), String>::new();
    let mut tasks = BTreeMap::<(&str, String), Task>::new();
    let mut unclassified_attempts = 0;
    for (e, active) in events {
        if e.kind == GUARD && active {
            unclassified_attempts += 1
        }
        let Some(p) = parse(&e) else { continue };
        let Some(task) = key(&p, "task_id") else {
            continue;
        };
        if e.kind == "TurnCancelled" && p["session_id"] != e.session_id {
            continue;
        }
        if matches!(e.kind, GUARD | START) {
            if let Some(id) = key(&p, "attempt_id") {
                let owner = identities
                    .entry((e.session_id, id.to_owned()))
                    .or_insert_with(|| task.to_owned());
                if owner != task {
                    owner.clear()
                }
            }
        }
        tasks
            .entry((e.session_id, task.to_owned()))
            .or_default()
            .events
            .push((e.sequence_no, e.kind.into(), p, active));
    }
    let mut buckets = BTreeMap::new();
    for ((session, _), task) in &mut tasks {
        task.events.retain(|(_, k, p, _)| {
            k != GUARD
                || key(p, "attempt_id").is_some_and(|id| {
                    identities
                        .get(&(*session, id.into()))
                        .is_some_and(|owner| !owner.is_empty())
                })
        });
        task.events.sort_by_key(|e| e.0);
        unclassified_attempts -= task.aggregate(workspace, &mut buckets);
    }
    AttemptRollupReport {
        groups: buckets.into_iter().map(|(k, b)| b.finish(k)).collect(),
        unclassified_attempts,
    }
}
