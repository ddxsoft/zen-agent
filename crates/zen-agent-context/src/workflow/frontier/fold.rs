use std::collections::BTreeMap;

use zen_agent_domain::{
    DeterministicFoldSummaryV1, FrontierBaseIdentity, FrontierFact, FrontierFactSection,
    FrontierFactSeed, FrontierFactSourceKind, FrontierPlanningPolicy, FrontierProjectionInput,
    FrontierProjectionPayloadV1, FrontierSkipReason, SourceSequenceRange,
    FRONTIER_SUMMARY_SCHEMA_VERSION,
};

use crate::context_planning::estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimator};

#[derive(Debug, Clone)]
#[doc(hidden)]
pub struct FrontierFoldInput {
    pub base_identity: FrontierBaseIdentity,
    pub base: FrontierProjectionInput,
    pub selected_range: SourceSequenceRange,
    pub selected_event_count: usize,
    pub facts: Vec<FrontierFactSeed>,
    pub policy: FrontierPlanningPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[doc(hidden)]
pub struct FrontierFoldOutput {
    pub payload: FrontierProjectionPayloadV1,
    pub encoded_projection: String,
    pub delta_bytes: usize,
    pub delta_units: u32,
    pub projection_bytes: usize,
    pub projection_units: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[doc(hidden)]
pub struct FrontierFoldError {
    pub reason: FrontierSkipReason,
}

impl std::fmt::Display for FrontierFoldError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.reason.as_str())
    }
}

impl std::error::Error for FrontierFoldError {}

#[doc(hidden)]
pub fn fold_frontier_summary(
    input: FrontierFoldInput,
) -> Result<FrontierFoldOutput, FrontierFoldError> {
    let estimator = CharFallbackContextUnitEstimator;
    fold_frontier_summary_with_estimator(input, &estimator)
}

fn fold_frontier_summary_with_estimator(
    input: FrontierFoldInput,
    estimator: &dyn ContextUnitEstimator,
) -> Result<FrontierFoldOutput, FrontierFoldError> {
    input.base_identity.validate().map_err(|_| schema_error())?;
    input
        .selected_range
        .validate()
        .map_err(|_| schema_error())?;
    if input.selected_event_count == 0
        || input
            .base_identity
            .next_sequence_no()
            .map_err(|_| schema_error())?
            != input.selected_range.start
        || inclusive_count(input.selected_range).ok() != Some(input.selected_event_count)
    {
        return Err(schema_error());
    }

    let mut base =
        normalize_projection_input(&input.base_identity, input.base, input.policy, estimator)?;
    // Renderer citations describe one selected range only. A later transition
    // can supersede their referents, so never merge an old citation index.
    base.summary
        .durable_references
        .retain(|fact| fact.stable_key != "semantic_fold_summary.v1");
    let delta_summary = merge_fact_seeds(
        input.facts,
        input.selected_range,
        &mut base.summary,
        input.base_identity.session_workspace().0,
    )?;
    let delta_json = serde_json::to_string(&delta_summary).map_err(|_| schema_error())?;
    let delta_units = estimator.estimate_text(&delta_json);
    if delta_json.len() > input.policy.max_fold_delta_bytes()
        || delta_units > input.policy.max_fold_delta_units()
    {
        return Err(FrontierFoldError {
            reason: FrontierSkipReason::SummaryBudgetExceeded,
        });
    }

    let merged = merge_summaries(base.summary, delta_summary);
    let payload = FrontierProjectionPayloadV1 {
        schema_version: FRONTIER_SUMMARY_SCHEMA_VERSION,
        source_first_sequence_no: base
            .source_first_sequence_no
            .unwrap_or(input.selected_range.start),
        source_last_sequence_no: input.selected_range.end,
        source_event_count: base
            .source_event_count
            .checked_add(input.selected_event_count)
            .ok_or_else(schema_error)?,
        summary: merged,
    };
    payload.validate().map_err(|_| schema_error())?;
    let encoded_projection = serde_json::to_string(&payload).map_err(|_| schema_error())?;
    let projection_units = estimator.estimate_text(&encoded_projection);
    if encoded_projection.len() > input.policy.max_projection_bytes()
        || projection_units > input.policy.max_projection_units()
    {
        return Err(FrontierFoldError {
            reason: FrontierSkipReason::ProjectionBudgetExceeded,
        });
    }

    Ok(FrontierFoldOutput {
        delta_bytes: delta_json.len(),
        delta_units,
        projection_bytes: encoded_projection.len(),
        projection_units,
        payload,
        encoded_projection,
    })
}

