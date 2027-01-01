//! Read-only measurements. The extension is a sibling of frozen V2. Neither
//! event payloads nor the internal comparability key are part of the view.
mod rollup;
use crate::{parse_persisted_wire_v2, ContextDecisionReason, PersistedWireEvidenceV2};
pub use rollup::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConstraintCoverage {
    pub verified: u32,
    pub required: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextAttemptMetricsV1 {
    pub schema_revision: u16,
    pub route_digest: String,
    pub policy_digest: String,
    pub reduction_policy_digest: Option<String>,
    /// Frozen V2 omits the semantic section for a known NotEvaluated.
    pub semantic_fold_evaluated: Option<bool>,
    pub preparation_micros: u64,
    pub projection_reused: Option<bool>,
    pub source_units: Option<BTreeMap<String, u32>>,
    pub drop_reasons: BTreeMap<String, u32>,
    pub constraint_coverage: Option<ConstraintCoverage>,
    pub before_units: Option<u32>,
    pub saved_units: Option<i64>,
    pub applied_ratio_millis: Option<u32>,
    pub locally_blocked: bool,
}

pub fn context_route_digest(route_id: &str, provider: &str, model: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for s in [route_id, provider, model] {
        h.update((s.len() as u64).to_be_bytes());
        h.update(s.as_bytes());
    }
    format!("{:x}", h.finalize())
}

pub fn context_drop_reason(code: &str) -> bool {
    matches!(
        code,
        "low_priority_trimmed"
            | "section_cap_exceeded"
            | "skill.required_context_exceeds_budget"
            | "reactive_compaction"
            | "history_removed"
    ) || ContextDecisionReason::ALL.iter().any(|reason| {
        reason.canonical_name() == code && *reason != ContextDecisionReason::RequiredCandidate
    })
}

fn digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

impl ContextAttemptMetricsV1 {
    fn valid(&self, view: &ContextAttemptView, protocol: Option<u32>) -> bool {
        if self.schema_revision != 1
            || !digest(&self.route_digest)
            || !digest(&self.policy_digest)
            || self
                .reduction_policy_digest
                .as_ref()
                .is_some_and(|d| !digest(d))
            || self
                .drop_reasons
                .iter()
                .any(|(k, n)| !context_drop_reason(k) || *n == 0)
            || self
                .constraint_coverage
                .is_some_and(|v| v.verified > v.required)
            || self.saved_units
                != self
                    .before_units
                    .zip(view.estimated_input_units)
                    .map(|(a, b)| i64::from(a) - i64::from(b))
            || self
                .applied_ratio_millis
                .is_some_and(|n| !(1000..=4000).contains(&n))
        {
            return false;
        }
        let Some(s) = &self.source_units else {
            return self.locally_blocked
                && self.before_units.is_none()
                && self.constraint_coverage.is_none();
        };
        protocol.is_some()
            && s.get("protocol").copied() == protocol
            && s.contains_key("unattributed")
            && s.contains_key("tool_schema")
            && s.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "protocol"
                        | "unattributed"
                        | "system"
                        | "tool_schema"
                        | "profile"
                        | "skill"
                        | "memory"
                        | "knowledge"
                        | "session_projection"
                        | "replay"
                        | "current_user"
                        | "active_tool_chain"
                )
            })
            && view.estimated_input_units.is_some()
            && s.values().try_fold(0u32, |n, x| n.checked_add(*x)) == view.estimated_input_units
    }
}

