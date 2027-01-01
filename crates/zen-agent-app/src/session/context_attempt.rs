use super::{
    context_planning::preparation::{PreparedProviderAttempt, TOOL_USE_EXACT_NAME_NOTE},
    workflow::replay::SessionPromptContext,
};
use crate::AttemptCalibration;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use zen_agent_context::{
    context_planning::{
        candidate::{message_origins, source_render_rank, ContextPlanningSeed},
        estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimator},
    },
    workflow::frontier::{
        can_correct_constraint, correction_target, is_constraint_quote, is_verified_guard_fact,
    },
};
use zen_agent_domain::{
    ConstraintCoverage, ContextAttemptMetricsV1 as Metrics, ContextDecisionKind,
    ContextPlanningRuntimeMode, ContextReductionPolicy, FrontierProjectionPayloadV1 as Projection,
    ModelMessage, ModelMessageRole, RuntimeEventKind, SessionId, SourceSequenceRange,
    UserPromptSubmittedPayload,
};
use zen_agent_ports::ModelRouteDescriptor;

// Preserve scalar costs and only the names that can change on route rebind.
// Keep all content and hashes out of debug output and the public view.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct AttemptBaseline {
    units: Option<u32>,
    has_tool_note: bool,
    names: Arc<BTreeMap<String, u32>>,
    projection: Option<[u8; 32]>,
    committed: Option<[u8; 32]>,
    required: Option<BTreeSet<String>>,
    policy: String,
}

impl std::fmt::Debug for AttemptBaseline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AttemptBaseline")
    }
}

const MARKER: &str = "ZEN_AGENT_DETERMINISTIC_FRONTIER_V1";

fn projection_keys(session: &SessionId, p: &Projection) -> Option<BTreeMap<String, Option<i64>>> {
    p.validate().ok()?;
    if p.source_first_sequence_no != 1 || p.legacy_prefix().is_some() {
        return None;
    }
    let mut keys = BTreeMap::new();
    for f in &p.summary.constraints {
        if is_verified_guard_fact(f) {
            continue;
        }
        if f.source_range.start != f.source_range.end
            || f.stable_key != Projection::constraint_key(session, &f.value)
        {
            return None;
        }
        let raw: String = serde_json::from_str(f.value.strip_prefix("User quotation: ")?).ok()?;
        if !is_constraint_quote(&raw)
            || quote(&raw)? != f.value
            || keys
                .insert(
                    f.stable_key.clone(),
                    can_correct_constraint(&f.value).then_some(f.source_range.start),
                )
                .is_some()
        {
            return None;
        }
    }
    Some(keys)
}

fn quote(s: &str) -> Option<String> {
    Some(format!(
        "User quotation: {}",
        serde_json::to_string(s.trim()).ok()?
    ))
}

fn required(
    session: &SessionId,
    context: &SessionPromptContext,
    current_input: Option<&str>,
) -> Option<BTreeSet<String>> {
    if context.projection_source == "degraded" {
        return None;
    }
    let mut rules = BTreeMap::new();
    if let Some(block) = &context.compressed_block {
        use zen_agent_context::workflow::replay_projection::{
            ReplayProjectionDecodeStatus, ReplayProjectionPayload,
        };
        let invocation = context.frontier_invocation.as_ref()?;
        let ReplayProjectionDecodeStatus::Decoded {
            payload: ReplayProjectionPayload::DeterministicFrontierJson(p),
            ..
        } = &invocation.projection
        else {
            return None;
        };
        let raw = block.strip_prefix("ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n")?;
        if !context.used_persisted_projection
            || invocation.session_id != *session
            || context.through_sequence_no != Some(p.source_last_sequence_no)
            || context.source_event_count != p.source_event_count
            || serde_json::to_string(p).ok()? != raw
        {
            return None;
        }
        rules = projection_keys(session, p)?;
    } else if context.used_persisted_projection
        || context.through_sequence_no.is_some_and(|n| n > 0)
    {
        return None;
    }
    let mut prior = context.through_sequence_no.unwrap_or_default();
    for e in &context.replay_events {
        if e.session_id != *session || e.sequence_no <= prior {
            return None;
        }
        prior = e.sequence_no;
        if e.event_kind != RuntimeEventKind::UserPromptSubmitted {
            continue;
        }
        let p: UserPromptSubmittedPayload = serde_json::from_str(&e.payload_json).ok()?;
        if is_constraint_quote(&p.prompt_text) {
            let value = quote(&p.prompt_text)?;
            if let Some(target) = correction_target(&value).filter(|n| *n < prior) {
                rules.retain(|_, n| *n != Some(target));
            }
            let key = Projection::constraint_key(session, &value);
            rules.insert(key, can_correct_constraint(&value).then_some(prior));
        }
    }
    // Replaying old User messages would reinstate corrected constraints.
    // Only the current submission is additional to the frozen replay.
    if let Some(text) = current_input.filter(|s| is_constraint_quote(s)) {
        let value = quote(text)?;
        if let Some(target) = correction_target(&value).filter(|n| *n <= context.latest_sequence_no)
        {
            rules.retain(|_, n| *n != Some(target));
        }
        rules.insert(Projection::constraint_key(session, &value), None);
    }
    Some(rules.into_keys().collect())
}

