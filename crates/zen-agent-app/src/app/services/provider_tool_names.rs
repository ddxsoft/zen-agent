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
            call.tool_name = projection.wire_for_history(&call.tool_name);
        }
        if let Some(tool_name) = message.tool_name.as_mut() {
            *tool_name = projection.wire_for_history(tool_name);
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
