use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};
use time::format_description::well_known::Rfc2822;
use time::OffsetDateTime;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelMessageRole, ModelToolCall, NormalizedProviderError, ToolInputField, ToolSpec,
};
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelPort, ExecutionCancellationSafety, ModelAttemptContext,
    NormalizedProviderUsage,
};

// v0.7.7: retained for explicit rollback compatibility. New Provider runtime
// streaming, fallback, and catalog behavior belongs to zen-agent-llm-bridge/taiyi.
#[derive(Debug, Clone)]
pub struct OpenAiCompatibleChatModel {
    client: reqwest::Client,
    timeout: Duration,
    base_url: String,
    model: String,
    api_key: String,
    max_output_tokens: Option<u32>,
}

impl OpenAiCompatibleChatModel {
    pub fn new(
        base_url: String,
        model: String,
        api_key: String,
        timeout: Duration,
    ) -> Result<Self> {
        Ok(Self {
            client: super::http_client(timeout)?,
            timeout,
            base_url: base_url.trim_end_matches('/').to_owned(),
            model,
            api_key,
            max_output_tokens: None,
        })
    }

    /// Start a new connection pool without resolving credentials again.
    pub fn rebuild_client(mut self) -> Result<Self> {
        self.client = super::http_client(self.timeout)?;
        Ok(self)
    }

    fn endpoint(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    async fn complete_with_usage(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<ChatCompletionWithUsage> {
        let mut body = json!({
            "model": self.model,
            "messages": request.messages.iter().map(map_message).collect::<Vec<_>>(),
            "tools": request.tools.iter().map(map_tool_spec).collect::<Vec<_>>(),
        });
        if let Some(cap) = self.max_output_tokens {
            body["max_tokens"] = json!(cap);
        }
        let response = self
            .client
            .post(self.endpoint())
            .bearer_auth(&self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(classify_transport_error)?;
        let status = response.status();
        let retry_after_ms = parse_retry_after(response.headers());
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(NormalizedProviderError::auth_rejected(status.as_u16()).into());
        }
        if !status.is_success() {
            return Err(
                NormalizedProviderError::http_status(status.as_u16(), retry_after_ms).into(),
            );
        }
        let response_text = response.text().await.map_err(|error| {
            NormalizedProviderError::http_error(format!(
                "failed to read provider success response: {error}"
            ))
        })?;
        let decoded: OpenAiCompatibleResponse = serde_json::from_str(&response_text)
            .map_err(|error| NormalizedProviderError::schema_mismatch(error.to_string()))?;
        let usage = decoded.usage.map(|usage| NormalizedProviderUsage {
            input_tokens: usage.prompt_tokens.and_then(|value| value.try_into().ok()),
            output_tokens: usage
                .completion_tokens
                .and_then(|value| value.try_into().ok()),
            total_tokens: usage.total_tokens.and_then(|value| value.try_into().ok()),
        });
        let message = decoded
            .choices
            .into_iter()
            .next()
            .ok_or_else(|| {
                NormalizedProviderError::schema_mismatch("provider response missing first choice")
            })?
            .message;
        Ok(ChatCompletionWithUsage {
            completion: decode_openai_message(message)?,
            usage,
        })
    }
}

#[async_trait]
impl ChatModelPort for OpenAiCompatibleChatModel {
    fn effective_output_limit(
        &self,
        _fallback: Option<usize>,
        requested: Option<u32>,
    ) -> Result<Option<u32>> {
        Ok(requested.or(self.max_output_tokens))
    }

    fn supports_bounded_attempts(&self) -> bool {
        true
    }
    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        _attempt: &ModelAttemptContext,
        max_output_tokens: u32,
    ) -> Result<ChatCompletionWithUsage> {
        anyhow::ensure!(max_output_tokens > 0, "team.tokens.invalid_output_cap");
        let mut bounded = self.clone();
        bounded.max_output_tokens = Some(max_output_tokens);
        bounded.complete_with_usage(request).await
    }

    fn cancellation_safety(&self) -> ExecutionCancellationSafety {
        ExecutionCancellationSafety::Cooperative
    }

    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        Ok(self.complete_with_usage(request).await?.completion)
    }