struct NormalizedProjectionBase {
    source_first_sequence_no: Option<i64>,
    source_event_count: usize,
    summary: DeterministicFoldSummaryV1,
}

fn normalize_projection_input(
    identity: &FrontierBaseIdentity,
    input: FrontierProjectionInput,
    policy: FrontierPlanningPolicy,
    estimator: &dyn ContextUnitEstimator,
) -> Result<NormalizedProjectionBase, FrontierFoldError> {
    match (identity, input) {
        (FrontierBaseIdentity::Absent { .. }, FrontierProjectionInput::Absent) => {
            Ok(NormalizedProjectionBase {
                source_first_sequence_no: None,
                source_event_count: 0,
                summary: DeterministicFoldSummaryV1::empty(),
            })
        }
        (
            FrontierBaseIdentity::Present {
                through_sequence_no,
                source_first_sequence_no,
                source_event_count,
                ..
            },
            FrontierProjectionInput::DeterministicV1(payload),
        ) => {
            payload.validate().map_err(|_| schema_error())?;
            if payload.source_first_sequence_no != *source_first_sequence_no
                || payload.source_last_sequence_no != *through_sequence_no
                || payload.source_event_count != *source_event_count
            {
                return Err(schema_error());
            }
            let summary = normalize_existing_summary(payload.summary)?;
            Ok(NormalizedProjectionBase {
                source_first_sequence_no: Some(*source_first_sequence_no),
                source_event_count: *source_event_count,
                summary,
            })
        }
        (
            FrontierBaseIdentity::Present {
                through_sequence_no,
                source_first_sequence_no,
                source_event_count,
                ..
            },
            FrontierProjectionInput::LegacyTranscript(value),
        ) => {
            let normalized = normalize_text(&value);
            if normalized.is_empty()
                || contains_secret_like(&normalized)
                || is_payload_shaped(&normalized)
                || normalized.len() > policy.max_projection_bytes()
                || estimator.estimate_text(&normalized) > policy.max_projection_units()
            {
                return Err(FrontierFoldError {
                    reason: FrontierSkipReason::LegacyProjectionUnsafe,
                });
            }
            let mut summary = DeterministicFoldSummaryV1::empty();
            summary.durable_references.push(FrontierFact {
                stable_key: "legacy_projection_baseline".to_owned(),
                value: normalized,
                source_range: SourceSequenceRange::new(
                    *source_first_sequence_no,
                    *through_sequence_no,
                )
                .map_err(|_| schema_error())?,
            });
            summary.validate().map_err(|_| schema_error())?;
            Ok(NormalizedProjectionBase {
                source_first_sequence_no: Some(*source_first_sequence_no),
                source_event_count: *source_event_count,
                summary,
            })
        }
        (FrontierBaseIdentity::Absent { .. }, FrontierProjectionInput::LegacyTranscript(_)) => {
            Err(FrontierFoldError {
                reason: FrontierSkipReason::LegacyProjectionUnsafe,
            })
        }
        _ => Err(schema_error()),
    }
}