impl AttemptBaseline {
    pub(crate) fn capture(
        session: &SessionId,
        context: &SessionPromptContext,
        messages: &[ModelMessage],
        current_input: Option<&str>,
        policy: &ContextReductionPolicy,
    ) -> Self {
        let mut names = BTreeMap::<String, u32>::new();
        let units = messages.iter().try_fold(0u32, |sum, message| {
            for name in message
                .tool_calls
                .iter()
                .map(|c| &c.tool_name)
                .chain(&message.tool_name)
            {
                let count = names.entry(name.clone()).or_default();
                *count = count.checked_add(1)?;
            }
            sum.checked_add(CharFallbackContextUnitEstimator.estimate_message(message))
        });
        Self {
            units,
            has_tool_note: messages
                .iter()
                .any(|m| m.content.contains(TOOL_USE_EXACT_NAME_NOTE)),
            names: Arc::new(names),
            committed: None,
            projection: context
                .compressed_block
                .as_ref()
                .map(|s| Sha256::digest(s.as_bytes()).into()),
            required: required(session, context, current_input),
            policy: format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(policy).unwrap_or_default())
            ),
        }
    }

    pub(crate) fn bind_committed(&mut self, messages: &[ModelMessage]) {
        self.committed = messages
            .iter()
            .find(|m| {
                m.role == ModelMessageRole::System
                    && m.content
                        .starts_with("ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n")
            })
            .map(|m| Sha256::digest(m.content.as_bytes()).into());
    }

    pub(crate) fn include_wakeup(&mut self, block: &str) {
        self.units = self
            .units
            .and_then(|n| n.checked_add(CharFallbackContextUnitEstimator.estimate_text(block)));
        self.has_tool_note |= block.contains(TOOL_USE_EXACT_NAME_NOTE);
    }

    pub(crate) fn before(
        &self,
        prepared: &PreparedProviderAttempt,
        research: Option<&str>,
        ratio: u32,
    ) -> Option<u32> {
        let estimator = CharFallbackContextUnitEstimator;
        if estimator.revision() != prepared.estimate.estimator_revision {
            return None;
        }
        let mut units = self.units?;
        let mut owners = BTreeSet::new();
        for (name, count) in self.names.iter() {
            let wire = prepared.tool_name_projection.wire_for_history(name);
            units = units
                .checked_sub(estimator.estimate_text(name).checked_mul(*count)?)?
                .checked_add(estimator.estimate_text(&wire).checked_mul(*count)?)?;
            if !owners.insert(wire) {
                return None;
            }
        }
        if !prepared.request.tools.is_empty() && !self.has_tool_note {
            units = units.checked_add(estimator.estimate_text(TOOL_USE_EXACT_NAME_NOTE))?;
        }
        if let Some(prompt) = research {
            units = units.checked_add(estimator.estimate_text(prompt))?
        }
        scale(units, ratio)?
            .checked_add(prepared.estimate.tool_schema_units)?
            .checked_add(prepared.estimate.protocol_overhead_units)
    }

    fn coverage(
        &self,
        session: &SessionId,
        messages: &[ModelMessage],
        committed: Option<i64>,
    ) -> Option<(ConstraintCoverage, Option<SourceSequenceRange>)> {
        let required = self.required.as_ref()?;
        let mut verified = BTreeSet::new();
        let mut reused = None;
        let mut found = false;
        for m in messages {
            if m.role == ModelMessageRole::User && is_constraint_quote(&m.content) {
                verified.insert(Projection::constraint_key(session, &quote(&m.content)?));
            }
            if m.role != ModelMessageRole::System {
                continue;
            }
            // The renderer concatenates ordered sections without a separator.
            // Decode a single value and compare its exact bytes with the
            // validated persisted block or the just-committed dispatch.
            if let Some((_, tail)) = m
                .content
                .split_once("ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n")
            {
                if found || tail.contains("ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n") {
                    return None;
                }
                found = true;
                let mut stream = serde_json::Deserializer::from_str(tail).into_iter::<Projection>();
                let p = stream.next()?.ok()?;
                let raw = tail.get(..stream.byte_offset())?;
                if serde_json::to_string(&p).ok()? != raw {
                    return None;
                }
                let digest: [u8; 32] = Sha256::digest(format!("{MARKER}\n{raw}").as_bytes()).into();
                if Some(digest) == self.projection {
                    reused = Some(
                        SourceSequenceRange::new(
                            p.source_first_sequence_no,
                            p.source_last_sequence_no,
                        )
                        .ok()?,
                    );
                } else if committed != Some(p.source_last_sequence_no)
                    || self.committed != Some(digest)
                {
                    return None;
                }
                verified.extend(projection_keys(session, &p)?.into_keys());
            }
        }
        Some((
            ConstraintCoverage {
                required: u32::try_from(required.len()).ok()?,
                verified: u32::try_from(required.intersection(&verified).count()).ok()?,
            },
            reused,
        ))
    }
}

