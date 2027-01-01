use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Context, Result};
use zen_agent_domain::{
    ChatCompletionRequest, ContextBudgetPolicy, ContextCandidate, ContextCandidateId,
    ContextOrigin, ContextPlanningPolicyNormalizationReason, ContextPlanningRuntimeMode,
    ContextPolicySource, ContextSectionPriority, ContextSourceKind, ContextTrimStrategy,
    ModelMessage, ModelMessageRole, ToolSpec,
};

use super::estimator::ContextUnitEstimator;
use crate::prompt_sections::{
    normalize_prompt_sections, prompt_section_kind_for_test, PromptSection,
    PromptSectionEvidenceClass, PromptSectionKind,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextPlanningSeed {
    pub mode: ContextPlanningRuntimeMode,
    pub shadow_enabled: bool,
    pub pipeline_enabled: bool,
    pub normalization_reason: Option<ContextPlanningPolicyNormalizationReason>,
    pub policy_source: ContextPolicySource,
    pub envelope_input: ContextPlanningEnvelopeInput,
    pub candidates: Vec<ContextCandidate>,
    pub tail_messages: Vec<ModelMessage>,
}

impl ContextPlanningSeed {
    /// Pin the first dispatch for route fallback and subsequent tool steps.
    /// Slots are sorted in attachment order and refer to this turn only.
    #[doc(hidden)]
    pub fn pin_skill_attachments(&mut self, slots: &[usize]) {
        use crate::prompt_sections::{skill_attachment_ordinal, LOADED_SKILL_BLOCKS_HEADER};
        self.candidates.retain_mut(|candidate| {
            let Some(slot) = skill_attachment_ordinal(candidate.id.as_str()) else {
                return true;
            };
            let Ok(position) = slots.binary_search(&slot) else {
                return false;
            };
            if position == 0 && !candidate.content.starts_with(LOADED_SKILL_BLOCKS_HEADER) {
                candidate.content.insert_str(0, LOADED_SKILL_BLOCKS_HEADER);
                candidate.rendered_bytes = candidate.content.len();
                candidate.estimated_units = super::estimator::CharFallbackContextUnitEstimator
                    .estimate_text(&candidate.content);
            }
            candidate.required = true;
            candidate.min_units = candidate.estimated_units;
            true
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextPlanningEnvelopeInput {
    pub policy_max_context_units: Option<u32>,
    pub compaction_trigger_percent: u8,
    pub hard_limit_percent: u8,
}

pub fn seed_from_prompt_sections_and_messages(
    sections: &[PromptSection],
    messages: &[ModelMessage],
    policy: &ContextBudgetPolicy,
    estimator: &dyn ContextUnitEstimator,
) -> ContextPlanningSeed {
    let mut candidates = candidates_from_prompt_sections(sections, policy, estimator);
    candidates.extend(frontier_tail_candidates(messages, estimator));
    ContextPlanningSeed {
        mode: if policy.global_context_planner_shadow_enabled {
            ContextPlanningRuntimeMode::Shadow
        } else {
            ContextPlanningRuntimeMode::Legacy
        },
        shadow_enabled: policy.global_context_planner_shadow_enabled,
        pipeline_enabled: false,
        normalization_reason: None,
        policy_source: ContextPolicySource::ReleaseDefault,
        envelope_input: ContextPlanningEnvelopeInput {
            policy_max_context_units: policy.max_context_units,
            compaction_trigger_percent: policy.warn_context_percent,
            hard_limit_percent: policy.critical_context_percent,
        },
        candidates,
        tail_messages: messages.to_vec(),
    }
}

pub fn refresh_seed_for_messages(
    seed: &ContextPlanningSeed,
    messages: &[ModelMessage],
    estimator: &dyn ContextUnitEstimator,
) -> ContextPlanningSeed {
    let previous_system = concatenated_system_content(&seed.tail_messages);
    let current_system = concatenated_system_content(messages);
    // Only retained sections came from the raw seed. New sections, messages
    // and schemas are measured directly by this attempt's estimator.
    let retained_section = |original: &ContextCandidate| {
        let mut section = original.clone();
        section.estimated_units = estimator.effective_units(original.estimated_units);
        if original.required && original.min_units == original.estimated_units {
            section.min_units = section.estimated_units;
        }
        section
    };
    let mut candidates = if previous_system == current_system {
        seed.candidates
            .iter()
            .filter(|candidate| candidate.id.as_str().starts_with("section:"))
            .map(retained_section)
            .collect::<Vec<_>>()
    } else if messages.first().is_some_and(|message| {
        message.role == ModelMessageRole::System && Some(message) == seed.tail_messages.first()
    }) && seed
        .candidates
        .iter()
        .any(|c| c.id.as_str() == "section:workspace")
    {
        // Frontiers, summaries and wakeups can add independent system
        // messages. Keep the original section identities and replace only
        // the additions, even after an earlier attempt omitted all skills.
        let mut preserved = seed
            .candidates
            .iter()
            .filter(|candidate| {
                candidate.id.as_str().starts_with("section:")
                    && candidate.id.as_str() != "section:system-additions"
            })
            .map(retained_section)
            .collect::<Vec<_>>();
        let additions = concatenated_system_content(&messages[1..]);
        if !additions.is_empty() {
            preserved.push(candidate_from_rendered_content(
                "section:system-additions".to_owned(),
                ContextSourceKind::System,
                additions,
                ContextSectionPriority::Critical,
                true,
                None,
                None,
                ContextOrigin {
                    source_item_id: Some("message-system-additions".to_owned()),
                    source_sequence_start: None,
                    source_sequence_end: None,
                },
                ContextTrimStrategy::RejectIfOversized,
                estimator,
            ));
        }
        preserved
    } else if current_system.is_empty() {
        Vec::new()
    } else {
        vec![candidate_from_rendered_content(
            "section:system-current".to_owned(),
            ContextSourceKind::System,
            current_system,
            ContextSectionPriority::Critical,
            true,
            None,
            None,
            ContextOrigin {
                source_item_id: Some("message-system-current".to_owned()),
                source_sequence_start: None,
                source_sequence_end: None,
            },
            ContextTrimStrategy::RejectIfOversized,
            estimator,
        )]
    };
    candidates.extend(frontier_tail_candidates(messages, estimator));
    ContextPlanningSeed {
        mode: seed.mode,
        shadow_enabled: seed.shadow_enabled,
        pipeline_enabled: seed.pipeline_enabled,
        normalization_reason: seed.normalization_reason,
        policy_source: seed.policy_source,
        envelope_input: seed.envelope_input.clone(),
        candidates,
        tail_messages: messages.to_vec(),
    }
}

pub(crate) fn frontier_tail_candidates(
    messages: &[ModelMessage],
    estimator: &dyn ContextUnitEstimator,
) -> Vec<ContextCandidate> {
    // The Frontier already chose the retained replay suffix. The downstream
    // planner must not split its conversation turns to make the request fit.
    let has_frontier = messages
        .iter()
        .filter(|m| m.role == ModelMessageRole::System)
        .any(|m| {
            let lines = m.content.lines().collect::<Vec<_>>();
            lines.windows(2).any(|pair| {
                pair[0].trim() == "ZEN_AGENT_DETERMINISTIC_FRONTIER_V1"
                    && serde_json::from_str::<zen_agent_domain::FrontierProjectionPayloadV1>(
                        pair[1],
                    )
                    .is_ok_and(|payload| payload.validate().is_ok())
            })
        });
    let mut candidates = candidates_from_messages(messages, estimator);
    // A sensitive constraint leaves the original replay in place, without the
    // projection marker. It needs the same all-or-nothing protection.
    if has_frontier
        || candidates.iter().any(|candidate| {
            candidate.source == ContextSourceKind::Replay
                && candidate.required
                && crate::workflow::frontier::contains_secret_like(&candidate.content)
        })
    {
        for candidate in &mut candidates {
            if candidate.source == ContextSourceKind::Replay {
                candidate.required = true;
                candidate.min_units = candidate.estimated_units;
                candidate.trim_strategy = ContextTrimStrategy::RejectIfOversized;
            }
        }
    }
    candidates
}

pub fn disabled_seed_for_messages(
    messages: &[ModelMessage],
    estimator: &dyn ContextUnitEstimator,
) -> ContextPlanningSeed {
    ContextPlanningSeed {
        mode: ContextPlanningRuntimeMode::Legacy,
        shadow_enabled: false,
        pipeline_enabled: false,
        normalization_reason: None,
        policy_source: ContextPolicySource::ReleaseDefault,
        envelope_input: ContextPlanningEnvelopeInput {
            policy_max_context_units: None,
            compaction_trigger_percent: 70,
            hard_limit_percent: 90,
        },
        candidates: candidates_from_messages(messages, estimator),
        tail_messages: messages.to_vec(),
    }
}

pub fn candidate_from_system_note(
    content: &str,
    estimator: &dyn ContextUnitEstimator,
) -> ContextCandidate {
    candidate_from_rendered_content(
        "section:tool-use-exact-name-note".to_owned(),
        ContextSourceKind::System,
        content.to_owned(),
        ContextSectionPriority::Critical,
        true,
        None,
        None,
        ContextOrigin {
            source_item_id: Some("protocol:tool-use-exact-name-note".to_owned()),
            source_sequence_start: None,
            source_sequence_end: None,
        },
        ContextTrimStrategy::RejectIfOversized,
        estimator,
    )
}

fn concatenated_system_content(messages: &[ModelMessage]) -> String {
    messages
        .iter()
        .filter(|message| matches!(message.role, ModelMessageRole::System))
        .map(|message| message.content.as_str())
        .collect()
}

pub(crate) fn candidates_from_prompt_sections(
    sections: &[PromptSection],
    policy: &ContextBudgetPolicy,
    estimator: &dyn ContextUnitEstimator,
) -> Vec<ContextCandidate> {
    let mut ordered = sections
        .iter()
        .filter(|section| !section.content.is_empty())
        .collect::<Vec<_>>();
    ordered.sort_by(|left, right| {
        (
            left.kind.as_str(),
            left.origin.source_item_id.as_deref(),
            left.origin.source_sequence_start,
            left.origin.source_sequence_end,
            left.content.as_str(),
        )
            .cmp(&(
                right.kind.as_str(),
                right.origin.source_item_id.as_deref(),
                right.origin.source_sequence_start,
                right.origin.source_sequence_end,
                right.content.as_str(),
            ))
    });

    let mut counts = BTreeMap::<&str, usize>::new();
    for section in &ordered {
        *counts.entry(section.kind.as_str()).or_default() += 1;
    }
    let mut ordinals = BTreeMap::<&str, usize>::new();
    ordered
        .into_iter()
        .map(|section| {
            let kind_name = section.kind.as_str();
            let ordinal = ordinals.entry(kind_name).or_default();
            let id = if let Some((slot, _)) = section.skill_attachment() {
                crate::prompt_sections::skill_attachment_id(slot)
            } else if counts[kind_name] == 1 {
                format!("section:{kind_name}")
            } else {
                let id = format!("section:{kind_name}:{:04}", *ordinal);
                *ordinal += 1;
                id
            };
            let explicit_budget = policy
                .section_budgets
                .iter()
                .rev()
                .find(|budget| budget.kind == kind_name);
            let priority = explicit_budget
                .map(|budget| budget.priority)
                .unwrap_or_else(|| section.kind.m1_priority());
            let max_rendered_bytes = explicit_budget
                .and_then(|budget| budget.max_rendered_bytes)
                .or_else(|| section.kind.m1_budget_rendered_bytes(policy));
            let max_units = explicit_budget.and_then(|budget| budget.max_context_units);
            let (source, mut required, mut trim_strategy) = section_contract(section.kind);
            // Required sources and projections replacing user instructions
            // are invalid if the planner keeps only a prefix.
            if section.must_preserve_content()
                || (section.kind == PromptSectionKind::Skill
                    && priority == ContextSectionPriority::Critical)
            {
                required = true;
                trim_strategy = ContextTrimStrategy::RejectIfOversized;
            }
            candidate_from_rendered_content(
                id,
                source,
                section.content.clone(),
                priority,
                required,
                max_units,
                max_rendered_bytes,
                section.origin.clone(),
                trim_strategy,
                estimator,
            )
        })
        .collect()
}

fn active_tool_chain_start(messages: &[ModelMessage]) -> usize {
    let mut active_start = messages.len();
    for (index, message) in messages.iter().enumerate().rev() {
        let belongs_to_active_chain = matches!(message.role, ModelMessageRole::Tool)
            || (matches!(message.role, ModelMessageRole::Assistant)
                && !message.tool_calls.is_empty());
        if !belongs_to_active_chain {
            break;
        }
        active_start = index;
    }
    active_start
}

pub fn active_tool_schema_names(messages: &[ModelMessage]) -> BTreeSet<String> {
    let active_start = active_tool_chain_start(messages);
    let mut names = BTreeSet::new();
    for message in &messages[active_start..] {
        if let Some(name) = &message.tool_name {
            if !name.is_empty() {
                names.insert(name.clone());
            }
        }
        for call in &message.tool_calls {
            if !call.tool_name.is_empty() {
                names.insert(call.tool_name.clone());
            }
        }
    }
    names
}

pub(crate) fn message_origins(
    messages: &[ModelMessage],
) -> impl Iterator<Item = (usize, ContextSourceKind, ContextCandidateId)> + '_ {
    let active_start = active_tool_chain_start(messages);
    let current_user_index = messages[..active_start]
        .iter()
        .rposition(|message| matches!(message.role, ModelMessageRole::User));

    messages
        .iter()
        .enumerate()
        .filter(|(_, message)| !matches!(message.role, ModelMessageRole::System))
        .map(move |(index, _)| {
            let (source, prefix) = if index >= active_start {
                (
                    ContextSourceKind::ActiveToolChain,
                    "message:active-tool-chain:",
                )
            } else if Some(index) == current_user_index {
                (ContextSourceKind::CurrentUser, "message:current-user:")
            } else {
                (ContextSourceKind::Replay, "message:replay:")
            };
            let id = ContextCandidateId::new(format!("{prefix}{index:06}"))
                .expect("stable message candidate IDs are nonblank");
            (index, source, id)
        })
}

pub(crate) fn candidates_from_messages(
    messages: &[ModelMessage],
    estimator: &dyn ContextUnitEstimator,
) -> Vec<ContextCandidate> {
    message_origins(messages)
        .map(|(index, source, id)| {
            let message = &messages[index];
            let (priority, required, trim_strategy) = if source == ContextSourceKind::Replay {
                // A fold may also fail for size or coverage. Keep every explicit
                // instruction intact while allowing unrelated history to trim.
                let constraint = message.role == ModelMessageRole::User
                    && crate::workflow::frontier::is_protected_instruction(&message.content);
                (
                    ContextSectionPriority::Low,
                    constraint,
                    if constraint {
                        ContextTrimStrategy::RejectIfOversized
                    } else {
                        ContextTrimStrategy::OldestFrameFirst
                    },
                )
            } else {
                (
                    ContextSectionPriority::Critical,
                    true,
                    ContextTrimStrategy::RejectIfOversized,
                )
            };
            let source_item_id = format!("message-index:{index:06}");
            let request = ChatCompletionRequest {
                messages: vec![message.clone()],
                tools: Vec::new(),
            };
            let estimated_units = estimator.estimate_request(&request, 0).message_units;
            ContextCandidate {
                id,
                source,
                content: message.content.clone(),
                estimated_units,
                rendered_bytes: message.content.len(),
                priority,
                min_units: if required { estimated_units } else { 0 },
                max_units: None,
                max_rendered_bytes: None,
                required,
                freshness: i64::try_from(index).ok(),
                relevance_millis: None,
                origin: ContextOrigin {
                    source_item_id: Some(source_item_id),
                    source_sequence_start: None,
                    source_sequence_end: None,
                },
                trim_strategy,
            }
        })
        .collect()
}

pub fn candidates_from_tools(
    tools: &[ToolSpec],
    estimator: &dyn ContextUnitEstimator,
    active_tool_names: &BTreeSet<String>,
) -> Result<Vec<ContextCandidate>> {
    let mut ordered = tools.iter().collect::<Vec<_>>();
    ordered.sort_by(|left, right| left.name.cmp(&right.name));
    for pair in ordered.windows(2) {
        if pair[0].name == pair[1].name {
            bail!("duplicate provider-visible tool name `{}`", pair[0].name);
        }
    }
    ordered
        .into_iter()
        .map(|tool| {
            let required = active_tool_names.contains(&tool.name);
            let content = serde_json::to_string(&vec![tool.clone()])
                .with_context(|| format!("serialize tool schema `{}`", tool.name))?;
            let request = ChatCompletionRequest {
                messages: Vec::new(),
                tools: vec![tool.clone()],
            };
            let estimated_units = estimator.estimate_request(&request, 0).tool_schema_units;
            Ok(ContextCandidate {
                id: ContextCandidateId::new(format!("tool-schema:{}", tool.name))
                    .expect("stable tool candidate IDs are nonblank"),
                source: ContextSourceKind::ToolSchema,
                rendered_bytes: content.len(),
                content,
                estimated_units,
                priority: ContextSectionPriority::Critical,
                min_units: if required { estimated_units } else { 0 },
                max_units: None,
                max_rendered_bytes: None,
                required,
                freshness: None,
                relevance_millis: None,
                origin: ContextOrigin {
                    source_item_id: Some(tool.name.clone()),
                    source_sequence_start: None,
                    source_sequence_end: None,
                },
                trim_strategy: ContextTrimStrategy::DropUnusedToolsThenReject,
            })
        })
        .collect()
}

pub(crate) fn source_render_rank(source: ContextSourceKind) -> u16 {
    match source {
        ContextSourceKind::System => 10,
        ContextSourceKind::Profile => 20,
        ContextSourceKind::Skill => 30,
        ContextSourceKind::Memory => 40,
        ContextSourceKind::Knowledge => 50,
        ContextSourceKind::SessionProjection => 60,
        ContextSourceKind::Replay => 70,
        ContextSourceKind::CurrentUser => 80,
        ContextSourceKind::ActiveToolChain => 90,
        ContextSourceKind::ToolSchema => 100,
    }
}

fn section_contract(kind: PromptSectionKind) -> (ContextSourceKind, bool, ContextTrimStrategy) {
    match kind {
        PromptSectionKind::Workspace
        | PromptSectionKind::SelfImprovementPolicy
        | PromptSectionKind::ToolRules => (
            ContextSourceKind::System,
            true,
            ContextTrimStrategy::RejectIfOversized,
        ),
        PromptSectionKind::Compression
        | PromptSectionKind::Checkpoint
        | PromptSectionKind::Recovery => (
            ContextSourceKind::SessionProjection,
            false,
            ContextTrimStrategy::StructuredTrim,
        ),
        PromptSectionKind::Profile => (
            ContextSourceKind::Profile,
            false,
            ContextTrimStrategy::TailOrItemTrim,
        ),
        PromptSectionKind::Skill => (
            ContextSourceKind::Skill,
            false,
            ContextTrimStrategy::RejectIfOversized,
        ),
        PromptSectionKind::SkillIndex => (
            ContextSourceKind::Skill,
            false,
            ContextTrimStrategy::TailOrItemTrim,
        ),
        PromptSectionKind::Memory | PromptSectionKind::MemoryEvidence => (
            ContextSourceKind::Memory,
            false,
            ContextTrimStrategy::LowestValueFirst,
        ),
        PromptSectionKind::Knowledge | PromptSectionKind::ChannelEvidence => (
            ContextSourceKind::Knowledge,
            false,
            ContextTrimStrategy::LowestValueFirst,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn candidate_from_rendered_content(
    id: String,
    source: ContextSourceKind,
    content: String,
    priority: ContextSectionPriority,
    required: bool,
    max_units: Option<u32>,
    max_rendered_bytes: Option<usize>,
    origin: ContextOrigin,
    trim_strategy: ContextTrimStrategy,
    estimator: &dyn ContextUnitEstimator,
) -> ContextCandidate {
    let estimated_units = estimator.estimate_text(&content);
    ContextCandidate {
        id: ContextCandidateId::new(id).expect("stable section candidate IDs are nonblank"),
        source,
        rendered_bytes: content.len(),
        content,
        estimated_units,
        priority,
        min_units: if required { estimated_units } else { 0 },
        max_units,
        max_rendered_bytes,
        required,
        freshness: None,
        relevance_millis: None,
        origin,
        trim_strategy,
    }
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextCandidateSectionTestInput {
    pub kind: String,
    pub content: String,
    pub source_item_id: Option<String>,
    pub source_sequence_start: Option<i64>,
    pub source_sequence_end: Option<i64>,
}

#[doc(hidden)]
pub fn context_candidates_from_sections_for_test(
    sections: Vec<ContextCandidateSectionTestInput>,
    policy: ContextBudgetPolicy,
) -> Vec<ContextCandidate> {
    let sections = normalize_prompt_sections(
        sections
            .into_iter()
            .map(|section| PromptSection {
                kind: prompt_section_kind_for_test(&section.kind),
                evidence_class: PromptSectionEvidenceClass::Instruction,
                content: section.content,
                origin: ContextOrigin {
                    source_item_id: section.source_item_id,
                    source_sequence_start: section.source_sequence_start,
                    source_sequence_end: section.source_sequence_end,
                },
            })
            .collect(),
    );
    candidates_from_prompt_sections(
        &sections,
        &policy,
        &super::estimator::CharFallbackContextUnitEstimator,
    )
}

#[doc(hidden)]
pub fn context_candidates_from_messages_for_test(
    messages: &[ModelMessage],
) -> Vec<ContextCandidate> {
    candidates_from_messages(
        messages,
        &super::estimator::CharFallbackContextUnitEstimator,
    )
}

#[doc(hidden)]
pub fn context_candidates_from_tools_for_test(tools: &[ToolSpec]) -> Result<Vec<ContextCandidate>> {
    context_candidates_from_tools_with_active_names_for_test(tools, &BTreeSet::new())
}

#[doc(hidden)]
fn context_candidates_from_tools_with_active_names_for_test(
    tools: &[ToolSpec],
    active_tool_names: &BTreeSet<String>,
) -> Result<Vec<ContextCandidate>> {
    candidates_from_tools(
        tools,
        &super::estimator::CharFallbackContextUnitEstimator,
        active_tool_names,
    )
}

#[cfg(test)]
mod v024_t12_frontier_tail_tests {
    use super::*;
    use crate::context_planning::{
        estimator::CharFallbackContextUnitEstimator, planner::plan_context,
        renderer::render_context_plan,
    };
    use zen_agent_domain::{
        ContextBudgetEnvelope, ContextPlanningError, GlobalBudgetPlanInput, PromptAssemblyPlan,
    };

    fn fixture() -> (Vec<PromptSection>, Vec<ModelMessage>) {
        let payload:zen_agent_domain::FrontierProjectionPayloadV1=serde_json::from_value(serde_json::json!({
            "schema_version":1,"source_first_sequence_no":1,"source_last_sequence_no":1,"source_event_count":1,
            "summary":{"schema_version":1,"goal":[],"constraints":[{"stable_key":"quoted.constraints.original",
                "value":"only workspace/a; no network","source_range":{"start":1,"end":1}}],
                "decisions":[],"completed_work":[],"remaining_work":[],"material_tool_outcomes":[],
                "errors_and_risks":[],"durable_references":[]}})).unwrap();
        payload.validate().unwrap();
        let content = format!(
            "ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n{}",
            serde_json::to_string(&payload).unwrap()
        );
        let sections = vec![PromptSection {
            kind: PromptSectionKind::Compression,
            evidence_class: PromptSectionEvidenceClass::PromptProjection,
            content: content.clone(),
            origin: ContextOrigin {
                source_item_id: Some("projection:compression".into()),
                source_sequence_start: Some(1),
                source_sequence_end: Some(1),
            },
        }];
        let messages = vec![
            ModelMessage::system(content),
            ModelMessage::user("recent protected user"),
            ModelMessage::assistant("recent protected answer"),
            ModelMessage::user("previous question ".repeat(30)),
            ModelMessage::assistant("answer to the previous question"),
            ModelMessage::user("current question"),
        ];
        (sections, messages)
    }

    fn plan(
        seed: &ContextPlanningSeed,
        capacity: u32,
    ) -> std::result::Result<PromptAssemblyPlan, ContextPlanningError> {
        plan_context(GlobalBudgetPlanInput {
            candidates: seed.candidates.clone(),
            envelope: ContextBudgetEnvelope {
                provider_window_units: 1000,
                effective_window_units: 1000,
                requested_output_units: 100,
                output_reserve_units: 100,
                provider_input_capacity_units: 900,
                tool_schema_reserve_units: 0,
                protocol_overhead_units: 0,
                safety_margin_units: 0,
                hard_input_limit_units: capacity,
                candidate_capacity_units: capacity,
                soft_trigger_units: 700,
                estimator_revision: 1,
                degraded_reason: None,
            },
        })
    }

    fn assert_atomic(seed: ContextPlanningSeed) {
        let units = seed
            .candidates
            .iter()
            .map(|c| c.estimated_units)
            .sum::<u32>();
        let full = plan(&seed, units).unwrap();
        let rendered = render_context_plan(&full, &seed.tail_messages, &[]).unwrap();
        let expected = seed
            .tail_messages
            .iter()
            .filter(|m| m.role != ModelMessageRole::System)
            .collect::<Vec<_>>();
        let actual = rendered
            .messages
            .iter()
            .filter(|m| m.role != ModelMessageRole::System)
            .collect::<Vec<_>>();
        assert_eq!(
            actual, expected,
            "all retained Frontier tail messages must preserve order, roles and bytes"
        );
        assert!(
            matches!(
                plan(&seed, units - 1),
                Err(ContextPlanningError::CriticalInputExceedsBudget { .. })
            ),
            "the final planner must reject instead of separating retained user/assistant turns"
        );
    }

    #[test]
    fn rejected_constraint_keeps_the_whole_replay_after_provider_refresh() {
        let messages = vec![
            ModelMessage::user("only use token = PRIVATE_SENTINEL"),
            ModelMessage::assistant("prior response ".repeat(32)),
            ModelMessage::user("another question"),
            ModelMessage::assistant("answer"),
            ModelMessage::user("follow-up"),
        ];
        let seed = seed_from_prompt_sections_and_messages(
            &[],
            &messages,
            &ContextBudgetPolicy::default(),
            &CharFallbackContextUnitEstimator,
        );
        assert_atomic(refresh_seed_for_messages(
            &seed,
            &messages,
            &CharFallbackContextUnitEstimator,
        ));
    }

    #[test]
    fn ordinary_constraint_is_required_but_unrelated_replay_can_be_removed() {
        let messages = vec![
            ModelMessage::user("background ".repeat(256)),
            ModelMessage::assistant("unrelated answer"),
            ModelMessage::user("only change src/alpha.rs"),
            ModelMessage::assistant("acknowledged"),
            ModelMessage::user("follow-up"),
        ];
        let seed = seed_from_prompt_sections_and_messages(
            &[],
            &messages,
            &ContextBudgetPolicy::default(),
            &CharFallbackContextUnitEstimator,
        );
        let refreshed =
            refresh_seed_for_messages(&seed, &messages, &CharFallbackContextUnitEstimator);
        for seed in [seed, refreshed] {
            assert!(!seed.candidates[0].required && !seed.candidates[1].required);
            assert!(seed.candidates[2].required);
            assert_eq!(
                seed.candidates[2].trim_strategy,
                ContextTrimStrategy::RejectIfOversized
            );
            let units = seed.candidates[2..].iter().map(|c| c.estimated_units).sum();
            let planned = plan(&seed, units).unwrap();
            let request = render_context_plan(&planned, &seed.tail_messages, &[]).unwrap();
            assert!(request.messages.contains(&messages[2]));
            assert!(!request.messages.contains(&messages[0]));
        }
    }

    #[test]
    fn legacy_user_constraint_survives_planning_but_plain_history_remains_optional() {
        let (mut sections, _) = fixture();
        for (line, protected) in [
            ("- user: only change task-runner.rs", true),
            ("- user: multiline instruction\nnever modify tests", true),
            (
                "- user: Notes:\n- assistant: only change task-runner.rs",
                true,
            ),
            ("- user: Notes:\n- tool: never modify tests", true),
            ("- user: ordinary history", false),
            ("- assistant: only change task-runner.rs", false),
        ] {
            sections[0].content =
                format!("COMPRESSED CONTEXT\nEarlier transcript context:\n{line}\n");
            let seed = seed_from_prompt_sections_and_messages(
                &sections,
                &[],
                &ContextBudgetPolicy::default(),
                &CharFallbackContextUnitEstimator,
            );
            let candidate = &seed.candidates[0];
            assert_eq!(candidate.required, protected);
            if protected {
                assert_eq!(
                    candidate.trim_strategy,
                    ContextTrimStrategy::RejectIfOversized
                );
                assert!(matches!(
                    plan(&seed, candidate.estimated_units - 1),
                    Err(ContextPlanningError::CriticalInputExceedsBudget { .. })
                ));
            }
        }
    }

    #[test]
    fn v024_t12_persisted_frontier_tail_is_indivisible_under_pressure() {
        let (sections, messages) = fixture();
        assert_atomic(seed_from_prompt_sections_and_messages(
            &sections,
            &messages,
            &ContextBudgetPolicy::default(),
            &CharFallbackContextUnitEstimator,
        ));
    }

    #[test]
    fn v024_t12_provider_refresh_preserves_frontier_tail_for_both_system_paths() {
        let (sections, messages) = fixture();
        let seed = seed_from_prompt_sections_and_messages(
            &sections,
            &messages,
            &ContextBudgetPolicy::default(),
            &CharFallbackContextUnitEstimator,
        );
        assert_atomic(refresh_seed_for_messages(
            &seed,
            &messages,
            &CharFallbackContextUnitEstimator,
        ));
        let mut changed = messages.clone();
        changed[0].content = format!(
            "trusted operator note\n{}\nprovider protocol note",
            changed[0].content
        );
        assert_atomic(refresh_seed_for_messages(
            &seed,
            &changed,
            &CharFallbackContextUnitEstimator,
        ));
    }
}

#[cfg(test)]
mod adapter_tests {
    use super::{
        context_candidates_from_messages_for_test, context_candidates_from_sections_for_test,
        context_candidates_from_tools_for_test,
        context_candidates_from_tools_with_active_names_for_test, source_render_rank,
        ContextCandidateSectionTestInput,
    };
    use crate::context_planning::estimator::{
        CharFallbackContextUnitEstimator, ContextUnitEstimate, ContextUnitEstimator,
    };
    use std::collections::BTreeSet;
    use zen_agent_domain::ChatCompletionRequest;
    use zen_agent_domain::{
        ContextBudgetPolicy, ContextSectionBudget, ContextSectionPriority, ContextSourceKind,
        ContextTrimStrategy, ModelMessage, ModelToolCall, ToolInputSchema, ToolSpec,
    };

    fn estimate_request_units_for_test(
        request: &ChatCompletionRequest,
        protocol_overhead_units: u32,
    ) -> ContextUnitEstimate {
        CharFallbackContextUnitEstimator.estimate_request(request, protocol_overhead_units)
    }

    fn estimate_messages_units_for_test(messages: &[ModelMessage]) -> u32 {
        let request = ChatCompletionRequest {
            messages: messages.to_vec(),
            tools: Vec::new(),
        };
        CharFallbackContextUnitEstimator
            .estimate_request(&request, 0)
            .message_units
    }

    fn section(kind: &str, content: &str) -> ContextCandidateSectionTestInput {
        ContextCandidateSectionTestInput {
            kind: kind.to_owned(),
            content: content.to_owned(),
            source_item_id: Some(format!("source:{kind}")),
            source_sequence_start: None,
            source_sequence_end: None,
        }
    }

    #[test]
    fn prompt_sections_map_to_stable_sources_requirements_and_trim_strategies() {
        let cases = [
            (
                "workspace",
                ContextSourceKind::System,
                true,
                ContextTrimStrategy::RejectIfOversized,
            ),
            (
                "self_improvement_policy",
                ContextSourceKind::System,
                true,
                ContextTrimStrategy::RejectIfOversized,
            ),
            (
                "tool_rules",
                ContextSourceKind::System,
                true,
                ContextTrimStrategy::RejectIfOversized,
            ),
            (
                "compression",
                ContextSourceKind::SessionProjection,
                false,
                ContextTrimStrategy::StructuredTrim,
            ),
            (
                "checkpoint",
                ContextSourceKind::SessionProjection,
                false,
                ContextTrimStrategy::StructuredTrim,
            ),
            (
                "recovery",
                ContextSourceKind::SessionProjection,
                false,
                ContextTrimStrategy::StructuredTrim,
            ),
            (
                "profile",
                ContextSourceKind::Profile,
                false,
                ContextTrimStrategy::TailOrItemTrim,
            ),
            (
                "skill",
                ContextSourceKind::Skill,
                false,
                ContextTrimStrategy::RejectIfOversized,
            ),
            (
                "skill_index",
                ContextSourceKind::Skill,
                false,
                ContextTrimStrategy::TailOrItemTrim,
            ),
            (
                "memory",
                ContextSourceKind::Memory,
                false,
                ContextTrimStrategy::LowestValueFirst,
            ),
            (
                "memory_evidence",
                ContextSourceKind::Memory,
                false,
                ContextTrimStrategy::LowestValueFirst,
            ),
            (
                "knowledge",
                ContextSourceKind::Knowledge,
                false,
                ContextTrimStrategy::LowestValueFirst,
            ),
            (
                "channel_evidence",
                ContextSourceKind::Knowledge,
                false,
                ContextTrimStrategy::LowestValueFirst,
            ),
        ];
        let inputs = cases
            .iter()
            .map(|(kind, _, _, _)| section(kind, &format!("content:{kind}")))
            .collect();
        let candidates = context_candidates_from_sections_for_test(
            inputs,
            ContextBudgetPolicy::legacy_default(),
        );

        assert_eq!(candidates.len(), cases.len());
        for (kind, source, required, trim) in cases {
            let candidate = candidates
                .iter()
                .find(|candidate| {
                    candidate
                        .id
                        .as_str()
                        .starts_with(&format!("section:{kind}"))
                })
                .unwrap_or_else(|| panic!("candidate for {kind}"));
            assert_eq!(candidate.source, source, "source for {kind}");
            assert_eq!(candidate.required, required, "required for {kind}");
            assert_eq!(candidate.trim_strategy, trim, "trim for {kind}");
        }
    }

    #[test]
    fn explicit_section_policy_overrides_priority_and_preserves_both_caps_and_origin() {
        let mut policy = ContextBudgetPolicy::legacy_default();
        policy.section_budgets = vec![ContextSectionBudget {
            kind: "checkpoint".to_owned(),
            priority: ContextSectionPriority::Critical,
            max_rendered_bytes: Some(17),
            max_context_units: Some(5),
        }];
        let mut input = section("checkpoint", "checkpoint content");
        input.source_item_id = Some("projection:checkpoint:7".to_owned());
        input.source_sequence_start = Some(10);
        input.source_sequence_end = Some(20);

        let candidate = context_candidates_from_sections_for_test(vec![input], policy)
            .pop()
            .expect("checkpoint candidate");
        assert_eq!(candidate.priority, ContextSectionPriority::Critical);
        assert_eq!(candidate.max_rendered_bytes, Some(17));
        assert_eq!(candidate.max_units, Some(5));
        assert!(
            !candidate.required,
            "critical priority must not imply required"
        );
        assert_eq!(
            candidate.origin.source_item_id.as_deref(),
            Some("projection:checkpoint:7")
        );
        assert_eq!(candidate.origin.source_sequence_start, Some(10));
        assert_eq!(candidate.origin.source_sequence_end, Some(20));

        for (max_rendered_bytes, max_context_units) in [(Some(9), None), (None, Some(3))] {
            let mut policy = ContextBudgetPolicy::legacy_default();
            policy.section_budgets = vec![ContextSectionBudget {
                kind: "knowledge".to_owned(),
                priority: ContextSectionPriority::High,
                max_rendered_bytes,
                max_context_units,
            }];
            let candidate = context_candidates_from_sections_for_test(
                vec![section("knowledge", "knowledge")],
                policy,
            )
            .pop()
            .expect("knowledge candidate");
            assert_eq!(candidate.max_rendered_bytes, max_rendered_bytes);
            assert_eq!(candidate.max_units, max_context_units);
        }
    }

    #[test]
    fn optional_empty_sections_are_omitted_and_section_permutations_are_stable() {
        let policy = ContextBudgetPolicy::legacy_default();
        let first = vec![
            section("memory", "memory"),
            section("knowledge", "knowledge"),
            section("profile", ""),
            section("skill", "skill"),
        ];
        let mut second = first.clone();
        second.reverse();

        let left = context_candidates_from_sections_for_test(first, policy.clone());
        let right = context_candidates_from_sections_for_test(second, policy);
        assert_eq!(left, right);
        assert_eq!(left.len(), 3);
    }

    #[test]
    fn messages_classify_replay_current_user_and_active_tool_chain_with_stable_ids() {
        let messages = vec![
            ModelMessage::system("legacy system"),
            ModelMessage::user("older user"),
            ModelMessage::assistant("completed assistant"),
            ModelMessage::user("current user"),
            ModelMessage::assistant_tool_calls(vec![ModelToolCall {
                tool_call_id: "call-1".to_owned(),
                tool_name: "lookup".to_owned(),
                arguments_json: "{\"q\":\"x\"}".to_owned(),
            }]),
            ModelMessage::tool("call-1", Some("lookup".to_owned()), "tool result"),
        ];

        let candidates = context_candidates_from_messages_for_test(&messages);
        assert_eq!(
            candidates.len(),
            5,
            "system message is supplied by sections"
        );
        assert_eq!(candidates[0].source, ContextSourceKind::Replay);
        assert!(candidates[0].id.as_str().starts_with("message:replay:"));
        assert_eq!(candidates[1].source, ContextSourceKind::Replay);
        assert_eq!(candidates[2].source, ContextSourceKind::CurrentUser);
        assert!(candidates[2].required);
        assert!(candidates[2]
            .id
            .as_str()
            .starts_with("message:current-user:"));
        for candidate in &candidates[3..] {
            assert_eq!(candidate.source, ContextSourceKind::ActiveToolChain);
            assert!(candidate.required);
            assert!(candidate
                .id
                .as_str()
                .starts_with("message:active-tool-chain:"));
            assert!(candidate.estimated_units >= 1);
        }
        assert_eq!(
            candidates[3].estimated_units,
            estimate_messages_units_for_test(&[messages[4].clone()]),
            "assistant tool-call metadata is included in the singleton estimate"
        );
        assert_eq!(
            candidates[4].estimated_units,
            estimate_messages_units_for_test(&[messages[5].clone()]),
            "tool result identifiers are included in the singleton estimate"
        );
        assert_eq!(
            candidates[4].origin.source_item_id.as_deref(),
            Some("message-index:000005")
        );
    }

    #[test]
    fn unused_visible_tools_are_droppable_schema_candidates_and_render_ranks_are_frozen() {
        let tools = vec![
            ToolSpec::native("zeta", "z tool", ToolInputSchema::object(vec![])),
            ToolSpec::native("alpha", "a tool", ToolInputSchema::object(vec![])),
        ];
        let candidates = context_candidates_from_tools_for_test(&tools).expect("tool candidates");
        assert_eq!(
            candidates
                .iter()
                .map(|candidate| candidate.id.as_str())
                .collect::<Vec<_>>(),
            vec!["tool-schema:alpha", "tool-schema:zeta"]
        );
        for candidate in &candidates {
            assert_eq!(candidate.source, ContextSourceKind::ToolSchema);
            assert!(!candidate.required);
            assert_eq!(candidate.min_units, 0);
            assert_eq!(
                candidate.trim_strategy,
                ContextTrimStrategy::DropUnusedToolsThenReject
            );
            assert_eq!(candidate.rendered_bytes, candidate.content.len());
            let tool_name = candidate.id.as_str().trim_start_matches("tool-schema:");
            let tool = tools
                .iter()
                .find(|tool| tool.name == tool_name)
                .expect("matching tool fixture");
            let estimate = estimate_request_units_for_test(
                &zen_agent_domain::ChatCompletionRequest {
                    messages: Vec::new(),
                    tools: vec![tool.clone()],
                },
                0,
            );
            assert_eq!(candidate.estimated_units, estimate.tool_schema_units);
        }

        let active = context_candidates_from_tools_with_active_names_for_test(
            &tools,
            &BTreeSet::from(["zeta".to_owned()]),
        )
        .expect("active tool candidates");
        let zeta = active
            .iter()
            .find(|candidate| candidate.id.as_str() == "tool-schema:zeta")
            .expect("zeta");
        let alpha = active
            .iter()
            .find(|candidate| candidate.id.as_str() == "tool-schema:alpha")
            .expect("alpha");
        assert!(zeta.required);
        assert_eq!(zeta.min_units, zeta.estimated_units);
        assert!(!alpha.required);
        assert_eq!(alpha.min_units, 0);

        let ranks = [
            (ContextSourceKind::System, 10),
            (ContextSourceKind::Profile, 20),
            (ContextSourceKind::Skill, 30),
            (ContextSourceKind::Memory, 40),
            (ContextSourceKind::Knowledge, 50),
            (ContextSourceKind::SessionProjection, 60),
            (ContextSourceKind::Replay, 70),
            (ContextSourceKind::CurrentUser, 80),
            (ContextSourceKind::ActiveToolChain, 90),
            (ContextSourceKind::ToolSchema, 100),
        ];
        for (source, expected) in ranks {
            assert_eq!(source_render_rank(source), expected);
        }
    }
}