fn merge_fact_seeds(
    mut facts: Vec<FrontierFactSeed>,
    selected_range: SourceSequenceRange,
    base: &mut DeterministicFoldSummaryV1,
    session: &zen_agent_domain::SessionId,
) -> Result<DeterministicFoldSummaryV1, FrontierFoldError> {
    use super::semantic_facts::{constraint_key, correction_target};
    use FrontierFactSection::{CompletedWork, Constraints, ErrorsAndRisks, RemainingWork};
    let mut merged = BTreeMap::<(FrontierFactSection, String), FrontierFact>::new();
    // The checkpoint must precede its items even if callers reorder the seeds.
    facts.sort_by_key(|seed| {
        (
            seed.source_range.end,
            seed.source_range.start,
            seed.stable_key != super::semantic_facts::TODO_REVISION,
        )
    });
    for seed in facts {
        seed.validate().map_err(|_| schema_error())?;
        if seed.source_range.start < selected_range.start
            || seed.source_range.end > selected_range.end
        {
            return Err(schema_error());
        }
        let stable_key = seed.stable_key.trim();
        let value = normalize_text(&seed.value);
        if value.is_empty() {
            return Err(schema_error());
        }
        if seed.source_kind == FrontierFactSourceKind::RawToolPayload
            || contains_secret_like(stable_key)
            || contains_secret_like(&value)
            || (seed.source_kind == FrontierFactSourceKind::MaterialToolOutcome
                && is_payload_shaped(&value))
        {
            return Err(FrontierFoldError {
                reason: FrontierSkipReason::SecretLikeContent,
            });
        }
        if seed.section == Constraints
            && stable_key.starts_with("quoted.constraints.userpromptsubmitted.")
            && stable_key != constraint_key(session, &value)
        {
            return Err(schema_error());
        }
        if seed.section == Constraints
            && seed.source_kind == FrontierFactSourceKind::UserMessage
            && stable_key == constraint_key(session, &value)
            && seed.source_range.start == seed.source_range.end
        {
            // A reaffirmation supersedes the old copy immediately, even if
            // a later correction also removes this new copy from the delta.
            base.constraints
                .retain(|fact| fact.stable_key != stable_key);
            if let Some(target) = correction_target(&value).filter(|&n| n < seed.source_range.start)
            {
                apply_correction(base, &mut merged, session, target);
            }
        }
        if stable_key.starts_with("todo.") {
            validate_todo_transition(base, &mut merged, &seed)?;
        }
        let mut key = (seed.section, stable_key.to_owned());
        if seed.source_kind == FrontierFactSourceKind::RuntimeEventProjection
            && stable_key.starts_with("shareable.work.")
        {
            let obsolete: &[FrontierFactSection] = match seed.section {
                CompletedWork => &[RemainingWork, ErrorsAndRisks],
                RemainingWork | ErrorsAndRisks => &[CompletedWork],
                _ => return Err(schema_error()),
            };
            for &section in obsolete {
                section_mut(base, section).retain(|fact| fact.stable_key != stable_key);
                let pending = (section, stable_key.to_owned());
                if merged
                    .get(&pending)
                    .is_some_and(|old| old.source_range.end < seed.source_range.start)
                {
                    merged.remove(&pending);
                }
            }
            // A normal reply closes just this task. Its receipt is not
            // evidence of completing user work, and can be coalesced.
            if seed.section == CompletedWork
                && stable_key.starts_with("shareable.work.task.")
                && value == "assistant reply persisted"
            {
                key = (
                    FrontierFactSection::DurableReferences,
                    "shareable.latest_reply".to_owned(),
                );
            }
        }
        let candidate = FrontierFact {
            stable_key: key.1.clone(),
            value,
            source_range: seed.source_range,
        };
        match merged.get(&key) {
            Some(current)
                if current.source_range.end > candidate.source_range.end
                    || (current.source_range.end == candidate.source_range.end
                        && current.value >= candidate.value) => {}
            _ => {
                merged.insert(key, candidate);
            }
        }
    }
    if merged.is_empty() {
        return Err(schema_error());
    }
    let mut summary = DeterministicFoldSummaryV1::empty();
    for ((section, _), fact) in merged {
        section_mut(&mut summary, section).push(fact);
    }
    summary.validate().map_err(|_| schema_error())?;
    Ok(summary)
}

fn apply_correction(
    base: &mut DeterministicFoldSummaryV1,
    merged: &mut BTreeMap<(FrontierFactSection, String), FrontierFact>,
    session: &zen_agent_domain::SessionId,
    target: i64,
) {
    use FrontierFactSection::Constraints;
    let mut targets = base
        .constraints
        .iter()
        .chain(
            merged
                .iter()
                .filter_map(|((section, _), fact)| (*section == Constraints).then_some(fact)),
        )
        .filter(|fact| fact.source_range.start == target && fact.source_range.end == target);
    let (Some(old), None) = (targets.next(), targets.next()) else {
        return;
    };
    if old.stable_key != super::semantic_facts::constraint_key(session, &old.value) {
        return;
    }
    let Some(siblings) = super::semantic_facts::correction_remainder(&old.value) else {
        return;
    };
    let source_range = old.source_range;
    let old_key = old.stable_key.clone();
    base.constraints.retain(|fact| fact.stable_key != old_key);
    merged.remove(&(Constraints, old_key));
    for (section, stable_key, value) in siblings {
        let key = (section, stable_key.clone());
        if merged.get(&key).is_none_or(|f| f.source_range.end < target) {
            merged.insert(
                key,
                FrontierFact {
                    stable_key,
                    value,
                    source_range,
                },
            );
        }
    }
}