pub(crate) fn ratio(calibration: AttemptCalibration) -> u32 {
    match calibration {
        AttemptCalibration::Production {
            effective_ratio_millis,
        } => effective_ratio_millis.max(1000),
        _ => 1000,
    }
}

fn scale(n: u32, r: u32) -> Option<u32> {
    u32::try_from((u64::from(n) * u64::from(r)).div_ceil(1000)).ok()
}

fn sources(
    p: &PreparedProviderAttempt,
    seed: &ContextPlanningSeed,
    r: u32,
) -> Option<BTreeMap<String, u32>> {
    let mut map = BTreeMap::<String, u32>::new();
    let mut raw = 0u32;
    let mut add = |kind: &str, n: u32| -> Option<()> {
        let next = raw.checked_add(n)?;
        let diff = scale(next, r)?.checked_sub(scale(raw, r)?)?;
        *map.entry(kind.to_owned()).or_default() += diff;
        raw = next;
        Some(())
    };
    let messages = &p.request.messages;
    let mut sections = Vec::new();
    if p.request_source == ContextPlanningRuntimeMode::Planned {
        let mut ordered = p
            .shadow_trace
            .plan
            .as_ref()?
            .selected
            .iter()
            .filter(|i| i.candidate_id.as_str().starts_with("section:"))
            .collect::<Vec<_>>();
        ordered.sort_by_key(|i| {
            (
                source_render_rank(i.source),
                i.render_order,
                &i.candidate_id,
            )
        });
        sections.extend(
            ordered
                .into_iter()
                .map(|i| (i.source, i.rendered_content.as_str())),
        );
    } else {
        sections.extend(
            seed.candidates
                .iter()
                .filter(|i| i.id.as_str().starts_with("section:"))
                .map(|i| (i.source, i.content.as_str())),
        );
    }
    // Only charge merged sections when their complete render matches the wire.
    let matches_sections = |content: &str| {
        !content.is_empty()
            && sections
                .iter()
                .try_fold(content, |rest, (_, part)| rest.strip_prefix(*part))
                == Some("")
    };
    let estimator = CharFallbackContextUnitEstimator;
    let mut attributed = false;
    for m in messages
        .iter()
        .filter(|m| m.role == ModelMessageRole::System)
    {
        if !attributed && matches_sections(&m.content) {
            attributed = true;
            let mut chars = 0usize;
            for (source, text) in &sections {
                let next = chars.checked_add(text.chars().count())?;
                add(
                    source.canonical_name(),
                    u32::try_from(next.div_ceil(4) - chars.div_ceil(4)).ok()?,
                )?;
                chars = next;
            }
        } else {
            let kind = if m.content == TOOL_USE_EXACT_NAME_NOTE {
                "system"
            } else {
                "unattributed"
            };
            add(kind, estimator.estimate_message(m))?;
        }
    }
    for (index, source, _) in message_origins(messages) {
        add(
            source.canonical_name(),
            estimator.estimate_message(&messages[index]),
        )?;
    }
    if raw != p.raw_estimate.message_units || scale(raw, r)? != p.estimate.message_units {
        return None;
    }
    map.entry("unattributed".into()).or_default();
    map.insert("protocol".into(), p.estimate.protocol_overhead_units);
    map.insert("tool_schema".into(), p.estimate.tool_schema_units);
    Some(map)
}

pub(crate) fn metrics(
    route: &ModelRouteDescriptor,
    policy_digest: String,
    started: std::time::Instant,
) -> Metrics {
    Metrics {
        schema_revision: 1,
        route_digest: zen_agent_domain::context_route_digest(
            &route.route_id,
            &route.provider,
            &route.model,
        ),
        policy_digest,
        reduction_policy_digest: None,
        semantic_fold_evaluated: None,
        preparation_micros: u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
        projection_reused: None,
        source_units: None,
        drop_reasons: BTreeMap::new(),
        constraint_coverage: None,
        before_units: None,
        saved_units: None,
        applied_ratio_millis: None,
        locally_blocked: true,
    }
}