#[derive(Clone, Debug, Serialize, Default, PartialEq, Eq)]
pub struct ContextDropCount {
    pub reason: String,
    pub count: u32,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContextTaskOutcome {
    Completed,
    Failed,
    Cancelled,
}

fn task_outcome(kind: &str, p: &Value) -> Option<ContextTaskOutcome> {
    use ContextTaskOutcome::*;
    match kind {
        "TurnCancelled" => Some(Cancelled),
        "AssistantTurnFailed" | "AssistantTurnInterrupted" => Some(Failed),
        "TaskStateChanged" => match key(p, "to_state")?.to_ascii_uppercase().as_str() {
            "CANCELLED" | "CANCELED" => Some(Cancelled),
            "FAILED" | "INTERRUPTED" => Some(Failed),
            "COMPLETED" => Some(Completed),
            _ => None,
        },
        _ => None,
    }
}

#[derive(Clone, Debug, Serialize, Default, PartialEq, Eq)]
pub struct ContextAttemptView {
    /// An outcome of the enclosing task, never proof of provider success.
    pub task_outcome: Option<ContextTaskOutcome>,
    pub raw_estimated_input_units: Option<u32>,
    pub estimated_input_units: Option<u32>,
    pub calibrated_input_units: Option<u32>,
    pub actual_input_tokens: Option<u32>,
    pub hard_input_limit_units: Option<u32>,
    pub estimator_revision: Option<u16>,
    pub calibration_policy_revision: Option<u16>,
    pub applied_ratio_millis: Option<u32>,
    pub source_units: Option<BTreeMap<String, u32>>,
    pub drop_reasons: Vec<ContextDropCount>,
    pub saved_units: Option<i64>,
    pub constraint_coverage: Option<ConstraintCoverage>,
    pub preparation_micros: Option<u64>,
    pub projection_reused: Option<bool>,
    pub locally_blocked: Option<bool>,
}

impl ContextAttemptView {
    pub fn is_complete(&self) -> bool {
        self.actual_input_tokens.is_some()
            && self.raw_estimated_input_units.is_some()
            && self.estimated_input_units.is_some()
            && self.hard_input_limit_units.is_some()
            && self.source_units.is_some()
            && self.saved_units.is_some()
            && self.constraint_coverage.is_some()
            && self.projection_reused.is_some()
            && self.calibrated_input_units.is_some()
            && self.estimator_revision.is_some()
            && self.calibration_policy_revision.is_some()
    }
}

#[derive(Clone, Copy)]
pub struct ContextAttemptEvent<'a> {
    pub session_id: &'a str,
    pub sequence_no: i64,
    pub kind: &'a str,
    pub payload_json: &'a str,
}

fn parse(row: &ContextAttemptEvent<'_>) -> Option<Value> {
    (row.payload_json.len() <= 131072)
        .then(|| serde_json::from_str(row.payload_json).ok())
        .flatten()
}

fn key<'a>(p: &'a Value, id: &str) -> Option<&'a str> {
    p.get(id)?
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 512)
}

fn same(a: &Value, b: &Value, fields: &[&str]) -> bool {
    fields
        .iter()
        .all(|f| key(a, f).is_some() && key(a, f) == key(b, f))
}

fn same_snapshot(s: &Value, g: &Value) -> bool {
    same(s, g, IDENTITY)
        && ["route_id", "route_digest"]
            .iter()
            .all(|k| (s.get(*k).is_none() && g.get(*k).is_none()) || same(s, g, &[*k]))
        && s["context_control_evidence_v2"] == g["context_control_evidence_v2"]
        && s["context_attempt_metrics_v1"] == g["context_attempt_metrics_v1"]
}

fn consistent_route(p: &Value, expected: &str) -> bool {
    (p.get("route_digest").is_none() || key(p, "route_digest") == Some(expected))
        && (p.get("route_id").is_none()
            || key(p, "route_id")
                .zip(key(p, "provider"))
                .zip(key(p, "model"))
                .is_some_and(|((id, provider), model)| {
                    context_route_digest(id, provider, model) == expected
                }))
}

fn usage_matches(u: &Value, g: &Value, m: Option<&ContextAttemptMetricsV1>) -> bool {
    if !same(u, g, &["provider", "model"]) {
        return false;
    }
    if let Some(m) = m {
        return same(u, g, &["model_call_id"])
            && key(u, "route_digest") == Some(&m.route_digest)
            && consistent_route(u, &m.route_digest);
    }
    // Legacy usage lacks the two extension keys. Never ignore supplied conflicts.
    (u.get("model_call_id").is_none() || same(u, g, &["model_call_id"]))
        && (u.get("route_id").is_none() || same(u, g, &["route_id"]))
        && (u.get("route_digest").is_none() || same(u, g, &["route_digest"]))
}

fn number(p: &Value, id: &str) -> Option<u32> {
    u32::try_from(p[id].as_u64()?).ok()
}