fn validate_todo_transition(
    base: &mut DeterministicFoldSummaryV1,
    merged: &mut BTreeMap<(FrontierFactSection, String), FrontierFact>,
    seed: &FrontierFactSeed,
) -> Result<(), FrontierFoldError> {
    use super::semantic_facts::{TODO_ITEM, TODO_REVISION};
    use FrontierFactSection::{CompletedWork, DurableReferences, RemainingWork};
    if seed.source_kind != FrontierFactSourceKind::RuntimeEventProjection
        || seed.source_range.start != seed.source_range.end
    {
        return Err(schema_error());
    }
    let checkpoint = merged.get(&(DurableReferences, TODO_REVISION.to_owned()));
    if seed.stable_key == TODO_REVISION {
        let revision = seed.value.parse::<u64>().map_err(|_| schema_error())?;
        if revision == 0 || seed.section != DurableReferences {
            return Err(schema_error());
        }
        if let Some(old) = checkpoint.or_else(|| {
            base.durable_references
                .iter()
                .find(|f| f.stable_key == TODO_REVISION)
        }) {
            if old.source_range.end >= seed.source_range.start
                || old.value.parse::<u64>().ok().and_then(|r| r.checked_add(1)) != Some(revision)
            {
                return Err(schema_error());
            }
        }
        return Ok(());
    }
    if !seed.stable_key.starts_with(TODO_ITEM)
        || checkpoint.is_none_or(|c| c.source_range != seed.source_range)
    {
        return Err(schema_error());
    }
    let (state, fingerprint) = seed.value.split_once(' ').ok_or_else(schema_error)?;
    if !matches!(
        (seed.section, state),
        (CompletedWork, "completed") | (RemainingWork, "pending" | "in_progress")
    ) {
        return Err(schema_error());
    }
    let mut known = false;
    for section in [RemainingWork, CompletedWork] {
        let facts = section_mut(base, section);
        let previous = merged
            .remove(&(section, seed.stable_key.clone()))
            .or_else(|| {
                facts
                    .iter()
                    .position(|fact| fact.stable_key == seed.stable_key)
                    .map(|index| facts.remove(index))
            });
        if let Some(old) = previous {
            if old.source_range.end >= seed.source_range.start
                || old.value.split_once(' ').map(|(_, hash)| hash) != Some(fingerprint)
            {
                return Err(schema_error());
            }
            known = true;
        }
    }
    if !known && seed.section == CompletedWork {
        return Err(schema_error());
    }
    Ok(())
}

fn normalize_existing_summary(
    summary: DeterministicFoldSummaryV1,
) -> Result<DeterministicFoldSummaryV1, FrontierFoldError> {
    let mut output = DeterministicFoldSummaryV1::empty();
    for section in all_sections() {
        let mut normalized = BTreeMap::<String, FrontierFact>::new();
        for fact in section_ref(&summary, section) {
            fact.validate().map_err(|_| schema_error())?;
            let stable_key = fact.stable_key.trim().to_owned();
            let value = normalize_text(&fact.value);
            if contains_secret_like(&stable_key)
                || contains_secret_like(&value)
                || (section == FrontierFactSection::MaterialToolOutcomes
                    && is_payload_shaped(&value))
            {
                return Err(FrontierFoldError {
                    reason: FrontierSkipReason::SecretLikeContent,
                });
            }
            let candidate = FrontierFact {
                stable_key: stable_key.clone(),
                value,
                source_range: fact.source_range,
            };
            match normalized.get(&stable_key) {
                Some(current)
                    if current.source_range.end > candidate.source_range.end
                        || (current.source_range.end == candidate.source_range.end
                            && current.value >= candidate.value) => {}
                _ => {
                    normalized.insert(stable_key, candidate);
                }
            }
        }
        section_mut(&mut output, section).extend(normalized.into_values());
    }
    output.validate().map_err(|_| schema_error())?;
    Ok(output)
}

