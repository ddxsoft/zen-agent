use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ContextBudgetPolicy, ContextDropReason, ContextPressureSource, ContextSectionBudget,
    ContextSectionPlanState, ContextSectionPriority, ProviderCalibrationMode,
};

use super::prompt_sections::{PromptSection, PromptSectionKind, PromptSectionSnapshot};
use crate::session::context_planning::estimator::{
    CharFallbackContextUnitEstimator, ContextUnitEstimator,
};

#[cfg(test)]
mod v024_t12_frontier_pressure_tests {
    use super::super::prompt_sections::PromptSectionEvidenceClass;
    use super::*;

    fn frontier() -> PromptSection {
        let body = serde_json::json!({"schema_version":1,"source_first_sequence_no":1,
            "source_last_sequence_no":1,"source_event_count":1,
            "summary":{"schema_version":1,"goal":[],"constraints":[{
                "stable_key":"quoted.constraints.original","value":"only workspace/a; no network",
                "source_range":{"start":1,"end":1}}],"decisions":[],"completed_work":[],
                "remaining_work":[],"material_tool_outcomes":[],"errors_and_risks":[],"durable_references":[]}});
        let payload: zen_agent_domain::FrontierProjectionPayloadV1 =
            serde_json::from_value(body).unwrap();
        payload.validate().unwrap();
        PromptSection {
            kind: PromptSectionKind::Compression,
            evidence_class: PromptSectionEvidenceClass::PromptProjection,
            content: format!(
                "\n\nZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n{}",
                serde_json::to_string(&payload).unwrap()
            ),
            origin: zen_agent_domain::ContextOrigin {
                source_item_id: Some("projection:compression".into()),
                source_sequence_start: Some(1),
                source_sequence_end: Some(1),
            },
        }
    }

    #[test]
    fn v024_t12_section_cap_leaves_atomic_frontier_for_planner_rejection() {
        let section = frontier();
        let mut policy = ContextBudgetPolicy::default();
        policy.section_budgets = vec![ContextSectionBudget {
            kind: "compression".into(),
            priority: ContextSectionPriority::High,
            max_rendered_bytes: Some(60),
            max_context_units: None,
        }];
        let output = ContextPressureController.apply(ContextPressureControllerInput {
            max_context_units: 800,
            used_context_units: 0,
            pressure_state: "normal".into(),
            context_budget_policy: policy,
            sections: vec![section.clone()],
        });
        assert_eq!(output.sections[0].content,section.content,
            "section cap must reach the planner as an indivisible required Frontier, never partial JSON");
    }

