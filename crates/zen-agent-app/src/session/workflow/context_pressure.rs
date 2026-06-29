use std::{collections::BTreeMap, time::SystemTime};

use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ContextBudgetPolicy, ContextDropReason, ContextPressureSource, ContextSectionBudget,
    ContextSectionPlanState, ContextSectionPriority, ProviderCalibrationMode,
    ProviderUsageCalibrationKey, ProviderUsageCalibrationRecord,
};

use super::prompt_sections::{PromptSection, PromptSectionKind, PromptSectionSnapshot};

const CALIBRATION_TTL_SECS: u64 = 24 * 60 * 60;
const SECTION_SCHEMA_REVISION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContextPressureControllerInput {
    pub max_context_units: u32,
    pub used_context_units: u32,
    pub pressure_state: String,
    pub context_budget_policy: ContextBudgetPolicy,
    pub sections: Vec<PromptSection>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContextPressureDecisionKind {
    Normal,
    Warn,
    Critical,
    RetryOverBudget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContextPressureControllerOutput {
    pub decision: ContextPressureDecisionKind,
    pub sections: Vec<PromptSection>,
    pub snapshots: Vec<PromptSectionSnapshot>,
    pub dropped_sections: Vec<ContextDropReason>,
    pub deterministic_compaction_attempted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PressureCalibrationInput {
    pub workspace_id: Option<String>,
    pub session_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub policy_digest: Option<String>,
    pub section_schema_revision: u32,
    pub provider_calibration_mode: ProviderCalibrationMode,
    pub provider_max_context_units: Option<u32>,
    pub latest_usage_provider: Option<String>,
    pub latest_usage_model: Option<String>,
    pub latest_usage_policy_digest: Option<String>,
    pub latest_usage_section_schema_revision: Option<u32>,
    pub latest_usage_total_tokens: Option<u32>,
    pub latest_usage_recorded_at_unix_secs: Option<u64>,
    pub latest_usage_recorded_sequence_no: Option<u64>,
    pub projection_through_sequence_no: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedPressureCalibration {
    pub pressure_source: ContextPressureSource,
    pub pressure_source_legacy_alias: Option<String>,
    pub calibration_source: String,
    pub calibration_note: Option<String>,
    pub calibrated_used_units: Option<u32>,
    pub calibrated_max_units: Option<u32>,
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct ContextPressureController;

impl ContextPressureController {
    pub(crate) fn apply(
        self,
        input: ContextPressureControllerInput,
    ) -> ContextPressureControllerOutput {
        let initial_decision = decision_from_pressure_state(
            &input.pressure_state,
            input.used_context_units,
            input.max_context_units,
        );
        let section_budget_map = section_budget_map(&input.context_budget_policy);
        let mut sections = input.sections;
        let mut snapshots = sections
            .iter()
            .map(|section| {
                snapshot_from_section(
                    section,
                    section_budget_map.get(section.kind.as_str()).copied(),
                    &input.context_budget_policy,
                )
            })
            .collect::<Vec<_>>();

        let mut dropped_sections = Vec::new();
        apply_section_budgets(
            &mut sections,
            &mut snapshots,
            &section_budget_map,
            &input.context_budget_policy,
            &mut dropped_sections,
        );
        let mut total_used_units = estimated_used_units_from_sections(&sections);

        if total_used_units > input.max_context_units {
            trim_sections_to_pressure_budget(
                &mut sections,
                &mut snapshots,
                input.max_context_units,
                &mut total_used_units,
                &mut dropped_sections,
            );
        }

        let decision = if total_used_units > input.max_context_units
            && matches!(
                initial_decision,
                ContextPressureDecisionKind::Normal | ContextPressureDecisionKind::Warn
            ) {
            ContextPressureDecisionKind::Critical
        } else {
            initial_decision
        };

        let deterministic_compaction_attempted = snapshots.iter().any(|snapshot| {
            snapshot.state == "truncated"
                || snapshot.state == "dropped"
                || snapshot.reason_code.is_some()
        }) || !dropped_sections.is_empty();

        ContextPressureControllerOutput {
            decision,
            sections,
            snapshots,
            dropped_sections,
            deterministic_compaction_attempted,
        }
    }
}

pub(crate) fn resolve_pressure_calibration(
    input: PressureCalibrationInput,
) -> ResolvedPressureCalibration {
    let fallback_pressure_source = if input.provider_max_context_units.is_some() {
        ContextPressureSource::ProviderMetadataEstimate
    } else {
        ContextPressureSource::HeuristicEstimate
    };

    let calibration_mode = input.provider_calibration_mode;
    let latest_usage_record = latest_usage_record(&input);
    let now_unix_secs = now_unix_secs();
    let usage_record_is_fresh = latest_usage_record
        .as_ref()
        .map(|(key, record)| {
            usage_record_matches_current_projection(&input, key, record, now_unix_secs)
        })
        .unwrap_or(false);
    let pressure_source = if matches!(calibration_mode, ProviderCalibrationMode::Calibrated)
        && usage_record_is_fresh
    {
        ContextPressureSource::ProviderUsageCalibrated
    } else {
        fallback_pressure_source
    };

    let calibration_source = match calibration_mode {
        ProviderCalibrationMode::Disabled => "disabled".to_owned(),
        ProviderCalibrationMode::DiagnosticsOnly => {
            if input.latest_usage_total_tokens.is_some() {
                "latest_provider_usage".to_owned()
            } else {
                "none".to_owned()
            }
        }
        ProviderCalibrationMode::Calibrated => {
            if let Some((key, record)) = latest_usage_record.as_ref() {
                if usage_record_matches_current_projection(&input, key, record, now_unix_secs) {
                    "provider_usage_calibrated".to_owned()
                } else if record.is_stale(now_unix_secs, CALIBRATION_TTL_SECS)
                    || input
                        .projection_through_sequence_no
                        .is_some_and(|projection_sequence_no| {
                            record.is_stale_for_projection(projection_sequence_no)
                        })
                {
                    "stale_provider_usage".to_owned()
                } else if input.latest_usage_total_tokens.is_some() {
                    "usage_key_mismatch".to_owned()
                } else {
                    "missing_provider_usage".to_owned()
                }
            } else if input.latest_usage_total_tokens.is_some() {
                "missing_provider_usage_record".to_owned()
            } else {
                "none".to_owned()
            }
        }
    };

    ResolvedPressureCalibration {
        pressure_source,
        pressure_source_legacy_alias: pressure_source.legacy_alias().map(str::to_owned),
        calibration_source,
        calibration_note: None,
        calibrated_used_units: if pressure_source == ContextPressureSource::ProviderUsageCalibrated
        {
            input.latest_usage_total_tokens
        } else {
            None
        },
        calibrated_max_units: input.provider_max_context_units,
    }
}

fn usage_record_matches_current_projection(
    input: &PressureCalibrationInput,
    key: &ProviderUsageCalibrationKey,
    record: &ProviderUsageCalibrationRecord,
    now_unix_secs: u64,
) -> bool {
    if record.pressure_source_for(key, now_unix_secs, CALIBRATION_TTL_SECS)
        != ContextPressureSource::ProviderUsageCalibrated
    {
        return false;
    }

    !input
        .projection_through_sequence_no
        .is_some_and(|projection_sequence_no| {
            record.is_stale_for_projection(projection_sequence_no)
        })
}

fn decision_from_pressure_state(
    pressure_state: &str,
    used_context_units: u32,
    max_context_units: u32,
) -> ContextPressureDecisionKind {
    let normalized = pressure_state.to_ascii_lowercase();
    match normalized.as_str() {
        "critical" => ContextPressureDecisionKind::Critical,
        "warn" => ContextPressureDecisionKind::Warn,
        "retry_over_budget" => ContextPressureDecisionKind::RetryOverBudget,
        _ if used_context_units > max_context_units => ContextPressureDecisionKind::Critical,
        _ => ContextPressureDecisionKind::Normal,
    }
}

fn section_budget_map(policy: &ContextBudgetPolicy) -> BTreeMap<&str, &ContextSectionBudget> {
    policy
        .section_budgets
        .iter()
        .map(|budget| (budget.kind.as_str(), budget))
        .collect()
}

fn apply_section_budgets(
    sections: &mut [PromptSection],
    snapshots: &mut [PromptSectionSnapshot],
    section_budgets: &BTreeMap<&str, &ContextSectionBudget>,
    policy: &ContextBudgetPolicy,
    dropped_sections: &mut Vec<ContextDropReason>,
) {
    for (index, section) in sections.iter_mut().enumerate() {
        let snapshot = &mut snapshots[index];
        let section_budget = section_budgets.get(section.kind.as_str()).copied();
        let max_rendered_bytes = section_budget
            .and_then(|budget| budget.max_rendered_bytes)
            .or_else(|| section.kind.m1_budget_rendered_bytes(policy));
        snapshot.budget_rendered_bytes = max_rendered_bytes;
        snapshot.budget_source = budget_source_for_section(section.kind, section_budget).to_owned();

        if let Some(limit) = max_rendered_bytes {
            if section.content.len() > limit {
                section.content = truncate_to_bytes(&section.content, limit);
                snapshot.rendered_bytes = section.content.len();
                snapshot.state =
                    context_section_plan_state_as_str(ContextSectionPlanState::Truncated)
                        .to_owned();
                snapshot.reason_code = Some("section_cap_exceeded".to_owned());
                dropped_sections.push(ContextDropReason {
                    section_kind: snapshot.kind.clone(),
                    reason_code: "section_cap_exceeded".to_owned(),
                });
                continue;
            }
        }
        snapshot.rendered_bytes = section.content.len();
    }
}

fn trim_sections_to_pressure_budget(
    sections: &mut [PromptSection],
    snapshots: &mut [PromptSectionSnapshot],
    max_context_units: u32,
    total_used_units: &mut u32,
    dropped_sections: &mut Vec<ContextDropReason>,
) {
    trim_by_priority(
        sections,
        snapshots,
        max_context_units,
        total_used_units,
        dropped_sections,
        ContextSectionPriority::Low,
        "low_priority_trimmed",
    );
    trim_by_priority(
        sections,
        snapshots,
        max_context_units,
        total_used_units,
        dropped_sections,
        ContextSectionPriority::Medium,
        "budget_exhausted",
    );
    trim_by_priority(
        sections,
        snapshots,
        max_context_units,
        total_used_units,
        dropped_sections,
        ContextSectionPriority::High,
        "budget_exhausted",
    );
}

fn trim_by_priority(
    sections: &mut [PromptSection],
    snapshots: &mut [PromptSectionSnapshot],
    max_context_units: u32,
    total_used_units: &mut u32,
    dropped_sections: &mut Vec<ContextDropReason>,
    priority: ContextSectionPriority,
    reason_code: &str,
) {
    if *total_used_units <= max_context_units {
        return;
    }

    for index in (0..sections.len()).rev() {
        if *total_used_units <= max_context_units {
            return;
        }
        if sections[index].kind.m1_priority() != priority {
            continue;
        }
        if matches!(
            sections[index].kind.m1_priority(),
            ContextSectionPriority::Critical
        ) {
            continue;
        }
        if snapshots[index].state
            == context_section_plan_state_as_str(ContextSectionPlanState::Dropped)
        {
            continue;
        }
        *total_used_units =
            total_used_units.saturating_sub(estimated_section_units(&sections[index]));
        snapshots[index].state =
            context_section_plan_state_as_str(ContextSectionPlanState::Dropped).to_owned();
        snapshots[index].reason_code = Some(reason_code.to_owned());
        snapshots[index].rendered_bytes = 0;
        dropped_sections.push(ContextDropReason {
            section_kind: snapshots[index].kind.clone(),
            reason_code: reason_code.to_owned(),
        });
        sections[index].content.clear();
    }
}

fn latest_usage_record(
    input: &PressureCalibrationInput,
) -> Option<(ProviderUsageCalibrationKey, ProviderUsageCalibrationRecord)> {
    let key = pressure_calibration_key(input)?;
    let usage_key = ProviderUsageCalibrationKey {
        workspace_id: key.workspace_id.clone(),
        session_id: key.session_id.clone(),
        provider: input
            .latest_usage_provider
            .clone()
            .or_else(|| input.provider.clone())?,
        model: input
            .latest_usage_model
            .clone()
            .or_else(|| input.model.clone())?,
        policy_digest: input
            .latest_usage_policy_digest
            .clone()
            .unwrap_or_else(|| key.policy_digest.clone()),
        section_schema_revision: input
            .latest_usage_section_schema_revision
            .unwrap_or(key.section_schema_revision),
    };
    let record = ProviderUsageCalibrationRecord {
        key: usage_key,
        prompt_tokens: input.latest_usage_total_tokens?,
        estimated_context_units: input.latest_usage_total_tokens?,
        calibration_ratio_millis: 1_000,
        recorded_sequence_no: input.latest_usage_recorded_sequence_no.unwrap_or_default(),
        created_at_unix_secs: input
            .latest_usage_recorded_at_unix_secs
            .unwrap_or_else(now_unix_secs),
    };
    Some((key, record))
}

fn pressure_calibration_key(
    input: &PressureCalibrationInput,
) -> Option<ProviderUsageCalibrationKey> {
    Some(ProviderUsageCalibrationKey {
        workspace_id: input.workspace_id.clone()?,
        session_id: input.session_id.clone()?,
        provider: input.provider.clone()?,
        model: input.model.clone()?,
        policy_digest: input.policy_digest.clone()?,
        section_schema_revision: if input.section_schema_revision == 0 {
            SECTION_SCHEMA_REVISION
        } else {
            input.section_schema_revision
        },
    })
}

pub(crate) fn digest_context_budget_policy(policy: &ContextBudgetPolicy) -> String {
    let payload = serde_json::to_vec(policy).unwrap_or_default();
    format!("{:x}", Sha256::digest(payload))
}

fn now_unix_secs() -> u64 {
    match SystemTime::now().duration_since(SystemTime::UNIX_EPOCH) {
        Ok(duration) => duration.as_secs(),
        Err(_) => 0,
    }
}

fn estimated_used_units_from_sections(sections: &[PromptSection]) -> u32 {
    sections
        .iter()
        .filter(|section| !section.content.is_empty())
        .map(estimated_section_units)
        .sum()
}

fn estimated_section_units(section: &PromptSection) -> u32 {
    ((section.content.chars().count() + 3) / 4) as u32
}

fn snapshot_from_section(
    section: &PromptSection,
    section_budget: Option<&ContextSectionBudget>,
    policy: &ContextBudgetPolicy,
) -> PromptSectionSnapshot {
    PromptSectionSnapshot {
        kind: section.kind.as_str().to_owned(),
        evidence_class: section.evidence_class.as_str().to_owned(),
        rendered_bytes: section.content.len(),
        priority: section.kind.m1_priority().as_str().to_owned(),
        budget_source: budget_source_for_section(section.kind, section_budget).to_owned(),
        budget_rendered_bytes: section_budget
            .and_then(|budget| budget.max_rendered_bytes)
            .or_else(|| section.kind.m1_budget_rendered_bytes(policy)),
        state: context_section_plan_state_as_str(ContextSectionPlanState::Selected).to_owned(),
        reason_code: None,
    }
}

fn budget_source_for_section(
    kind: PromptSectionKind,
    section_budget: Option<&ContextSectionBudget>,
) -> &'static str {
    if section_budget.is_some() {
        "section_budget"
    } else if kind.m1_has_flat_policy_budget() {
        "flat_policy"
    } else if matches!(kind.m1_priority(), ContextSectionPriority::Critical) {
        "critical_uncapped"
    } else {
        "release_default"
    }
}

fn truncate_to_bytes(content: &str, max_bytes: usize) -> String {
    if content.len() <= max_bytes {
        return content.to_owned();
    }

    let mut end = max_bytes;
    while !content.is_char_boundary(end) {
        end -= 1;
    }
    content[..end].to_owned()
}

fn context_section_plan_state_as_str(state: ContextSectionPlanState) -> &'static str {
    match state {
        ContextSectionPlanState::Selected => "selected",
        ContextSectionPlanState::Truncated => "truncated",
        ContextSectionPlanState::Dropped => "dropped",
    }
}

trait PriorityName {
    fn as_str(self) -> &'static str;
}

impl PriorityName for ContextSectionPriority {
    fn as_str(self) -> &'static str {
        match self {
            ContextSectionPriority::Critical => "critical",
            ContextSectionPriority::High => "high",
            ContextSectionPriority::Medium => "medium",
            ContextSectionPriority::Low => "low",
        }
    }
}