fn merge_summaries(
    base: DeterministicFoldSummaryV1,
    delta: DeterministicFoldSummaryV1,
) -> DeterministicFoldSummaryV1 {
    let mut output = DeterministicFoldSummaryV1::empty();
    for section in all_sections() {
        let mut facts = BTreeMap::<String, FrontierFact>::new();
        for fact in section_ref(&base, section)
            .iter()
            .chain(section_ref(&delta, section))
        {
            match facts.get(&fact.stable_key) {
                Some(current)
                    if current.source_range.end > fact.source_range.end
                        || (current.source_range.end == fact.source_range.end
                            && current.value >= fact.value) => {}
                _ => {
                    facts.insert(fact.stable_key.clone(), fact.clone());
                }
            }
        }
        section_mut(&mut output, section).extend(facts.into_values());
    }
    output.refresh_constraint_review();
    output
}

fn all_sections() -> [FrontierFactSection; 8] {
    [
        FrontierFactSection::Goal,
        FrontierFactSection::Constraints,
        FrontierFactSection::Decisions,
        FrontierFactSection::CompletedWork,
        FrontierFactSection::RemainingWork,
        FrontierFactSection::MaterialToolOutcomes,
        FrontierFactSection::ErrorsAndRisks,
        FrontierFactSection::DurableReferences,
    ]
}

fn section_ref(
    summary: &DeterministicFoldSummaryV1,
    section: FrontierFactSection,
) -> &[FrontierFact] {
    match section {
        FrontierFactSection::Goal => &summary.goal,
        FrontierFactSection::Constraints => &summary.constraints,
        FrontierFactSection::Decisions => &summary.decisions,
        FrontierFactSection::CompletedWork => &summary.completed_work,
        FrontierFactSection::RemainingWork => &summary.remaining_work,
        FrontierFactSection::MaterialToolOutcomes => &summary.material_tool_outcomes,
        FrontierFactSection::ErrorsAndRisks => &summary.errors_and_risks,
        FrontierFactSection::DurableReferences => &summary.durable_references,
    }
}

fn section_mut(
    summary: &mut DeterministicFoldSummaryV1,
    section: FrontierFactSection,
) -> &mut Vec<FrontierFact> {
    match section {
        FrontierFactSection::Goal => &mut summary.goal,
        FrontierFactSection::Constraints => &mut summary.constraints,
        FrontierFactSection::Decisions => &mut summary.decisions,
        FrontierFactSection::CompletedWork => &mut summary.completed_work,
        FrontierFactSection::RemainingWork => &mut summary.remaining_work,
        FrontierFactSection::MaterialToolOutcomes => &mut summary.material_tool_outcomes,
        FrontierFactSection::ErrorsAndRisks => &mut summary.errors_and_risks,
        FrontierFactSection::DurableReferences => &mut summary.durable_references,
    }
}

