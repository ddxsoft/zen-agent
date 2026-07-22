use anyhow::Result;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, EffectiveToolNamePolicy,
    ToolNameProjectionSnapshot, ToolSpec,
};

pub(crate) struct PreparedProviderToolRequest {
    pub request: ChatCompletionRequest,
    pub canonical_tools: Vec<ToolSpec>,
    pub projection: ToolNameProjectionSnapshot,
}

pub(crate) fn prepare_provider_tool_request(
    mut request: ChatCompletionRequest,
    policy: EffectiveToolNamePolicy,
) -> Result<PreparedProviderToolRequest> {
    let canonical_tools = request.tools.clone();
    let canonical_names = canonical_tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<Vec<_>>();
    let projection = ToolNameProjectionSnapshot::build(policy, &canonical_names)?;

    for tool in &mut request.tools {
        let canonical_name = tool.name.clone();
        let wire_name = projection
            .wire_for_canonical(&canonical_name)
            .expect("projection contains every request tool")
            .to_owned();
        tool.name = wire_name.clone();
        if !tool.description.contains("exact name") {
            tool.description.push_str(&format!(
                " Call this tool only with the exact name `{wire_name}`. Do not use prefixes or toolset labels as the tool name."
            ));
        }
    }

    for message in &mut request.messages {
        for call in &mut message.tool_calls {
            if let Some(wire_name) = projection.wire_for_canonical(&call.tool_name) {
                call.tool_name = wire_name.to_owned();
            }
        }
        if let Some(tool_name) = message.tool_name.as_mut() {
            if let Some(wire_name) = projection.wire_for_canonical(tool_name) {
                *tool_name = wire_name.to_owned();
            }
        }
    }

    Ok(PreparedProviderToolRequest {
        request,
        canonical_tools,
        projection,
    })
}

pub(crate) fn decode_provider_tool_result(
    mut result: ChatCompletionResult,
    projection: &ToolNameProjectionSnapshot,
) -> ChatCompletionResult {
    if let ChatCompletionOutcome::ToolCalls { tool_calls } = &mut result.outcome {
        for call in tool_calls {
            call.tool_name = projection
                .resolve_returned_name(&call.tool_name)
                .canonical_or_raw_name;
        }
    }
    result
}
