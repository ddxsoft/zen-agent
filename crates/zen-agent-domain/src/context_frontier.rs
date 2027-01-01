use std::{error::Error, fmt};

use serde::{Deserialize, Serialize};

use crate::{
    CompactionCheckpointId, ModelMessage, SessionContextProjectionId, SessionId,
    SourceSequenceRange,
};

pub const FRONTIER_SUMMARY_SCHEMA_VERSION: u16 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrontierFactSection {
    Goal,
    Constraints,
    Decisions,
    CompletedWork,
    RemainingWork,
    MaterialToolOutcomes,
    ErrorsAndRisks,
    DurableReferences,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrontierFactSourceKind {
    UserMessage,
    AssistantMessage,
    MaterialToolOutcome,
    RuntimeEventProjection,
    LegacyProjection,
    RawToolPayload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierFactSeed {
    pub section: FrontierFactSection,
    pub stable_key: String,
    pub value: String,
    pub source_range: SourceSequenceRange,
    pub source_kind: FrontierFactSourceKind,
}

impl FrontierFactSeed {
    pub fn validate(&self) -> Result<(), FrontierContractError> {
        if self.source_kind == FrontierFactSourceKind::AssistantMessage
            && matches!(
                self.section,
                FrontierFactSection::Constraints | FrontierFactSection::CompletedWork
            )
        {
            return Err(FrontierContractError::InvalidFact);
        }
        validate_fact_fields(&self.stable_key, &self.value, self.source_range)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierFact {
    pub stable_key: String,
    pub value: String,
    pub source_range: SourceSequenceRange,
}

impl FrontierFact {
    pub fn validate(&self) -> Result<(), FrontierContractError> {
        validate_fact_fields(&self.stable_key, &self.value, self.source_range)
    }
}

fn validate_fact_fields(
    stable_key: &str,
    value: &str,
    source_range: SourceSequenceRange,
) -> Result<(), FrontierContractError> {
    if stable_key.trim().is_empty() || value.trim().is_empty() || source_range.validate().is_err() {
        return Err(FrontierContractError::InvalidFact);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeterministicFoldSummaryV1 {
    pub schema_version: u16,
    pub goal: Vec<FrontierFact>,
    pub constraints: Vec<FrontierFact>,
    pub decisions: Vec<FrontierFact>,
    pub completed_work: Vec<FrontierFact>,
    pub remaining_work: Vec<FrontierFact>,
    pub material_tool_outcomes: Vec<FrontierFact>,
    pub errors_and_risks: Vec<FrontierFact>,
    pub durable_references: Vec<FrontierFact>,
}

impl DeterministicFoldSummaryV1 {
    pub fn empty() -> Self {
        Self {
            schema_version: FRONTIER_SUMMARY_SCHEMA_VERSION,
            goal: Vec::new(),
            constraints: Vec::new(),
            decisions: Vec::new(),
            completed_work: Vec::new(),
            remaining_work: Vec::new(),
            material_tool_outcomes: Vec::new(),
            errors_and_risks: Vec::new(),
            durable_references: Vec::new(),
        }
    }

    pub fn validate(&self) -> Result<(), FrontierContractError> {
        if self.schema_version != FRONTIER_SUMMARY_SCHEMA_VERSION {
            return Err(FrontierContractError::InvalidProjection);
        }
        for section in self.sections() {
            let mut previous_key: Option<&str> = None;
            for fact in section {
                fact.validate()?;
                // Old V1 summaries omit this reminder. When present, accept
                // only the derived text and current source span in risks.
                if fact.stable_key == Self::REVIEW
                    && (!std::ptr::eq(section, self.errors_and_risks.as_slice())
                        || self.constraint_review().as_ref() != Some(fact))
                {
                    return Err(FrontierContractError::InvalidFact);
                }
                if previous_key.is_some_and(|previous| previous >= fact.stable_key.as_str()) {
                    return Err(FrontierContractError::InvalidFact);
                }
                previous_key = Some(&fact.stable_key);
            }
        }
        Ok(())
    }

    /// A borrowed, per-attempt index of grounded evidence. Generated prose
    /// carries no independent authority and is never an expected source.
    pub fn protected_facts(
        &self,
    ) -> std::collections::BTreeMap<(FrontierFactSection, &str), &FrontierFact> {
        use FrontierFactSection::*;
        [
            Goal,
            Constraints,
            Decisions,
            CompletedWork,
            RemainingWork,
            MaterialToolOutcomes,
            ErrorsAndRisks,
            DurableReferences,
        ]
        .into_iter()
        .zip(self.sections())
        .flat_map(|(section, facts)| {
            facts
                .iter()
                .map(move |fact| ((section, fact.stable_key.as_str()), fact))
        })
        .filter(|((section, key), _)| {
            !(*section == DurableReferences && *key == "semantic_fold_summary.v1")
        })
        .collect()
    }

    pub fn unresolved_keys(&self) -> std::collections::BTreeSet<&str> {
        self.remaining_work
            .iter()
            .chain(&self.errors_and_risks)
            .map(|fact| fact.stable_key.as_str())
            .collect()
    }

    const REVIEW: &'static str = "derived.constraint_review.v1";

    fn constraint_review(&self) -> Option<FrontierFact> {
        if self.possible_constraint_conflicts().is_empty() {
            return None;
        }
        Some(FrontierFact {
            stable_key: Self::REVIEW.to_owned(),
            value: "If user constraints conflict, ask for clarification before acting.".to_owned(),
            source_range: SourceSequenceRange {
                start: self
                    .user_constraints()
                    .map(|f| f.source_range.start)
                    .min()?,
                end: self.user_constraints().map(|f| f.source_range.end).max()?,
            },
        })
    }

    /// Refresh only after applying corrections. A conditional reminder uses
    /// the normal projection budget and carries no authority to change rules.
    pub fn refresh_constraint_review(&mut self) {
        self.errors_and_risks
            .retain(|f| f.stable_key != Self::REVIEW);
        if let Some(review) = self.constraint_review() {
            self.errors_and_risks.push(review);
            self.errors_and_risks
                .sort_by(|a, b| a.stable_key.cmp(&b.stable_key));
        }
    }

    pub fn user_constraints(&self) -> impl Iterator<Item = &FrontierFact> {
        self.constraints.iter().filter(|fact| {
            fact.stable_key
                .starts_with("quoted.constraints.userpromptsubmitted.")
        })
    }

    /// Distinct surviving rules may conflict. Without a proven version
    /// relation, report them for review without inferring a contradiction.
    pub fn possible_constraint_conflicts(&self) -> std::collections::BTreeSet<&str> {
        let mut keys = self
            .user_constraints()
            .map(|fact| fact.stable_key.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        if keys.len() < 2 {
            keys.clear();
        }
        keys
    }

    fn sections(&self) -> [&[FrontierFact]; 8] {
        [
            &self.goal,
            &self.constraints,
            &self.decisions,
            &self.completed_work,
            &self.remaining_work,
            &self.material_tool_outcomes,
            &self.errors_and_risks,
            &self.durable_references,
        ]
    }

    fn is_empty(&self) -> bool {
        self.sections().iter().all(|section| section.is_empty())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrontierPlanningPolicy {
    max_fold_delta_bytes: usize,
    max_fold_delta_units: u32,
    max_projection_bytes: usize,
    max_projection_units: u32,
    keep_recent_percent: u8,
    high_water_percent_of_keep_recent: u16,
}

impl FrontierPlanningPolicy {
    pub fn v0191_default() -> Self {
        Self::new(2_048, 512, 4_096, 1_024, 20, 150).expect("v0.19.1 frontier defaults are valid")
    }

    pub fn new(
        max_fold_delta_bytes: usize,
        max_fold_delta_units: u32,
        max_projection_bytes: usize,
        max_projection_units: u32,
        keep_recent_percent: u8,
        high_water_percent_of_keep_recent: u16,
    ) -> Result<Self, FrontierContractError> {
        if max_fold_delta_bytes == 0
            || max_fold_delta_units == 0
            || max_projection_bytes == 0
            || max_projection_units == 0
            || keep_recent_percent == 0
            || keep_recent_percent > 100
            || high_water_percent_of_keep_recent < 100
        {
            return Err(FrontierContractError::InvalidPolicy);
        }
        Ok(Self {
            max_fold_delta_bytes,
            max_fold_delta_units,
            max_projection_bytes,
            max_projection_units,
            keep_recent_percent,
            high_water_percent_of_keep_recent,
        })
    }

    pub fn keep_recent_target(
        self,
        hard_input_limit_units: u32,
    ) -> Result<u32, FrontierContractError> {
        let product = u64::from(hard_input_limit_units)
            .checked_mul(u64::from(self.keep_recent_percent))
            .ok_or(FrontierContractError::ArithmeticOverflow)?;
        u32::try_from(product / 100).map_err(|_| FrontierContractError::ArithmeticOverflow)
    }

    pub fn frontier_high_water(
        self,
        hard_input_limit_units: u32,
    ) -> Result<u32, FrontierContractError> {
        let keep_recent = self.keep_recent_target(hard_input_limit_units)?;
        let product = u64::from(keep_recent)
            .checked_mul(u64::from(self.high_water_percent_of_keep_recent))
            .ok_or(FrontierContractError::ArithmeticOverflow)?;
        u32::try_from(product / 100).map_err(|_| FrontierContractError::ArithmeticOverflow)
    }

    pub fn max_fold_delta_bytes(self) -> usize {
        self.max_fold_delta_bytes
    }

    pub fn max_fold_delta_units(self) -> u32 {
        self.max_fold_delta_units
    }

    pub fn max_projection_bytes(self) -> usize {
        self.max_projection_bytes
    }

    pub fn max_projection_units(self) -> u32 {
        self.max_projection_units
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrontierBaseIdentity {
    Absent {
        session_id: SessionId,
        workspace_id: String,
        bootstrap_start_sequence_no: i64,
    },
    Present {
        session_id: SessionId,
        workspace_id: String,
        projection_id: SessionContextProjectionId,
        through_sequence_no: i64,
        source_first_sequence_no: i64,
        source_event_count: usize,
    },
}

impl FrontierBaseIdentity {
    pub fn validate(&self) -> Result<(), FrontierContractError> {
        match self {
            Self::Absent {
                workspace_id,
                bootstrap_start_sequence_no,
                ..
            } => {
                if workspace_id.trim().is_empty() || *bootstrap_start_sequence_no < 1 {
                    return Err(FrontierContractError::InvalidBaseIdentity);
                }
            }
            Self::Present {
                workspace_id,
                through_sequence_no,
                source_first_sequence_no,
                source_event_count,
                ..
            } => {
                let expected_count = inclusive_event_count(
                    *source_first_sequence_no,
                    *through_sequence_no,
                    FrontierContractError::InvalidBaseIdentity,
                )?;
                if workspace_id.trim().is_empty()
                    || *source_event_count == 0
                    || *source_event_count != expected_count
                {
                    return Err(FrontierContractError::InvalidBaseIdentity);
                }
            }
        }
        Ok(())
    }

    pub fn persisted_frontier(&self) -> Option<i64> {
        match self {
            Self::Absent { .. } => None,
            Self::Present {
                through_sequence_no,
                ..
            } => Some(*through_sequence_no),
        }
    }

    pub fn next_sequence_no(&self) -> Result<i64, FrontierContractError> {
        self.validate()?;
        match self {
            Self::Absent {
                bootstrap_start_sequence_no,
                ..
            } => Ok(*bootstrap_start_sequence_no),
            Self::Present {
                through_sequence_no,
                ..
            } => through_sequence_no
                .checked_add(1)
                .ok_or(FrontierContractError::ArithmeticOverflow),
        }
    }

    pub fn session_workspace(&self) -> (&SessionId, &str) {
        match self {
            Self::Absent {
                session_id,
                workspace_id,
                ..
            }
            | Self::Present {
                session_id,
                workspace_id,
                ..
            } => (session_id, workspace_id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)] // Frozen v0.19.1 contract keeps the typed payload inline.
pub enum FrontierProjectionInput {
    Absent,
    LegacyTranscript(String),
    DeterministicV1(FrontierProjectionPayloadV1),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierProjectionPayloadV1 {
    pub schema_version: u16,
    pub source_first_sequence_no: i64,
    pub source_last_sequence_no: i64,
    pub source_event_count: usize,
    pub summary: DeterministicFoldSummaryV1,
}

impl FrontierProjectionPayloadV1 {
    /// Validate bytes and metadata together. Older, unkeyed facts remain
    /// readable, but this check does not establish their provenance.
    pub fn decode_record(record: &crate::SessionContextProjectionRecord) -> anyhow::Result<Self> {
        use sha2::{Digest, Sha256};
        record.validate()?;
        let encoded = &record.compressed_transcript;
        let payload: Self = serde_json::from_str(encoded)
            .map_err(|_| anyhow::anyhow!("invalid frontier payload"))?;
        payload.validate()?;
        anyhow::ensure!(
            record.compression_reason == "deterministic_frontier_v1"
                && payload.source_first_sequence_no == record.source_first_sequence_no
                && payload.source_last_sequence_no == record.through_sequence_no
                && payload.source_event_count == record.source_event_count
                && serde_json::to_string(&payload)? == *encoded,
            "frontier payload mismatch"
        );
        let facts = payload.summary.protected_facts();
        if let Some(index) = payload
            .summary
            .durable_references
            .iter()
            .find(|fact| fact.stable_key == "semantic_fold_summary.v1")
        {
            // Rebuild the set of admissible markers from this delta alone.
            // Earlier summaries are neither evidence nor a source of prose.
            let mut keys = facts
                .values()
                .filter(|fact| {
                    fact.source_range.start >= index.source_range.start
                        && (fact.stable_key == "runtime_history"
                            || fact.stable_key.starts_with("shareable."))
                })
                .map(|fact| fact.stable_key.as_str())
                .collect::<std::collections::BTreeSet<_>>();
            let markers = index
                .value
                .strip_prefix("References ")
                .ok_or_else(|| anyhow::anyhow!("invalid frontier index"))?;
            anyhow::ensure!(
                index.source_range.end == record.through_sequence_no
                    && !keys.is_empty()
                    && markers.split_whitespace().all(|token| token
                        .strip_prefix("[fact:")
                        .and_then(|s| s.strip_suffix(']'))
                        .is_some_and(|key| keys.remove(key)))
                    && keys.is_empty(),
                "invalid frontier citations"
            );
        }
        for ((section, key), fact) in facts {
            anyhow::ensure!(
                key != "semantic_fold_summary.v1",
                "invalid frontier index section"
            );
            if key == "legacy_projection_baseline" {
                anyhow::ensure!(
                    section == FrontierFactSection::DurableReferences
                        && fact.source_range.start == record.source_first_sequence_no,
                    "invalid legacy prefix"
                );
            }
            if key == "runtime_history" {
                let range = fact.source_range;
                anyhow::ensure!(
                    section == FrontierFactSection::DurableReferences
                        && fact.value == format!("durable events {}..{}", range.start, range.end),
                    "invalid runtime history reference"
                );
            }
            if key.starts_with("quoted.constraints.userpromptsubmitted.") {
                // Pre-session V1 used a content digest only. Keep it intact;
                // correction authority still requires the session-bound key.
                let old_digest = Sha256::digest(fact.value.as_bytes());
                anyhow::ensure!(
                    section == FrontierFactSection::Constraints
                        && (key == Self::constraint_key(&record.session_id, &fact.value)
                            || key
                                == format!(
                                    "quoted.constraints.userpromptsubmitted.{old_digest:x}"
                                )),
                    "invalid constraint identity"
                );
            } else if (key.starts_with("quoted.") || key.starts_with("shareable."))
                && !key.starts_with("shareable.work.")
                && key.split('.').count() == 4
            {
                let hash = Sha256::digest(fact.value.as_bytes());
                anyhow::ensure!(
                    key.ends_with(&format!(".{hash:x}")),
                    "invalid fact identity"
                );
            }
        }
        Ok(payload)
    }

    pub fn constraint_key(session: &SessionId, value: &str) -> String {
        use sha2::{Digest, Sha256};
        let digest = Sha256::new()
            .chain_update(session.0.as_bytes())
            .chain_update(value.as_bytes())
            .finalize();
        format!("quoted.constraints.userpromptsubmitted.{digest:x}")
    }

    pub fn legacy_prefix(&self) -> Option<&FrontierFact> {
        self.summary
            .durable_references
            .iter()
            .find(|fact| fact.stable_key == "legacy_projection_baseline")
    }

    pub fn validate_checkpoint(
        record: &crate::SessionContextProjectionRecord,
        checkpoint: &crate::CompactionCheckpointRecord,
    ) -> anyhow::Result<()> {
        checkpoint.validate()?;
        let e = &checkpoint.evidence;
        let payload = Self::decode_record(record)?;
        if let Some(prefix) = payload.legacy_prefix() {
            anyhow::ensure!(
                prefix.source_range.end < e.source_sequence_start,
                "legacy prefix overlaps deterministic checkpoint"
            );
        }
        if let Some(index) = payload
            .summary
            .durable_references
            .iter()
            .find(|fact| fact.stable_key == "semantic_fold_summary.v1")
        {
            anyhow::ensure!(
                index.source_range.start == e.source_sequence_start,
                "frontier index delta mismatch"
            );
        }
        anyhow::ensure!(
            e.session_id == record.session_id
                && e.layer == crate::CompressionLayer::PromptReplay
                && e.trigger_reason == "deterministic_frontier_v1"
                && e.source_projection_id.as_deref()
                    == Some(record.projection_id.0.to_string().as_str())
                && e.source_sequence_start >= record.source_first_sequence_no
                && e.source_sequence_end == record.through_sequence_no
                && e.output_bytes == record.compressed_transcript.len()
                && e.output_units == record.compressed_transcript.chars().count().div_ceil(4)
                && e.retry_attempt_id.is_none(),
            "frontier checkpoint mismatch"
        );
        Ok(())
    }

    pub fn validate(&self) -> Result<(), FrontierContractError> {
        if self.schema_version != FRONTIER_SUMMARY_SCHEMA_VERSION {
            return Err(FrontierContractError::InvalidProjection);
        }
        self.summary.validate()?;
        if self.summary.sections().into_iter().flatten().any(|fact| {
            fact.source_range.start < self.source_first_sequence_no
                || fact.source_range.end > self.source_last_sequence_no
        }) || self.summary.is_empty()
            || self.source_event_count == 0
            || inclusive_event_count(
                self.source_first_sequence_no,
                self.source_last_sequence_no,
                FrontierContractError::InvalidProjection,
            )? != self.source_event_count
        {
            return Err(FrontierContractError::InvalidProjection);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierCheckpointDelta {
    pub source_range: SourceSequenceRange,
    pub source_event_count: usize,
}

impl FrontierCheckpointDelta {
    pub fn validate_for_candidate(
        self,
        candidate_frontier: i64,
    ) -> Result<(), FrontierContractError> {
        if self.source_range.validate().is_err()
            || self.source_range.end != candidate_frontier
            || self.source_event_count == 0
            || inclusive_event_count(
                self.source_range.start,
                self.source_range.end,
                FrontierContractError::InvalidCheckpointDelta,
            )? != self.source_event_count
        {
            return Err(FrontierContractError::InvalidCheckpointDelta);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierDecisionEvidence {
    pub policy_revision: u16,
    pub persisted_frontier: Option<i64>,
    pub candidate_frontier: Option<i64>,
    pub selected_range: Option<SourceSequenceRange>,
    pub protected_floor: Option<SourceSequenceRange>,
    pub selected_frame_count: usize,
    pub selected_input_bytes: usize,
    pub selected_input_units: u32,
    pub before_request_bytes: usize,
    pub before_request_units: u32,
    pub after_request_bytes: Option<usize>,
    pub after_request_units: Option<u32>,
    pub remaining_replay_units: u32,
    pub summary_bytes: usize,
    pub summary_units: u32,
    pub projection_bytes: usize,
    pub projection_units: u32,
}

impl FrontierDecisionEvidence {
    pub fn validate(&self) -> Result<(), FrontierContractError> {
        if self.policy_revision != FRONTIER_SUMMARY_SCHEMA_VERSION
            || self.persisted_frontier.is_some_and(|frontier| frontier < 1)
            || self
                .protected_floor
                .is_some_and(|range| range.validate().is_err())
            || self.after_request_bytes.is_some() != self.after_request_units.is_some()
        {
            return Err(FrontierContractError::InvalidEvidence);
        }
        match (self.candidate_frontier, self.selected_range) {
            (Some(frontier), Some(range))
                if range.validate().is_ok()
                    && range.end == frontier
                    && self
                        .persisted_frontier
                        .is_none_or(|persisted| frontier > persisted)
                    && self.selected_frame_count > 0
                    && self.selected_input_bytes > 0
                    && self.selected_input_units > 0
                    && self.summary_bytes > 0
                    && self.summary_units > 0
                    && self.projection_bytes > 0
                    && self.projection_units > 0 =>
            {
                Ok(())
            }
            (None, None)
                if self.selected_frame_count == 0
                    && self.selected_input_bytes == 0
                    && self.selected_input_units == 0
                    && self.summary_bytes == 0
                    && self.summary_units == 0
                    && self.projection_bytes == 0
                    && self.projection_units == 0 =>
            {
                Ok(())
            }
            _ => Err(FrontierContractError::InvalidEvidence),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierCandidateDraft {
    pub base: FrontierBaseIdentity,
    pub projection_payload: FrontierProjectionPayloadV1,
    pub encoded_projection: String,
    pub checkpoint_delta: FrontierCheckpointDelta,
    pub candidate_messages: Vec<ModelMessage>,
    pub evidence: FrontierDecisionEvidence,
}

impl FrontierCandidateDraft {
    pub fn validate(&self) -> Result<(), FrontierContractError> {
        self.base.validate()?;
        self.projection_payload.validate()?;
        self.evidence.validate()?;
        let candidate_frontier = self.projection_payload.source_last_sequence_no;
        self.checkpoint_delta
            .validate_for_candidate(candidate_frontier)?;
        if self.encoded_projection.trim().is_empty()
            || self.candidate_messages.is_empty()
            || self.evidence.candidate_frontier != Some(candidate_frontier)
            || self.evidence.selected_range != Some(self.checkpoint_delta.source_range)
        {
            return Err(FrontierContractError::InvalidProjection);
        }
        let expected_start = self.base.next_sequence_no()?;
        if self.checkpoint_delta.source_range.start != expected_start {
            return Err(FrontierContractError::InvalidCheckpointDelta);
        }
        match &self.base {
            FrontierBaseIdentity::Absent {
                bootstrap_start_sequence_no,
                ..
            } => {
                if self.projection_payload.source_first_sequence_no != *bootstrap_start_sequence_no
                    || self.projection_payload.source_event_count
                        != self.checkpoint_delta.source_event_count
                {
                    return Err(FrontierContractError::InvalidProjection);
                }
            }
            FrontierBaseIdentity::Present {
                through_sequence_no,
                source_first_sequence_no,
                source_event_count,
                ..
            } => {
                let expected_count = source_event_count
                    .checked_add(self.checkpoint_delta.source_event_count)
                    .ok_or(FrontierContractError::ArithmeticOverflow)?;
                if candidate_frontier <= *through_sequence_no
                    || self.projection_payload.source_first_sequence_no != *source_first_sequence_no
                    || self.projection_payload.source_event_count != expected_count
                {
                    return Err(FrontierContractError::InvalidProjection);
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)] // Frozen decision API returns the draft directly.
pub enum FrontierPlanDecision {
    Candidate(FrontierCandidateDraft),
    Skipped {
        reason: FrontierSkipReason,
        evidence: FrontierDecisionEvidence,
    },
    Terminal {
        reason: FrontierTerminalReason,
        evidence: FrontierDecisionEvidence,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontierMaterializationIdentity {
    pub projection_id: SessionContextProjectionId,
    pub checkpoint_id: CompactionCheckpointId,
    pub observed_at: time::OffsetDateTime,
}

fn inclusive_event_count(
    start: i64,
    end: i64,
    invalid_error: FrontierContractError,
) -> Result<usize, FrontierContractError> {
    SourceSequenceRange::new(start, end).map_err(|_| invalid_error)?;
    let count = end
        .checked_sub(start)
        .and_then(|distance| distance.checked_add(1))
        .ok_or(FrontierContractError::ArithmeticOverflow)?;
    usize::try_from(count).map_err(|_| FrontierContractError::ArithmeticOverflow)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrontierSkipReason {
    NotTriggered,
    ReplayAlreadyWithinTarget,
    NoFoldablePrefix,
    LegacyProjectionUnsafe,
    SummarySchemaInvalid,
    SummaryBudgetExceeded,
    ProjectionBudgetExceeded,
    SecretLikeContent,
    NoMeasurableBenefit,
}

impl FrontierSkipReason {
    pub const ALL: [Self; 9] = [
        Self::NotTriggered,
        Self::ReplayAlreadyWithinTarget,
        Self::NoFoldablePrefix,
        Self::LegacyProjectionUnsafe,
        Self::SummarySchemaInvalid,
        Self::SummaryBudgetExceeded,
        Self::ProjectionBudgetExceeded,
        Self::SecretLikeContent,
        Self::NoMeasurableBenefit,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotTriggered => "not_triggered",
            Self::ReplayAlreadyWithinTarget => "replay_already_within_target",
            Self::NoFoldablePrefix => "no_foldable_prefix",
            Self::LegacyProjectionUnsafe => "legacy_projection_unsafe",
            Self::SummarySchemaInvalid => "summary_schema_invalid",
            Self::SummaryBudgetExceeded => "summary_budget_exceeded",
            Self::ProjectionBudgetExceeded => "projection_budget_exceeded",
            Self::SecretLikeContent => "secret_like_content",
            Self::NoMeasurableBenefit => "no_measurable_benefit",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrontierTerminalReason {
    InvalidBaseIdentity,
    NonContiguousReplay,
    ProtectedFloorBeforeTarget,
    CandidateNotMonotonic,
    CheckpointDeltaMismatch,
    CandidateRerenderFailed,
    ProtectedMessageLost,
}

impl FrontierTerminalReason {
    pub const ALL: [Self; 7] = [
        Self::InvalidBaseIdentity,
        Self::NonContiguousReplay,
        Self::ProtectedFloorBeforeTarget,
        Self::CandidateNotMonotonic,
        Self::CheckpointDeltaMismatch,
        Self::CandidateRerenderFailed,
        Self::ProtectedMessageLost,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidBaseIdentity => "invalid_base_identity",
            Self::NonContiguousReplay => "non_contiguous_replay",
            Self::ProtectedFloorBeforeTarget => "protected_floor_before_target",
            Self::CandidateNotMonotonic => "candidate_not_monotonic",
            Self::CheckpointDeltaMismatch => "checkpoint_delta_mismatch",
            Self::CandidateRerenderFailed => "candidate_rerender_failed",
            Self::ProtectedMessageLost => "protected_message_lost",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontierContractError {
    InvalidPolicy,
    InvalidFact,
    InvalidBaseIdentity,
    InvalidProjection,
    InvalidCheckpointDelta,
    InvalidEvidence,
    ArithmeticOverflow,
}

impl FrontierContractError {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidPolicy => "invalid_policy",
            Self::InvalidFact => "invalid_fact",
            Self::InvalidBaseIdentity => "invalid_base_identity",
            Self::InvalidProjection => "invalid_projection",
            Self::InvalidCheckpointDelta => "invalid_checkpoint_delta",
            Self::InvalidEvidence => "invalid_evidence",
            Self::ArithmeticOverflow => "arithmetic_overflow",
        }
    }
}

impl fmt::Display for FrontierContractError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl Error for FrontierContractError {}
