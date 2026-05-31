use std::collections::BTreeMap;

use anyhow::{anyhow, Context};
use taiyi_llm_core::{
    LlmContentBlock, LlmMessage, LlmRequest, LlmRequestMetadata, LlmTool, LlmToolCall,
    LlmToolParameterSchema,
};
use zen_agent_domain::{
    ChatCompletionRequest, ModelMessage, ModelMessageRole, ModelToolCall, ToolInputSchema,
    ToolSpec,
};

pub struct RequestProjectionContext {
    pub request_id: Option<String>,
    pub provider_profile: Option<String>,
}

pub fn chat_request_to_llm_request(
    request: ChatCompletionRequest,
    context: RequestProjectionContext,
) -> anyhow::Result<LlmRequest> {
    let mut system = Vec::new();
    let mut messages = Vec::new();

    for message in request.messages {
        match message.role {
            ModelMessageRole::System => system.push(text_block(message.content)),
            ModelMessageRole::User => messages.push(LlmMessage::User {
                content: vec![text_block(message.content)],
            }),
            ModelMessageRole::Assistant => messages.push(project_assistant_message(message)?),
            ModelMessageRole::Tool => messages.push(LlmMessage::Tool {
                tool_call_id: message
                    .tool_call_id
                    .ok_or_else(|| anyhow!("tool message missing tool_call_id"))?,
                content: vec![text_block(message.content)],
            }),
        }
    }

    let mut tags = BTreeMap::from([("host".to_owned(), "zen-agent".to_owned())]);
    if let Some(provider_profile) = context.provider_profile {
        tags.insert("provider_profile".to_owned(), provider_profile);
    }

    Ok(LlmRequest {
        messages,
        system: if system.is_empty() { None } else { Some(system) },
        tools: request.tools.into_iter().map(project_tool_spec).collect(),
        response_format: None,
        temperature: None,
        max_tokens: None,
        metadata: LlmRequestMetadata {
            request_id: context.request_id,
            route_id: None,
            timeout_override_ms: None,
            cancellation: None,
            tags,
        },
    })
}

fn project_assistant_message(message: ModelMessage) -> anyhow::Result<LlmMessage> {
    let content = if message.content.is_empty() {
        None
    } else {
        Some(vec![text_block(message.content)])
    };

    Ok(LlmMessage::Assistant {
        content,
        tool_calls: message
            .tool_calls
            .into_iter()
            .map(project_tool_call)
            .collect::<anyhow::Result<Vec<_>>>()?,
    })
}

fn project_tool_call(tool_call: ModelToolCall) -> anyhow::Result<LlmToolCall> {
    Ok(LlmToolCall {
        id: tool_call.tool_call_id,
        name: tool_call.tool_name,
        arguments_json: serde_json::from_str(&tool_call.arguments_json)
            .with_context(|| "tool call arguments_json must be valid JSON")?,
    })
}

fn project_tool_spec(tool: ToolSpec) -> LlmTool {
    LlmTool {
        name: tool.name,
        description: Some(tool.description),
        parameters: LlmToolParameterSchema {
            schema: input_schema_to_json_schema(tool.input_schema),
        },
    }
}

fn input_schema_to_json_schema(input_schema: ToolInputSchema) -> serde_json::Value {
    let properties = input_schema
        .required_fields
        .iter()
        .map(|field| {
            (
                field.name.clone(),
                serde_json::json!({ "type": field.value_type }),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    let required = input_schema
        .required_fields
        .into_iter()
        .map(|field| serde_json::Value::String(field.name))
        .collect::<Vec<_>>();

    serde_json::json!({
        "type": "object",
        "properties": properties,
        "required": required,
    })
}

fn text_block(content: String) -> LlmContentBlock {
    LlmContentBlock::Text(content)
}
