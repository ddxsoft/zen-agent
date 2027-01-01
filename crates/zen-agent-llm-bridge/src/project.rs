use std::collections::BTreeMap;

use anyhow::{anyhow, Context};
use taiyi_llm_core::{
    LlmContentBlock, LlmMessage, LlmRequest, LlmRequestMetadata, LlmResponse, LlmTool, LlmToolCall,
    LlmToolParameterSchema,
};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelMessageRole, ModelToolCall, NormalizedProviderError, ToolInputSchema, ToolSpec,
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
        system: if system.is_empty() {
            None
        } else {
            Some(system)
        },
        tools: request.tools.into_iter().map(project_tool_spec).collect(),
        response_format: None,
        temperature: None,
        max_tokens: None,
        metadata: LlmRequestMetadata {
            request_id: context.request_id,
            route_id: None,
            timeout_override_ms: None,
            total_timeout_ms: None,
            cancellation: None,
            tags,
            ..Default::default()
        },
        ..Default::default()
    })
}

pub fn llm_response_to_chat_result(response: LlmResponse) -> anyhow::Result<ChatCompletionResult> {
    if !response.message.tool_calls.is_empty() {
        let tool_calls = response
            .message
            .tool_calls
            .into_iter()
            .map(|tool_call| {
                serde_json::to_string(&tool_call.arguments_json)
                    .map(|arguments_json| ModelToolCall {
                        tool_call_id: tool_call.id,
                        tool_name: tool_call.name,
                        arguments_json,
                    })
                    .map_err(anyhow::Error::from)
            })
            .collect::<anyhow::Result<Vec<_>>>()?;

        return Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::ToolCalls { tool_calls },
        });
    }

    let (content, reasoning_content) = response_text_and_reasoning(response.message.content)?;
    if content.is_empty() {
        return Err(NormalizedProviderError::schema_mismatch(
            "provider response had no assistant content or tool calls",
        )
        .into());
    }

    Ok(ChatCompletionResult {
        outcome: ChatCompletionOutcome::FinalAssistantMessage {
            assistant_message: ModelMessage::assistant(content)
                .with_reasoning_content(reasoning_content),
        },
    })
}

fn project_assistant_message(message: ModelMessage) -> anyhow::Result<LlmMessage> {
    let mut blocks = Vec::new();
    if let Some(reasoning) = message.reasoning_content.filter(|text| !text.is_empty()) {
        blocks.push(LlmContentBlock::Thinking(reasoning));
    }
    if !message.content.is_empty() {
        blocks.push(text_block(message.content));
    }
    let content = if blocks.is_empty() {
        None
    } else {
        Some(blocks)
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
    if let Some(schema) = input_schema.raw_json_schema {
        return schema;
    }
    let properties = input_schema
        .required_fields
        .iter()
        .chain(input_schema.optional_fields.iter())
        .map(|field| {
            (
                field.name.clone(),
                serde_json::json!({ "type": json_schema_type(&field.value_type) }),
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
        "additionalProperties": false,
    })
}

fn text_block(content: String) -> LlmContentBlock {
    LlmContentBlock::Text(content)
}

fn json_schema_type(value_type: &str) -> &str {
    match value_type {
        "string" | "number" | "integer" | "boolean" | "object" | "array" => value_type,
        _ => "string",
    }
}

fn response_text_and_reasoning(
    content: Vec<LlmContentBlock>,
) -> anyhow::Result<(String, Option<String>)> {
    let mut text = String::new();
    let mut thinking_parts = Vec::new();
    for block in content {
        match block {
            LlmContentBlock::Text(value) => text.push_str(&value),
            LlmContentBlock::Thinking(value) if !value.is_empty() => thinking_parts.push(value),
            LlmContentBlock::Thinking(_) => {}
            LlmContentBlock::Image { .. } => {
                return Err(NormalizedProviderError::schema_mismatch(
                    "provider response contained unsupported non-text assistant content",
                )
                .into());
            }
        }
    }
    let reasoning_content = if thinking_parts.is_empty() {
        None
    } else {
        Some(thinking_parts.join("\n"))
    };
    Ok((text, reasoning_content))
}