fn normalize_text(value: &str) -> String {
    value
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[doc(hidden)]
pub fn contains_secret_like(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if lower.contains("begin private key")
        || lower.match_indices("sk-").any(|(offset, _)| {
            // A key can follow quotes, punctuation or CJK text, but the
            // final letters in an identifier like task-runner are not a key.
            !lower[..offset].ends_with(|c: char| c.is_ascii_alphanumeric())
        })
    {
        return true;
    }
    let fields = [
        "authorization",
        "bearer",
        "api_key",
        "api-key",
        "apikey",
        "client_secret",
        "clientsecret",
        "secret",
        "token",
        "password",
        "private_key",
        "private-key",
        "privatekey",
        "private key", // Also catches algorithm-specific PEM headers ending in KEY-----.
        "cookie",
    ];
    fields.iter().any(|marker| {
        lower.match_indices(marker).any(|(offset, _)| {
            let before = &lower[..offset];
            let suffix = &lower[offset + marker.len()..];
            if *marker == "bearer" && suffix.starts_with(char::is_whitespace) {
                return true;
            }
            if *marker == "token" && token_is_ordinary_word(before, suffix) {
                return false;
            }
            // Consume a matching field delimiter only. Trimming punctuation
            // from both ends can turn a quoted credential into an empty suffix.
            let suffix = [
                ("\\\"", "\\\""),
                ("\"", "\""),
                ("'", "'"),
                ("`", "`"),
                ("“", "”"),
                ("‘", "’"),
            ]
            .iter()
            .find_map(|(open, close)| {
                before
                    .ends_with(open)
                    .then(|| suffix.strip_prefix(close))
                    .flatten()
            })
            .unwrap_or(suffix)
            .trim_end();
            // Quoted facts add one outer JSON quote after the sentence.
            let suffix = suffix.strip_suffix('"').unwrap_or(suffix);
            let suffix = suffix
                .strip_suffix(['.', '。', ',', '，', ';', '；', '!', '！', ')', ']', '}'])
                .unwrap_or(suffix);
            if suffix.is_empty() || suffix == "字段" {
                return false;
            }
            if !suffix.starts_with(char::is_whitespace) {
                return true;
            }
            let description = suffix.trim_start();
            !matches!(description, "field" | "字段" | "in logs" | "field in logs")
                && !description
                    .strip_prefix("or ")
                    .is_some_and(|other| fields.contains(&other))
        })
    })
}

fn token_is_ordinary_word(before: &str, suffix: &str) -> bool {
    let rest =
        suffix.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'));
    let ending = suffix[..suffix.len() - rest.len()].trim_end_matches('.');
    let count = ending == "s" && before.trim_end().ends_with(|c: char| c.is_ascii_digit());
    let tokenizer = ending == "izer" || ending.starts_with("izer.");
    // Quoted field names followed by a separator are always suspect, even
    // when the name could otherwise denote a count or a source file.
    (count || tokenizer)
        && !rest
            .trim_start_matches(|c: char| c.is_whitespace() || "\"'`\\”’".contains(c))
            .starts_with(['=', ':', '：'])
}

fn is_payload_shaped(value: &str) -> bool {
    let trimmed = value.trim();
    (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
}

fn inclusive_count(range: SourceSequenceRange) -> Result<usize, FrontierFoldError> {
    let count = range
        .end
        .checked_sub(range.start)
        .and_then(|distance| distance.checked_add(1))
        .ok_or_else(schema_error)?;
    usize::try_from(count).map_err(|_| schema_error())
}

fn schema_error() -> FrontierFoldError {
    FrontierFoldError {
        reason: FrontierSkipReason::SummarySchemaInvalid,
    }
}

#[cfg(test)]
mod private_tests {
    use super::{fold_frontier_summary, FrontierFoldInput};
    use anyhow::Result;
    use uuid::Uuid;
    use zen_agent_domain::{
        DeterministicFoldSummaryV1, FrontierBaseIdentity, FrontierFact, FrontierFactSection,
        FrontierFactSeed, FrontierFactSourceKind, FrontierPlanningPolicy, FrontierProjectionInput,
        FrontierProjectionPayloadV1, FrontierSkipReason, SessionContextProjectionId, SessionId,
        SourceSequenceRange, FRONTIER_SUMMARY_SCHEMA_VERSION,
    };

    fn seed(key: &str, value: &str, start: i64, end: i64) -> Result<FrontierFactSeed> {
        Ok(FrontierFactSeed {
            section: FrontierFactSection::Decisions,
            stable_key: key.to_owned(),
            value: value.to_owned(),
            source_range: SourceSequenceRange::new(start, end)?,
            source_kind: FrontierFactSourceKind::AssistantMessage,
        })
    }

    fn absent_input(facts: Vec<FrontierFactSeed>) -> Result<FrontierFoldInput> {
        Ok(FrontierFoldInput {
            base_identity: FrontierBaseIdentity::Absent {
                session_id: SessionId(Uuid::from_u128(1)),
                workspace_id: "workspace-m2".to_owned(),
                bootstrap_start_sequence_no: 1,
            },
            base: FrontierProjectionInput::Absent,
            selected_range: SourceSequenceRange::new(1, 6)?,
            selected_event_count: 6,
            facts,
            policy: FrontierPlanningPolicy::v0191_default(),
        })
    }

    #[test]
    fn fold_is_byte_stable_and_newest_fact_supersedes_older_values() -> Result<()> {
        let facts = vec![
            seed("runtime", "  use CRLF\r\n mode  ", 1, 2)?,
            seed("runtime", "use LF mode", 3, 4)?,
            seed("backend", "sqlite", 5, 6)?,
            seed("backend", "sqlite", 5, 6)?,
        ];
        let input = absent_input(facts)?;
        let first = fold_frontier_summary(input.clone())?;
        let second = fold_frontier_summary(input)?;
        assert_eq!(first, second);
        assert_eq!(first.payload.summary.decisions.len(), 2);
        assert!(first.encoded_projection.contains("use LF mode"));
        assert!(!first.encoded_projection.contains("use CRLF"));
        assert!(
            first.encoded_projection.find("backend").unwrap()
                < first.encoded_projection.find("runtime").unwrap()
        );
        Ok(())
    }

    #[test]
    fn fold_normalizes_unicode_and_rejects_unsafe_sources_without_echoing_values() -> Result<()> {
        let safe = absent_input(vec![seed("unicode", "  中文\r\n\r\n emoji 🧭  ", 1, 6)?])?;
        let output = fold_frontier_summary(safe)?;
        assert!(output.encoded_projection.contains("中文 emoji 🧭"));

        let unsafe_value = "Authorization: concealed-value";
        let unsafe_input = absent_input(vec![seed("unsafe", unsafe_value, 1, 6)?])?;
        let error = fold_frontier_summary(unsafe_input).expect_err("secret must reject");
        assert_eq!(error.reason, FrontierSkipReason::SecretLikeContent);
        assert!(!error.to_string().contains(unsafe_value));

        let mut raw = seed("tool", "bounded outcome", 1, 6)?;
        raw.source_kind = FrontierFactSourceKind::RawToolPayload;
        assert_eq!(
            fold_frontier_summary(absent_input(vec![raw])?)
                .expect_err("raw payload source must reject")
                .reason,
            FrontierSkipReason::SecretLikeContent
        );

        let mut payload_shaped = seed("tool", r#"{"status":"ok"}"#, 1, 6)?;
        payload_shaped.source_kind = FrontierFactSourceKind::MaterialToolOutcome;
        assert_eq!(
            fold_frontier_summary(absent_input(vec![payload_shaped])?)
                .expect_err("payload-shaped outcome must reject")
                .reason,
            FrontierSkipReason::SecretLikeContent
        );

        let unsafe_key = seed("token=concealed", "safe value", 1, 6)?;
        let error = fold_frontier_summary(absent_input(vec![unsafe_key])?)
            .expect_err("secret-like key must reject");
        assert_eq!(error.reason, FrontierSkipReason::SecretLikeContent);
        assert!(!error.to_string().contains("concealed"));
        Ok(())
    }

    #[test]
    fn deterministic_base_is_safety_scanned_before_merge() -> Result<()> {
        let mut summary = DeterministicFoldSummaryV1::empty();
        summary.goal.push(FrontierFact {
            stable_key: "goal".to_owned(),
            value: "password=concealed".to_owned(),
            source_range: SourceSequenceRange::new(1, 2)?,
        });
        let payload = FrontierProjectionPayloadV1 {
            schema_version: FRONTIER_SUMMARY_SCHEMA_VERSION,
            source_first_sequence_no: 1,
            source_last_sequence_no: 2,
            source_event_count: 2,
            summary,
        };
        let error = fold_frontier_summary(FrontierFoldInput {
            base_identity: FrontierBaseIdentity::Present {
                session_id: SessionId(Uuid::from_u128(1)),
                workspace_id: "workspace-m2".to_owned(),
                projection_id: SessionContextProjectionId(Uuid::from_u128(2)),
                through_sequence_no: 2,
                source_first_sequence_no: 1,
                source_event_count: 2,
            },
            base: FrontierProjectionInput::DeterministicV1(payload),
            selected_range: SourceSequenceRange::new(3, 4)?,
            selected_event_count: 2,
            facts: vec![seed("next", "safe", 3, 4)?],
            policy: FrontierPlanningPolicy::v0191_default(),
        })
        .expect_err("unsafe deterministic base must reject");
        assert_eq!(error.reason, FrontierSkipReason::SecretLikeContent);
        assert!(!error.to_string().contains("concealed"));
        Ok(())
    }

    #[test]
    fn legacy_projection_uses_only_trusted_present_coverage() -> Result<()> {
        let present = FrontierBaseIdentity::Present {
            session_id: SessionId(Uuid::from_u128(1)),
            workspace_id: "workspace-m2".to_owned(),
            projection_id: SessionContextProjectionId(Uuid::from_u128(2)),
            through_sequence_no: 2,
            source_first_sequence_no: 1,
            source_event_count: 2,
        };
        let output = fold_frontier_summary(FrontierFoldInput {
            base_identity: present,
            base: FrontierProjectionInput::LegacyTranscript(" legacy\r\n baseline ".to_owned()),
            selected_range: SourceSequenceRange::new(3, 4)?,
            selected_event_count: 2,
            facts: vec![seed("next", "new decision", 3, 4)?],
            policy: FrontierPlanningPolicy::v0191_default(),
        })?;
        assert_eq!(output.payload.source_first_sequence_no, 1);
        assert_eq!(output.payload.source_last_sequence_no, 4);
        assert_eq!(output.payload.source_event_count, 4);
        let legacy = &output.payload.summary.durable_references[0];
        assert_eq!(legacy.stable_key, "legacy_projection_baseline");
        assert_eq!(legacy.source_range, SourceSequenceRange::new(1, 2)?);

        let absent_legacy = FrontierFoldInput {
            base_identity: FrontierBaseIdentity::Absent {
                session_id: SessionId(Uuid::from_u128(1)),
                workspace_id: "workspace-m2".to_owned(),
                bootstrap_start_sequence_no: 1,
            },
            base: FrontierProjectionInput::LegacyTranscript("untrusted range".to_owned()),
            selected_range: SourceSequenceRange::new(1, 2)?,
            selected_event_count: 2,
            facts: vec![seed("next", "new decision", 1, 2)?],
            policy: FrontierPlanningPolicy::v0191_default(),
        };
        assert_eq!(
            fold_frontier_summary(absent_legacy)
                .expect_err("legacy without trusted base must reject")
                .reason,
            FrontierSkipReason::LegacyProjectionUnsafe
        );
        Ok(())
    }

    #[test]
    fn fold_and_projection_budgets_accept_exact_measurements_and_reject_one_less() -> Result<()> {
        let input = absent_input(vec![seed("budget", "bounded", 1, 6)?])?;
        let measured = fold_frontier_summary(input.clone())?;

        let exact_policy = FrontierPlanningPolicy::new(
            measured.delta_bytes,
            measured.delta_units,
            measured.projection_bytes,
            measured.projection_units,
            20,
            150,
        )?;
        let exact = fold_frontier_summary(FrontierFoldInput {
            policy: exact_policy,
            ..input.clone()
        })?;
        assert_eq!(exact.delta_bytes, measured.delta_bytes);
        assert_eq!(exact.projection_units, measured.projection_units);

        let delta_byte_over = FrontierPlanningPolicy::new(
            measured.delta_bytes - 1,
            measured.delta_units,
            measured.projection_bytes,
            measured.projection_units,
            20,
            150,
        )?;
        assert_eq!(
            fold_frontier_summary(FrontierFoldInput {
                policy: delta_byte_over,
                ..input.clone()
            })
            .expect_err("one byte over delta budget must reject")
            .reason,
            FrontierSkipReason::SummaryBudgetExceeded
        );

        let delta_unit_over = FrontierPlanningPolicy::new(
            measured.delta_bytes,
            measured.delta_units - 1,
            measured.projection_bytes,
            measured.projection_units,
            20,
            150,
        )?;
        assert_eq!(
            fold_frontier_summary(FrontierFoldInput {
                policy: delta_unit_over,
                ..input.clone()
            })
            .expect_err("one unit over delta budget must reject")
            .reason,
            FrontierSkipReason::SummaryBudgetExceeded
        );

        let projection_byte_over = FrontierPlanningPolicy::new(
            measured.delta_bytes,
            measured.delta_units,
            measured.projection_bytes - 1,
            measured.projection_units,
            20,
            150,
        )?;
        assert_eq!(
            fold_frontier_summary(FrontierFoldInput {
                policy: projection_byte_over,
                ..input.clone()
            })
            .expect_err("one byte over projection budget must reject")
            .reason,
            FrontierSkipReason::ProjectionBudgetExceeded
        );

        let projection_unit_over = FrontierPlanningPolicy::new(
            measured.delta_bytes,
            measured.delta_units,
            measured.projection_bytes,
            measured.projection_units - 1,
            20,
            150,
        )?;
        assert_eq!(
            fold_frontier_summary(FrontierFoldInput {
                policy: projection_unit_over,
                ..input
            })
            .expect_err("one unit over projection budget must reject")
            .reason,
            FrontierSkipReason::ProjectionBudgetExceeded
        );
        Ok(())
    }
}