    #[test]
    fn v024_t12_pressure_cannot_drop_frontier_before_final_guard() {
        let section = frontier();
        let output = ContextPressureController.apply(ContextPressureControllerInput {
            max_context_units: 1,
            used_context_units: 0,
            pressure_state: "normal".into(),
            context_budget_policy: ContextBudgetPolicy::default(),
            sections: vec![section.clone()],
        });
        assert_eq!(
            output.sections[0].content, section.content,
            "pressure must be reported to the final guard instead of losing original facts"
        );
        assert_eq!(output.decision, ContextPressureDecisionKind::Critical);
    }
}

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
    pub current_used_units: Option<u32>,
    pub current_limit_units: Option<u32>,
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
    let pressure_source = if input.provider_max_context_units.is_some() {
        ContextPressureSource::ProviderMetadataEstimate
    } else {
        ContextPressureSource::HeuristicEstimate
    };
    let calibration_source = if input.latest_usage_total_tokens.is_some() {
        "latest_provider_usage_observation".to_owned()
    } else {
        "none".to_owned()
    };

    ResolvedPressureCalibration {
        pressure_source,
        pressure_source_legacy_alias: pressure_source.legacy_alias().map(str::to_owned),
        calibration_source,
        calibration_note: Some("pressure_source=current_request_estimate".to_owned()),
        current_used_units: None,
        current_limit_units: input.provider_max_context_units,
    }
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
    let required_knowledge = sections
        .iter()
        .find(|section| section.is_required_knowledge())
        .map(|section| {
            (
                section.content.len(),
                CharFallbackContextUnitEstimator.estimate_text(&section.content),
            )
        });
    let mut skill_blocks = 0_usize;
    let mut skill_bytes = 0;
    let mut skill_chars = 0;
    for (index, section) in sections.iter_mut().enumerate() {
        let snapshot = &mut snapshots[index];
        let section_budget = section_budgets.get(section.kind.as_str()).copied();
        let max_rendered_bytes = section_budget
            .and_then(|budget| budget.max_rendered_bytes)
            .or_else(|| section.kind.m1_budget_rendered_bytes(policy));
        snapshot.budget_rendered_bytes = max_rendered_bytes;
        snapshot.budget_source = budget_source_for_section(section.kind, section_budget).to_owned();

        // Each source is an entire attachment, including reference entries.
        // Charge the header only to the first survivor, after redaction.
        if section.kind == PromptSectionKind::Skill {
            let group = section.skill_attachment();
            let header = zen_agent_context::prompt_sections::LOADED_SKILL_BLOCKS_HEADER;
            let invalid = group.is_some() && !section.content.starts_with(header);
            if group.is_some() && !invalid && skill_bytes > 0 {
                section.content.drain(..header.len());
            }
            let blocks = skill_blocks.saturating_add(group.map_or(1, |(_, count)| count));
            let bytes = skill_bytes + section.content.len();
            let chars = skill_chars + section.content.chars().count();
            if invalid
                || blocks > policy.skill_block_limit
                || max_rendered_bytes.is_some_and(|limit| bytes > limit)
                || section_budget
                    .and_then(|budget| budget.max_context_units)
                    .is_some_and(|limit| chars.div_ceil(4) > limit as usize)
            {
                let reason = if section_budget
                    .is_some_and(|budget| budget.priority == ContextSectionPriority::Critical)
                {
                    "skill.required_context_exceeds_budget"
                } else {
                    "section_cap_exceeded"
                };
                section.content.clear();
                snapshot.state = "dropped".to_owned();
                snapshot.reason_code = Some(reason.to_owned());
                dropped_sections.push(ContextDropReason {
                    section_kind: snapshot.kind.clone(),
                    reason_code: reason.to_owned(),
                });
            } else {
                skill_blocks = blocks;
                skill_bytes = bytes;
                skill_chars = chars;
            }
            snapshot.rendered_bytes = section.content.len();
            continue;
        }

        // Pass protected content intact to the planner for admission or rejection.
        if section.must_preserve_content() {
            snapshot.rendered_bytes = section.content.len();
            continue;
        }

        // Required and optional hits share a single knowledge section budget.
        if section.kind == PromptSectionKind::Knowledge
            && required_knowledge.is_some_and(|(bytes, units)| {
                max_rendered_bytes.is_some_and(|limit| bytes + section.content.len() > limit)
                    || section_budget
                        .and_then(|budget| budget.max_context_units)
                        .is_some_and(|limit| {
                            units + CharFallbackContextUnitEstimator.estimate_text(&section.content)
                                > limit
                        })
            })
        {
            section.content.clear();
            snapshot.rendered_bytes = 0;
            snapshot.state =
                context_section_plan_state_as_str(ContextSectionPlanState::Dropped).to_owned();
            snapshot.reason_code = Some("section_cap_exceeded".to_owned());
            dropped_sections.push(ContextDropReason {
                section_kind: snapshot.kind.clone(),
                reason_code: "section_cap_exceeded".to_owned(),
            });
            continue;
        }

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
        if snapshots[index].priority != priority.name() {
            continue;
        }
        if sections[index].must_preserve_content()
            || matches!(
                sections[index].kind.m1_priority(),
                ContextSectionPriority::Critical
            )
        {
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

pub(crate) fn digest_context_budget_policy(policy: &ContextBudgetPolicy) -> String {
    let payload = serde_json::to_vec(policy).unwrap_or_default();
    format!("{:x}", Sha256::digest(payload))
}

fn estimated_used_units_from_sections(sections: &[PromptSection]) -> u32 {
    sections
        .iter()
        .filter(|section| !section.content.is_empty())
        .map(estimated_section_units)
        .sum()
}

fn estimated_section_units(section: &PromptSection) -> u32 {
    crate::extensions::skill_prompt_renderer::estimate_prompt_tokens_cjk_aware(&section.content)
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
        priority: section_budget
            .map_or_else(|| section.kind.m1_priority(), |budget| budget.priority)
            .name()
            .to_owned(),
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
    fn name(self) -> &'static str;
}

impl PriorityName for ContextSectionPriority {
    fn name(self) -> &'static str {
        match self {
            ContextSectionPriority::Critical => "critical",
            ContextSectionPriority::High => "high",
            ContextSectionPriority::Medium => "medium",
            ContextSectionPriority::Low => "low",
        }
    }
}