pub(crate) fn measure(
    m: &mut Metrics,
    session: &SessionId,
    base: &super::context_evidence::AttemptEvidenceBase,
    p: &PreparedProviderAttempt,
    seed: &ContextPlanningSeed,
    r: u32,
    before: Option<u32>,
    reactive: bool,
) -> Option<SourceSequenceRange> {
    let mut reused_range = None;
    m.applied_ratio_millis = Some(r);
    m.semantic_fold_evaluated = base.control.as_ref().map(|c| {
        matches!(
            c.frontier.semantic_fold,
            zen_agent_domain::SemanticFoldEvaluation::Evaluated { .. }
        )
    });
    m.reduction_policy_digest = base.baseline.as_ref().map(|b| b.policy.clone());
    if !m.locally_blocked {
        m.source_units = sources(p, seed, r);
        m.before_units = before;
        m.saved_units = before.map(|n| i64::from(n) - i64::from(p.estimate.total_input_units));
        if let Some(b) = &base.baseline {
            let committed = base
                .control
                .as_ref()
                .and_then(|c| c.frontier.projection_through_sequence_no);
            if let Some((coverage, reused)) = b.coverage(session, &p.request.messages, committed) {
                m.constraint_coverage = Some(coverage);
                m.projection_reused = Some(reused.is_some());
                reused_range = reused;
            }
        }
    }
    m.drop_reasons.clone_from(&base.drops);
    if reactive {
        m.drop_reasons.insert("reactive_compaction".into(), 1);
    }
    if p.request_source == ContextPlanningRuntimeMode::Planned {
        if let Some(plan) = &p.shadow_trace.plan {
            let mut decisions = BTreeMap::new();
            for d in &plan.decisions {
                decisions.insert(&d.candidate_id, d);
            }
            for d in decisions.values().filter(|d| {
                matches!(
                    d.kind,
                    ContextDecisionKind::Dropped
                        | ContextDecisionKind::Trimmed
                        | ContextDecisionKind::Rejected
                )
            }) {
                let code = d.reason.canonical_name();
                if zen_agent_domain::context_drop_reason(code) {
                    *m.drop_reasons.entry(code.into()).or_default() += 1;
                }
            }
        }
    }
    reused_range
}

pub(crate) fn encode_route(
    payload: &impl serde::Serialize,
    attempt: &zen_agent_ports::ModelAttemptContext,
) -> serde_json::Result<String> {
    #[derive(serde::Serialize)]
    struct Routed<'a, T> {
        #[serde(flatten)]
        payload: &'a T,
        route_digest: String,
        model_call_id: &'a str,
    }
    let route = &attempt.route;
    serde_json::to_string(&Routed {
        payload,
        route_digest: zen_agent_domain::context_route_digest(
            &route.route_id,
            &route.provider,
            &route.model,
        ),
        model_call_id: &attempt.identity.model_call_id,
    })
    .or_else(|_| serde_json::to_string(payload))
}

pub(crate) fn encode(
    payload: &impl serde::Serialize,
    metrics: &Metrics,
) -> serde_json::Result<String> {
    #[derive(serde::Serialize)]
    struct Extended<'a, T> {
        #[serde(flatten)]
        payload: &'a T,
        context_attempt_metrics_v1: &'a Metrics,
    }
    serde_json::to_string(&Extended {
        payload,
        context_attempt_metrics_v1: metrics,
    })
    .or_else(|_| serde_json::to_string(payload))
}

#[test]
fn review_guard_fact_requires_canonical_shape_and_single_source() {
    use zen_agent_domain::{DeterministicFoldSummaryV1, FrontierFact, SourceSequenceRange};
    let session = SessionId(uuid::Uuid::new_v4());
    let mut p = Projection {
        schema_version: 1,
        source_first_sequence_no: 1,
        source_last_sequence_no: 2,
        source_event_count: 2,
        summary: DeterministicFoldSummaryV1::empty(),
    };
    p.summary.constraints.push(FrontierFact {
        stable_key: "shareable.constraints.contextfinalguardevaluated".into(),
        value: "{}".into(),
        source_range: SourceSequenceRange::new(1, 1).unwrap(),
    });
    assert!(projection_keys(&session, &p).is_none());
    p.summary.constraints[0].value=r#"{"state":"safe","reason":"within_hard_limit","estimated_input_units":1,"hard_input_limit_units":2}"#.into();
    assert!(projection_keys(&session, &p).unwrap().is_empty());
    p.summary.constraints[0].source_range.end = 2;
    assert!(projection_keys(&session, &p).is_none());
}