fn project(guard: &Value) -> (ContextAttemptView, Option<u32>) {
    let mut v = ContextAttemptView::default();
    let limit = number(guard, "hard_input_limit_units").filter(|n| *n > 0);
    if limit.is_none() || guard["reason"] == "envelope_invalid" {
        v.locally_blocked = (guard["provider_call_allowed"] == false).then_some(true);
        return (v, None);
    }
    v.hard_input_limit_units = limit;
    v.estimated_input_units = number(guard, "estimated_input_units");
    v.locally_blocked = guard["provider_call_allowed"].as_bool().map(|b| !b);
    let PersistedWireEvidenceV2::Valid(wire) =
        parse_persisted_wire_v2(guard.get("context_control_evidence_v2"))
    else {
        return (v, None);
    };
    let Some(b) = wire.budget else {
        return (v, None);
    };
    if b.final_guard_evaluation.as_deref() != Some("evaluated")
        || b.hard_input_limit_units != limit
        || b.effective_estimated_input_units != v.estimated_input_units
        || b.provider_call_allowed != guard["provider_call_allowed"].as_bool()
        || b.final_guard_state.as_deref() != key(guard, "state")
        || b.final_guard_reason.as_deref() != key(guard, "reason")
    {
        return (ContextAttemptView::default(), None);
    }
    v.raw_estimated_input_units = b.raw_estimated_input_units;
    v.estimator_revision = b.estimator_revision;
    if let Some(c) = wire
        .calibration
        .filter(|c| c.evaluation.as_deref() == Some("evaluated"))
    {
        if c.provider_id.as_deref() != key(guard, "provider")
            || c.model_id.as_deref() != key(guard, "model")
            || c.estimator_revision != v.estimator_revision
            || c.raw_estimated_input_units != v.raw_estimated_input_units
        {
            return (ContextAttemptView::default(), None);
        }
        v.calibrated_input_units = c.effective_estimated_input_units;
        v.calibration_policy_revision = c.policy_revision;
        v.applied_ratio_millis = match c.production_path.as_deref() {
            Some("calibrated") => c.effective_ratio_millis,
            Some("cold") => Some(1000),
            _ => None,
        };
    }
    (v, b.protocol_overhead_units)
}

const IDENTITY: &[&str] = &[
    "task_id",
    "attempt_id",
    "model_call_id",
    "provider",
    "model",
];
const GUARD: &str = "ContextFinalGuardEvaluated";
const START: &str = "ModelCallStarted";
const USAGE: &str = "ProviderUsageRecorded";

