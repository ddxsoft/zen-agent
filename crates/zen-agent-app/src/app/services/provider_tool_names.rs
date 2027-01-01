use std::collections::HashMap;

use anyhow::{anyhow, Result};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, EffectiveToolNamePolicy,
    ToolNameProjectionSnapshot, ToolNameResolutionDisposition, ToolSpec,
};

pub(crate) struct PreparedProviderToolRequest {
    pub request: ChatCompletionRequest,
    pub canonical_tools: Vec<ToolSpec>,
    pub projection: ToolNameProjectionSnapshot,
}

pub(crate) fn prepare_provider_tool_request(
    request: ChatCompletionRequest,
    policy: EffectiveToolNamePolicy,
) -> Result<PreparedProviderToolRequest> {
    let canonical_names = request
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<Vec<_>>();
    let projection = ToolNameProjectionSnapshot::build(policy, &canonical_names)?;
    project_provider_tool_request(request, projection)
}

pub(crate) fn project_provider_tool_request(
    mut request: ChatCompletionRequest,
    projection: ToolNameProjectionSnapshot,
) -> Result<PreparedProviderToolRequest> {
    let canonical_tools = request.tools.clone();
    for tool in &mut request.tools {
        let wire_name = projection
            .wire_for_canonical(&tool.name)
            .ok_or_else(|| anyhow!("provider_tool_name_projection_failed: missing mapping"))?
            .to_owned();
        tool.name = wire_name.clone();
        if !tool.description.contains("exact name") {
            tool.description.push_str(&format!(
                " Call this tool only with the exact name `{wire_name}`. Do not use prefixes or toolset labels as the tool name."
            ));
        }
    }

    // A retired tool can have a canonical name equal to a current wire name.
    // Check both sides of every exchange against the full catalog and history
    // before the planner uses these names to identify active schemas.
    let mut history_owners = HashMap::new();
    for message in &mut request.messages {
        for name in message
            .tool_calls
            .iter_mut()
            .map(|call| &mut call.tool_name)
            .chain(&mut message.tool_name)
        {
            let wire = projection.wire_for_history(name);
            let owner = history_owners.entry(wire.clone()).or_insert_with(|| {
                let resolved = projection.resolve_returned_name(&wire);
                if resolved.disposition == ToolNameResolutionDisposition::WireExact {
                    resolved.canonical_or_raw_name
                } else {
                    name.clone()
                }
            });
            if owner != name {
                return Err(anyhow!(
                    "provider_tool_name_projection_failed: ambiguous history name"
                ));
            }
            *name = wire;
        }
    }

    let projection = restrict_to_request_tools(&request, &projection)?;
    Ok(PreparedProviderToolRequest {
        request,
        canonical_tools,
        projection,
    })
}

fn restrict_to_request_tools(
    request: &ChatCompletionRequest,
    projection: &ToolNameProjectionSnapshot,
) -> Result<ToolNameProjectionSnapshot> {
    let names = request
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<Vec<_>>();
    projection.restrict_to_wire_names(&names)
}

impl PreparedProviderToolRequest {
    /// Freeze the rendered tool set without re-encoding history or schemas.
    pub(crate) fn into_rendered_subset(mut self) -> Result<Self> {
        self.projection = restrict_to_request_tools(&self.request, &self.projection)?;
        let selected = self.projection.callable_canonical_names();
        if !selected
            .iter()
            .eq(self.canonical_tools.iter().map(|tool| &tool.name))
        {
            let mut tools = self
                .canonical_tools
                .into_iter()
                .map(|tool| (tool.name.clone(), tool))
                .collect::<HashMap<_, _>>();
            self.canonical_tools = selected
                .iter()
                .map(|name| {
                    tools.remove(name).ok_or_else(|| {
                        anyhow!("provider_tool_name_projection_failed: missing canonical tool")
                    })
                })
                .collect::<Result<_>>()?;
        }
        Ok(self)
    }
}

pub(crate) fn decode_provider_tool_result(
    mut result: ChatCompletionResult,
    projection: &ToolNameProjectionSnapshot,
) -> ChatCompletionResult {
    if let ChatCompletionOutcome::ToolCalls { tool_calls } = &mut result.outcome {
        for call in tool_calls {
            let resolved = projection.resolve_returned_name(&call.tool_name);
            if resolved.disposition == ToolNameResolutionDisposition::WireExact {
                call.tool_name = resolved.canonical_or_raw_name;
                continue;
            }
            // Untrusted names can be valid canonical names or special commands.
            // Keep the ordinary rejection path, without persisting the arguments
            // or pinning an unadvertised schema as active in the following turn.
            call.arguments_json =
                if call.tool_name.starts_with("mcp.") || call.tool_name.starts_with("mcp_") {
                    super::tool::ToolService::mcp_stored_input(&call.arguments_json)
                } else {
                    "{}".to_owned()
                };
            call.tool_name = projection.rejected_tool_label(&call.tool_name);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::{ModelMessage, ModelToolCall};

    #[test]
    fn hidden_history_tool_keeps_a_safe_wire_name_without_becoming_callable() -> Result<()> {
        let policy = EffectiveToolNamePolicy::ProviderSafeV1;
        let name = "native.fs.list";
        let old = ToolNameProjectionSnapshot::build(policy, &[name.into()])?;
        let request = ChatCompletionRequest {
            tools: vec![],
            messages: vec![
                ModelMessage::assistant_tool_calls(vec![ModelToolCall {
                    tool_call_id: "call1".into(),
                    tool_name: name.into(),
                    arguments_json: "{}".into(),
                }]),
                ModelMessage::tool("call1", Some(name.into()), "result"),
                ModelMessage::user("next turn"),
            ],
        };
        let prepared = prepare_provider_tool_request(request, policy)?;
        assert!(prepared.request.tools.is_empty());
        assert!(prepared.projection.wire_for_canonical(name).is_none());
        let wire = old.wire_for_canonical(name).unwrap();
        assert_eq!(prepared.request.messages[0].tool_calls[0].tool_name, wire);
        assert_eq!(
            prepared.request.messages[1].tool_name.as_deref(),
            Some(wire)
        );
        Ok(())
    }
}
