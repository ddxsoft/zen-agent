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

#[cfg(test)]
mod tests {
    use super::{
        remeasure_context_plan, render_context_plan, CharFallbackContextUnitEstimator,
        ContextUnitEstimator,
    };
    use zen_agent_domain::{
        ChatCompletionRequest, ContextBudgetEnvelope, ContextCandidateId, ContextSourceKind,
        ModelMessage, ModelToolCall, PlannedContextItem, PromptAssemblyPlan, ToolInputSchema,
        ToolSpec,
    };

    fn item(
        id: &str,
        source: ContextSourceKind,
        content: &str,
        render_order: u16,
    ) -> PlannedContextItem {
        PlannedContextItem {
            candidate_id: ContextCandidateId::new(id).expect("fixture ID"),
            source,
            rendered_content: content.to_owned(),
            selected_units: content.chars().count().div_ceil(4) as u32,
            render_order,
        }
    }

    fn fixture_messages() -> Vec<ModelMessage> {
        vec![
            ModelMessage::system("legacy system"),
            ModelMessage::user("older user"),
            ModelMessage::assistant("completed assistant"),
            ModelMessage::user("current user"),
            ModelMessage::assistant_tool_calls(vec![ModelToolCall {
                tool_call_id: "call-1".to_owned(),
                tool_name: "alpha".to_owned(),
                arguments_json: "{\"q\":\"x\"}".to_owned(),
            }]),
            ModelMessage::tool("call-1", Some("alpha".to_owned()), "tool result"),
        ]
    }

    fn fixture_tools() -> Vec<ToolSpec> {
        vec![
            ToolSpec::native("beta", "beta tool", ToolInputSchema::object(vec![])),
            ToolSpec::native("alpha", "alpha tool", ToolInputSchema::object(vec![])),
        ]
    }

    fn complete_plan() -> PromptAssemblyPlan {
        PromptAssemblyPlan {
            selected: vec![
                item(
                    "tool-schema:alpha",
                    ContextSourceKind::ToolSchema,
                    "ignored",
                    8,
                ),
                item(
                    "message:active-tool-chain:000005",
                    ContextSourceKind::ActiveToolChain,
                    "trimmed tool result",
                    7,
                ),
                item(
                    "section:compression",
                    ContextSourceKind::SessionProjection,
                    "\n[projection]",
                    2,
                ),
                item(
                    "message:current-user:000003",
                    ContextSourceKind::CurrentUser,
                    "current user",
                    5,
                ),
                item(
                    "section:workspace",
                    ContextSourceKind::System,
                    "[system]",
                    1,
                ),
                item(
                    "message:replay:000001",
                    ContextSourceKind::Replay,
                    "older trimmed",
                    3,
                ),
                item(
                    "message:replay:000002",
                    ContextSourceKind::Replay,
                    "completed assistant",
                    4,
                ),
                item(
                    "message:active-tool-chain:000004",
                    ContextSourceKind::ActiveToolChain,
                    "",
                    6,
                ),
            ],
            decisions: Vec::new(),
            estimated_input_units: 20,
            remaining_units: 100,
            requires_reduction: false,
        }
    }

    fn envelope(protocol_overhead_units: u32) -> ContextBudgetEnvelope {
        ContextBudgetEnvelope {
            provider_window_units: 1_000,
            effective_window_units: 1_000,
            requested_output_units: 100,
            output_reserve_units: 100,
            provider_input_capacity_units: 900,
            tool_schema_reserve_units: 0,
            protocol_overhead_units,
            safety_margin_units: 0,
            hard_input_limit_units: 800,
            candidate_capacity_units: 800 - protocol_overhead_units,
            soft_trigger_units: 700,
            estimator_revision: 1,
            degraded_reason: None,
        }
    }

    #[test]
    fn renderer_builds_stable_system_messages_and_preserves_structured_message_fields() {
        let plan = complete_plan();
        let messages = fixture_messages();
        let tools = fixture_tools();
        let original_plan = plan.clone();
        let original_messages = messages.clone();
        let original_tools = tools.clone();

        let request =
            render_context_plan(&plan, &messages, &tools).expect("render complete context plan");
        assert_eq!(
            request.messages[0],
            ModelMessage::system("[system]\n[projection]")
        );
        assert_eq!(request.messages[1].role, messages[1].role);
        assert_eq!(request.messages[1].content, "older trimmed");
        assert_eq!(request.messages[2], messages[2]);
        assert_eq!(request.messages[3], messages[3]);
        assert_eq!(request.messages[4].tool_calls, messages[4].tool_calls);
        assert_eq!(request.messages[4].content, "");
        assert_eq!(request.messages[5].tool_call_id, messages[5].tool_call_id);
        assert_eq!(request.messages[5].tool_name, messages[5].tool_name);
        assert_eq!(request.messages[5].content, "trimmed tool result");
        assert_eq!(request.tools, vec![tools[1].clone()]);

        assert_eq!(plan, original_plan);
        assert_eq!(messages, original_messages);
        assert_eq!(tools, original_tools);
    }