/// Supply the latest attempt anchor plus all candidate guards, starts and
/// usages for its ID (including duplicates). A truncated search must set
/// complete=false, never infer uniqueness from a suffix of the log.
pub fn latest_context_attempt(
    session: &str,
    rows: &[ContextAttemptEvent<'_>],
    complete: bool,
) -> Option<ContextAttemptView> {
    let anchor = rows
        .iter()
        .filter(|r| r.session_id == session && matches!(r.kind, GUARD | START))
        .max_by_key(|r| r.sequence_no)?;
    if anchor.kind != GUARD || session.trim().is_empty() {
        return None;
    }
    if rows.iter().any(|r| {
        r.session_id == session && r.sequence_no == anchor.sequence_no && !std::ptr::eq(r, anchor)
    }) {
        return None;
    }
    let g = parse(anchor)?;
    if !g.is_object()
        || number(&g, "hard_input_limit_units").is_none()
        || number(&g, "estimated_input_units").is_none()
    {
        return None;
    }
    let (mut view, protocol) = project(&g);
    let Some(id) = key(&g, "attempt_id") else {
        return Some(view);
    };
    if !complete || !same(&g, &g, IDENTITY) {
        return Some(view);
    }
    for row in rows.iter().filter(|r| {
        r.session_id == session
            && r.sequence_no > anchor.sequence_no
            && matches!(
                r.kind,
                "TaskStateChanged"
                    | "TurnCancelled"
                    | "AssistantTurnFailed"
                    | "AssistantTurnInterrupted"
            )
    }) {
        let Some(p) = parse(row) else {
            view.task_outcome = None;
            break;
        };
        if same(&p, &g, &["task_id"]) && (row.kind != "TurnCancelled" || p["session_id"] == session)
        {
            if let Some(outcome) = task_outcome(row.kind, &p) {
                if view.task_outcome.is_some_and(|prev| prev != outcome) {
                    view.task_outcome = None;
                    break;
                }
                view.task_outcome = Some(outcome);
            }
        }
    }
    let mut start = None;
    let mut usage = None;
    let mut ambiguous_usage = false;
    for row in rows
        .iter()
        .filter(|r| r.session_id == session && matches!(r.kind, START | GUARD | USAGE))
    {
        let Some(p) = parse(row) else {
            if row.kind == USAGE {
                ambiguous_usage = true;
                continue;
            }
            return Some(view);
        };
        if row.kind == USAGE {
            if key(&p, "invocation_id") == Some(id) {
                if key(&p, "task_id") != key(&g, "task_id") {
                    ambiguous_usage = true
                }
                if usage.replace((row.sequence_no, p)).is_some() {
                    ambiguous_usage = true
                }
            }
        } else if key(&p, "attempt_id") == Some(id) {
            if key(&p, "task_id") != key(&g, "task_id") {
                return Some(view);
            }
            if row.kind == GUARD {
                if !std::ptr::eq(row, anchor) {
                    return Some(view);
                }
            } else if row.sequence_no >= anchor.sequence_no
                || !same_snapshot(&p, &g)
                || start.replace(p).is_some()
            {
                return Some(view);
            }
        }
    }
    let allowed = g["provider_call_allowed"] == true;
    if allowed && start.is_none() {
        return Some(view);
    }
    let ext = extension(&g, &view, protocol);
    if g.get("context_attempt_metrics_v1").is_some() && ext.is_none() {
        return Some(view);
    }
    if let Some(m) = &ext {
        view.source_units = m.source_units.clone();
        view.constraint_coverage = m.constraint_coverage;
        view.projection_reused = m.projection_reused;
        view.saved_units = m.saved_units;
        view.preparation_micros = Some(m.preparation_micros);
        view.applied_ratio_millis = m.applied_ratio_millis;
        view.locally_blocked = Some(m.locally_blocked);
        view.drop_reasons = m
            .drop_reasons
            .iter()
            .map(|(reason, &count)| ContextDropCount {
                reason: reason.clone(),
                count,
            })
            .collect();
    }
    if let Some((seq, u)) = usage {
        if !ambiguous_usage
            && allowed
            && view.locally_blocked == Some(false)
            && seq > anchor.sequence_no
            && usage_matches(&u, &g, ext.as_ref())
            && (u["estimator_revision"].is_null()
                || number(&u, "estimator_revision")
                    .is_some_and(|r| Some(r) == view.estimator_revision.map(u32::from)))
            && (u["policy_digest"].is_null()
                || ext
                    .as_ref()
                    .is_none_or(|m| u["policy_digest"] == m.policy_digest))
            && (u["estimated_input_units"].is_null()
                || number(&u, "estimated_input_units").is_some_and(|n| {
                    protocol
                        .and_then(|p| p.checked_add(n))
                        .is_some_and(|raw| Some(raw) == view.raw_estimated_input_units)
                }))
        {
            view.actual_input_tokens = number(&u, "input_tokens");
        }
    }
    Some(view)
}

fn extension(
    g: &Value,
    v: &ContextAttemptView,
    protocol: Option<u32>,
) -> Option<ContextAttemptMetricsV1> {
    let mut m: ContextAttemptMetricsV1 =
        serde_json::from_value(g.get("context_attempt_metrics_v1")?.clone()).ok()?;
    if !consistent_route(g, &m.route_digest) {
        return None;
    }
    // A blocked candidate was never sent, even if an earlier writer
    // attached its proposed savings and attribution to the event.
    if m.locally_blocked {
        m.source_units = None;
        m.before_units = None;
        m.saved_units = None;
        m.constraint_coverage = None;
        m.projection_reused = None;
    }
    (m.valid(v, protocol)
        && (m.locally_blocked || g["provider_call_allowed"] == true)
        && v.applied_ratio_millis
            .is_none_or(|r| m.applied_ratio_millis == Some(r)))
    .then_some(m)
}
