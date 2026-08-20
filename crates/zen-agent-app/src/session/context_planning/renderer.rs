use std::collections::BTreeMap;

use anyhow::{bail, Context, Result};
use zen_agent_domain::{
    ChatCompletionRequest, ContextBudgetEnvelope, ContextSourceKind, ModelMessage,
    PromptAssemblyPlan, ToolSpec,
};

use super::{
    candidate::{candidates_from_messages, source_render_rank},
    estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimate, ContextUnitEstimator},
};

pub fn render_context_plan(
    plan: &PromptAssemblyPlan,
    tail_messages: &[ModelMessage],
    tools: &[ToolSpec],
) -> Result<ChatCompletionRequest> {
    let mut ordered = plan.selected.iter().collect::<Vec<_>>();
    ordered.sort_by(|left, right| {
        (
            source_render_rank(left.source),
            left.render_order,
            &left.candidate_id,
        )
            .cmp(&(
                source_render_rank(right.source),
                right.render_order,
                &right.candidate_id,
            ))
    });

    let message_candidates =
        candidates_from_messages(tail_messages, &CharFallbackContextUnitEstimator);
    let message_origins = message_candidates
        .iter()
        .map(|candidate| {
            let source_item_id = candidate
                .origin
                .source_item_id
                .as_deref()
                .context("message candidate origin is missing")?;
            let index = source_item_id
                .strip_prefix("message-index:")
                .context("message candidate origin has an invalid prefix")?
                .parse::<usize>()
                .context("message candidate origin has an invalid index")?;
            Ok((candidate.id.as_str(), (candidate.source, index)))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;

    let mut tools_by_name = BTreeMap::new();
    for tool in tools {
        if tools_by_name.insert(tool.name.as_str(), tool).is_some() {
            bail!("duplicate provider-visible tool name `{}`", tool.name);
        }
    }

    let mut system_content = String::new();
    let mut rendered_messages = Vec::new();
    let mut rendered_tools = Vec::new();
    for item in ordered {
        let id = item.candidate_id.as_str();
        if id.starts_with("section:") {
            system_content.push_str(&item.rendered_content);
            continue;
        }
        if id.starts_with("message:") {
            let (expected_source, index) = message_origins
                .get(id)
                .copied()
                .with_context(|| format!("message candidate origin `{id}` is missing or stale"))?;
            if expected_source != item.source {
                bail!(
                    "message candidate origin `{id}` expected source `{}` but plan used `{}`",
                    expected_source.canonical_name(),
                    item.source.canonical_name()
                );
            }
            let mut message = tail_messages
                .get(index)
                .cloned()
                .with_context(|| format!("message candidate origin `{id}` is out of range"))?;
            message.content = item.rendered_content.clone();
            rendered_messages.push(message);
            continue;
        }
        if let Some(name) = id.strip_prefix("tool-schema:") {
            if item.source != ContextSourceKind::ToolSchema {
                bail!("tool candidate `{id}` has a mismatched source");
            }
            let tool = tools_by_name
                .get(name)
                .with_context(|| format!("selected tool candidate `{id}` is unavailable"))?;
            rendered_tools.push((*tool).clone());
            continue;
        }
        bail!("unsupported context candidate ID `{id}`");
    }

    let mut messages =
        Vec::with_capacity(rendered_messages.len() + usize::from(!system_content.is_empty()));
    if !system_content.is_empty() {
        messages.push(ModelMessage::system(system_content));
    }
    messages.extend(rendered_messages);
    Ok(ChatCompletionRequest {
        messages,
        tools: rendered_tools,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContextPlanRemeasurement {
    pub planned_input_units: u32,
    pub rendered_input_units: u32,
    pub drift_units: i64,
    pub exceeds_soft_trigger: bool,
    pub exceeds_hard_input_limit: bool,
    pub estimate: ContextUnitEstimate,
}

pub(crate) fn remeasure_context_plan(
    plan: &PromptAssemblyPlan,
    request: &ChatCompletionRequest,
    envelope: &ContextBudgetEnvelope,
    estimator: &dyn ContextUnitEstimator,
) -> ContextPlanRemeasurement {
    let estimate = estimator.estimate_request(request, envelope.protocol_overhead_units);
    ContextPlanRemeasurement {
        planned_input_units: plan.estimated_input_units,
        rendered_input_units: estimate.total_input_units,
        drift_units: i64::from(estimate.total_input_units) - i64::from(plan.estimated_input_units),
        exceeds_soft_trigger: estimate.total_input_units > envelope.soft_trigger_units,
        exceeds_hard_input_limit: estimate.total_input_units > envelope.hard_input_limit_units,
        estimate,
    }
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextPlanRemeasurementTestSnapshot {
    pub planned_input_units: u32,
    pub rendered_input_units: u32,
    pub drift_units: i64,
    pub exceeds_soft_trigger: bool,
    pub exceeds_hard_input_limit: bool,
    pub estimate: ContextUnitEstimate,
}

#[doc(hidden)]
pub fn remeasure_context_plan_for_test(
    plan: &PromptAssemblyPlan,
    request: &ChatCompletionRequest,
    envelope: &ContextBudgetEnvelope,
) -> ContextPlanRemeasurementTestSnapshot {
    let result = remeasure_context_plan(plan, request, envelope, &CharFallbackContextUnitEstimator);
    ContextPlanRemeasurementTestSnapshot {
        planned_input_units: result.planned_input_units,
        rendered_input_units: result.rendered_input_units,
        drift_units: result.drift_units,
        exceeds_soft_trigger: result.exceeds_soft_trigger,
        exceeds_hard_input_limit: result.exceeds_hard_input_limit,
        estimate: result.estimate,
    }
}