    #[test]
    fn renderer_rejects_missing_or_mismatched_message_origins_and_duplicate_tools() {
        let messages = fixture_messages();
        let tools = fixture_tools();
        let missing = PromptAssemblyPlan {
            selected: vec![item(
                "message:replay:999999",
                ContextSourceKind::Replay,
                "missing",
                0,
            )],
            decisions: Vec::new(),
            estimated_input_units: 1,
            remaining_units: 1,
            requires_reduction: false,
        };
        assert!(render_context_plan(&missing, &messages, &tools).is_err());

        let mismatched = PromptAssemblyPlan {
            selected: vec![item(
                "message:replay:000003",
                ContextSourceKind::Replay,
                "current mislabeled replay",
                0,
            )],
            ..missing.clone()
        };
        assert!(render_context_plan(&mismatched, &messages, &tools).is_err());

        let duplicate_tools = vec![tools[1].clone(), tools[1].clone()];
        let tool_plan = PromptAssemblyPlan {
            selected: vec![item(
                "tool-schema:alpha",
                ContextSourceKind::ToolSchema,
                "ignored",
                0,
            )],
            ..missing
        };
        assert!(render_context_plan(&tool_plan, &messages, &duplicate_tools).is_err());
    }

    #[test]
    fn remeasurement_counts_protocol_and_tool_schema_once_and_preserves_signed_drift() {
        let messages = fixture_messages();
        let tools = fixture_tools();
        let mut plan = complete_plan();
        let request = render_context_plan(&plan, &messages, &tools).unwrap();
        let expected = CharFallbackContextUnitEstimator.estimate_request(&request, 7);
        plan.estimated_input_units = expected.total_input_units;

        let exact = remeasure_context_plan(
            &plan,
            &request,
            &envelope(7),
            &CharFallbackContextUnitEstimator,
        );
        assert_eq!(exact.rendered_input_units, expected.total_input_units);
        assert_eq!(exact.estimate.tool_schema_units, expected.tool_schema_units);
        assert_eq!(exact.estimate.protocol_overhead_units, 7);
        assert_eq!(exact.drift_units, 0);

        plan.estimated_input_units -= 1;
        let positive = remeasure_context_plan(
            &plan,
            &request,
            &envelope(7),
            &CharFallbackContextUnitEstimator,
        );
        assert_eq!(positive.drift_units, 1);
        assert_eq!(positive.rendered_input_units, expected.total_input_units);
    }

    #[test]
    fn output_reserve_never_enters_request_estimate_and_thresholds_are_evidence_only() {
        let request = ChatCompletionRequest {
            messages: vec![ModelMessage::user("threshold fixture")],
            tools: fixture_tools(),
        };
        let estimate = CharFallbackContextUnitEstimator.estimate_request(&request, 5);
        let plan = PromptAssemblyPlan {
            selected: Vec::new(),
            decisions: Vec::new(),
            estimated_input_units: estimate.total_input_units,
            remaining_units: 0,
            requires_reduction: false,
        };
        let mut first = envelope(5);
        first.requested_output_units = 10;
        first.output_reserve_units = 10;
        first.soft_trigger_units = estimate.total_input_units - 1;
        first.hard_input_limit_units = estimate.total_input_units - 1;
        let mut second = first.clone();
        second.requested_output_units = 400;
        second.output_reserve_units = 400;

        let left =
            remeasure_context_plan(&plan, &request, &first, &CharFallbackContextUnitEstimator);
        let right =
            remeasure_context_plan(&plan, &request, &second, &CharFallbackContextUnitEstimator);
        assert_eq!(left.estimate, right.estimate);
        assert_eq!(left.rendered_input_units, estimate.total_input_units);
        assert!(left.exceeds_soft_trigger);
        assert!(left.exceeds_hard_input_limit);
    }
}