    async fn complete_attempt_with_usage(
        &self,
        request: ChatCompletionRequest,
        _attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionWithUsage> {
        self.complete_with_usage(request).await
    }
}

fn decode_openai_message(message: OpenAiCompatibleMessage) -> Result<ChatCompletionResult> {
    if let Some(tool_calls) = message.tool_calls {
        let tool_calls = tool_calls
            .into_iter()
            .map(|tool_call| ModelToolCall {
                tool_call_id: tool_call.id,
                tool_name: tool_call.function.name,
                arguments_json: tool_call.function.arguments,
            })
            .collect::<Vec<_>>();
        if !tool_calls.is_empty() {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls { tool_calls },
            });
        }
    }
    if let Some(content) = message.content {
        return Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant(content),
            },
        });
    }
    Err(NormalizedProviderError::schema_mismatch(
        "provider response missing assistant content and tool_calls",
    )
    .into())
}

fn classify_transport_error(error: reqwest::Error) -> anyhow::Error {
    if error.is_timeout() {
        NormalizedProviderError::timeout("provider request timed out").into()
    } else {
        NormalizedProviderError::http_error(format!("provider transport failure: {error}")).into()
    }
}

fn parse_retry_after(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let value = headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return seconds.checked_mul(1_000);
    }
    let deadline = OffsetDateTime::parse(value, &Rfc2822).ok()?;
    let remaining_ms = (deadline - OffsetDateTime::now_utc()).whole_milliseconds();
    if remaining_ms <= 0 {
        Some(0)
    } else {
        u64::try_from(remaining_ms).ok()
    }
}

fn map_message(message: &ModelMessage) -> Value {
    match message.role {
        ModelMessageRole::System => json!({
            "role": "system",
            "content": message.content,
        }),
        ModelMessageRole::User => json!({
            "role": "user",
            "content": message.content,
        }),
        ModelMessageRole::Assistant => {
            let content = if message.tool_calls.is_empty() {
                Value::String(message.content.clone())
            } else if message.content.is_empty() {
                Value::Null
            } else {
                Value::String(message.content.clone())
            };
            let mut value = json!({
                "role": "assistant",
                "content": content,
            });
            if !message.tool_calls.is_empty() {
                value["tool_calls"] = Value::Array(
                    message
                        .tool_calls
                        .iter()
                        .map(|tool_call| {
                            json!({
                                "id": tool_call.tool_call_id,
                                "type": "function",
                                "function": {
                                    "name": tool_call.tool_name,
                                    "arguments": tool_call.arguments_json,
                                }
                            })
                        })
                        .collect(),
                );
            }
            value
        }
        ModelMessageRole::Tool => json!({
            "role": "tool",
            "content": message.content,
            "tool_call_id": message.tool_call_id,
        }),
    }
}

fn map_tool_spec(tool: &ToolSpec) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": tool.name,
            "description": tool.description,
            "parameters": tool.input_schema.raw_json_schema.clone().unwrap_or_else(|| json!({
                "type": "object",
                "properties": tool
                    .input_schema
                    .required_fields
                    .iter()
                    .chain(tool.input_schema.optional_fields.iter())
                    .map(|field| (field.name.clone(), map_input_field(field)))
                    .collect::<serde_json::Map<_, _>>(),
                "required": tool
                    .input_schema
                    .required_fields
                    .iter()
                    .map(|field| Value::String(field.name.clone()))
                    .collect::<Vec<_>>(),
                "additionalProperties": false,
            }))
        }
    })
}

fn map_input_field(field: &ToolInputField) -> Value {
    let value_type = match field.value_type.as_str() {
        "string" | "number" | "integer" | "boolean" | "object" | "array" => {
            field.value_type.clone()
        }
        _ => "string".to_owned(),
    };

    json!({
        "type": value_type,
    })
}

#[derive(Debug, Deserialize)]
struct OpenAiCompatibleResponse {
    choices: Vec<OpenAiCompatibleChoice>,
    usage: Option<OpenAiCompatibleUsage>,
}

#[derive(Debug, Deserialize)]
struct OpenAiCompatibleUsage {
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    total_tokens: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct OpenAiCompatibleChoice {
    message: OpenAiCompatibleMessage,
}

#[derive(Debug, Deserialize)]
struct OpenAiCompatibleMessage {
    content: Option<String>,
    tool_calls: Option<Vec<OpenAiCompatibleToolCall>>,
}

#[derive(Debug, Deserialize)]
struct OpenAiCompatibleToolCall {
    id: String,
    function: OpenAiCompatibleFunctionCall,
}

#[derive(Debug, Deserialize)]
struct OpenAiCompatibleFunctionCall {
    name: String,
    arguments: String,
}
