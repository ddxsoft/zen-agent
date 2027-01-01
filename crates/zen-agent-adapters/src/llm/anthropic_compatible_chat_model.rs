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
    ChatCompletionWithUsage, ChatModelCapabilityMetadata, ChatModelPort,
    ExecutionCancellationSafety, ModelAttemptContext, NormalizedProviderUsage,
};

const DEFAULT_MAX_TOKENS: u32 = 1024;
const MAX_PROVIDER_ERROR_BODY_BYTES: usize = 4096;

// v0.7.7: retained for explicit rollback compatibility. New Provider runtime
// streaming, fallback, and catalog behavior belongs to zen-agent-llm-bridge/taiyi.
#[derive(Debug, Clone)]
pub struct AnthropicCompatibleChatModel {
    client: reqwest::Client,
    timeout: Duration,
    base_url: String,
    model: String,
    api_key: String,
    api_version: String,
    max_output_tokens: Option<u32>,
}

impl AnthropicCompatibleChatModel {
    pub fn new(
        base_url: String,
        model: String,
        api_key: String,
        api_version: String,
        timeout: Duration,
    ) -> Result<Self> {
        if api_key.trim().is_empty() {
            return Err(NormalizedProviderError::auth_missing("api_key").into());
        }
        Ok(Self {
            client: super::http_client(timeout)?,
            timeout,
            base_url: base_url.trim_end_matches('/').to_owned(),
            model,
            api_key,
            api_version,
            max_output_tokens: None,
        })
    }

    /// Start a new connection pool without resolving credentials again.
    pub fn rebuild_client(mut self) -> Result<Self> {
        self.client = super::http_client(self.timeout)?;
        Ok(self)
    }

    fn endpoint(&self) -> String {
        format!("{}/v1/messages", self.base_url)
    }

    async fn complete_with_usage(
        &self,
        request: ChatCompletionRequest,
    ) -> Result<ChatCompletionWithUsage> {
        let mut body = map_request(&self.model, &request)?;
        if let Some(cap) = self.max_output_tokens {
            body["max_tokens"] = json!(cap);
        }
        let response = self
            .client
            .post(self.endpoint())
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", &self.api_version)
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
            if status == StatusCode::BAD_REQUEST {
                let response_text = read_bounded_response_body(response).await?;
                if NormalizedProviderError::is_prompt_too_long_message(&response_text) {
                    return Err(NormalizedProviderError::prompt_too_long(
                        "provider rejected request because prompt/context is too long",
                    )
                    .into());
                }
            }
            return Err(
                NormalizedProviderError::http_status(status.as_u16(), retry_after_ms).into(),
            );
        }
        let response_text = response.text().await.map_err(|error| {
            NormalizedProviderError::http_error(format!(
                "failed to read provider response body: {error}"
            ))
        })?;
        let decoded: AnthropicMessagesResponse = serde_json::from_str(&response_text)
            .map_err(|error| NormalizedProviderError::schema_mismatch(error.to_string()))?;
        let usage = decoded.usage.map(|usage| {
            let input_tokens: Option<u32> =
                usage.input_tokens.and_then(|value| value.try_into().ok());
            let output_tokens: Option<u32> =
                usage.output_tokens.and_then(|value| value.try_into().ok());
            let total_tokens = input_tokens
                .zip(output_tokens)
                .and_then(|(input, output)| input.checked_add(output));
            NormalizedProviderUsage {
                input_tokens,
                output_tokens,
                total_tokens,
            }
        });
        Ok(ChatCompletionWithUsage {
            completion: decode_anthropic_content(decoded.content)?,
            usage,
        })
    }
}

#[async_trait]
impl ChatModelPort for AnthropicCompatibleChatModel {
    fn effective_output_limit(
        &self,
        _fallback: Option<usize>,
        requested: Option<u32>,
    ) -> Result<Option<u32>> {
        Ok(requested
            .or(self.max_output_tokens)
            .or(Some(DEFAULT_MAX_TOKENS)))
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

    fn provider_label(&self) -> String {
        "anthropic".to_owned()
    }

    fn model_label(&self) -> String {
        self.model.clone()
    }

    fn supports_tools(&self) -> bool {
        true
    }

    fn supports_streaming(&self) -> bool {
        false
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: self.provider_label(),
            model: self.model_label(),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("provider_runtime.streaming_not_enabled".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: None,
        }
    }
}

fn decode_anthropic_content(content: Vec<AnthropicContentBlock>) -> Result<ChatCompletionResult> {
    let mut tool_calls = Vec::new();
    for block in content {
        match block.block_type.as_str() {
            "tool_use" => {
                let id = block.id.ok_or_else(|| {
                    NormalizedProviderError::schema_mismatch("anthropic tool_use block missing id")
                })?;
                let name = block.name.ok_or_else(|| {
                    NormalizedProviderError::schema_mismatch(
                        "anthropic tool_use block missing name",
                    )
                })?;
                let input = block.input.unwrap_or_else(|| json!({}));
                if !input.is_object() {
                    return Err(NormalizedProviderError::schema_mismatch(
                        "anthropic tool_use input must be a json object",
                    )
                    .into());
                }
                tool_calls.push(ModelToolCall {
                    tool_call_id: id,
                    tool_name: name,
                    arguments_json: input.to_string(),
                });
            }
            "text" => {
                if let Some(text) = block.text.filter(|text| !text.is_empty()) {
                    return Ok(ChatCompletionResult {
                        outcome: ChatCompletionOutcome::FinalAssistantMessage {
                            assistant_message: ModelMessage::assistant(text),
                        },
                    });
                }
            }
            _ => {}
        }
    }
    if !tool_calls.is_empty() {
        return Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::ToolCalls { tool_calls },
        });
    }
    Err(NormalizedProviderError::schema_mismatch(
        "provider response missing assistant text content",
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

async fn read_bounded_response_body(
    mut response: reqwest::Response,
) -> Result<String, NormalizedProviderError> {
    let mut body = Vec::new();
    while body.len() < MAX_PROVIDER_ERROR_BODY_BYTES {
        let chunk = response.chunk().await.map_err(|error| {
            NormalizedProviderError::http_error(format!(
                "failed to read provider response body: {error}"
            ))
        })?;
        let Some(chunk) = chunk else {
            break;
        };
        let remaining = MAX_PROVIDER_ERROR_BODY_BYTES - body.len();
        body.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
    }

    let mut text = String::from_utf8_lossy(&body).into_owned();
    if body.len() == MAX_PROVIDER_ERROR_BODY_BYTES {
        text.push_str("...[truncated]");
    }
    Ok(text)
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

fn map_request(model: &str, request: &ChatCompletionRequest) -> Result<Value> {
    let system = request
        .messages
        .iter()
        .filter(|message| matches!(message.role, ModelMessageRole::System))
        .map(|message| message.content.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut source = request
        .messages
        .iter()
        .filter(|message| !matches!(message.role, ModelMessageRole::System))
        .peekable();
    let mut messages = Vec::new();
    while let Some(message) = source.next() {
        if message.role == ModelMessageRole::Tool {
            let mut content = vec![map_tool_result(message)];
            while let Some(result) =
                source.next_if(|message| message.role == ModelMessageRole::Tool)
            {
                content.push(map_tool_result(result));
            }
            messages.push(json!({"role": "user", "content": content}));
        } else {
            messages.push(map_message(message)?);
        }
    }

    let mut body = json!({
        "model": model,
        "max_tokens": DEFAULT_MAX_TOKENS,
        "messages": messages,
    });
    if !system.is_empty() {
        body["system"] = Value::String(system);
    }
    if !request.tools.is_empty() {
        body["tools"] = Value::Array(request.tools.iter().map(map_tool_spec).collect());
    }
    Ok(body)
}

fn map_message(message: &ModelMessage) -> Result<Value> {
    let value = match message.role {
        ModelMessageRole::System => Value::Null,
        ModelMessageRole::User => json!({
            "role": "user",
            "content": [{"type": "text", "text": message.content}],
        }),
        ModelMessageRole::Assistant => {
            if message.tool_calls.is_empty() {
                json!({
                    "role": "assistant",
                    "content": [{"type": "text", "text": message.content}],
                })
            } else {
                json!({
                    "role": "assistant",
                    "content": message
                        .tool_calls
                        .iter()
                        .map(map_tool_call)
                        .collect::<Result<Vec<_>>>()?,
                })
            }
        }
        ModelMessageRole::Tool => json!({"role": "user", "content": [map_tool_result(message)]}),
    };
    Ok(value)
}

fn map_tool_result(message: &ModelMessage) -> Value {
    json!({
        "type": "tool_result",
        "tool_use_id": message.tool_call_id,
        "content": message.content,
    })
}

fn map_tool_call(tool_call: &ModelToolCall) -> Result<Value> {
    let input: Value = serde_json::from_str(&tool_call.arguments_json).map_err(|error| {
        NormalizedProviderError::schema_mismatch(format!(
            "anthropic tool call arguments_json is invalid json: {error}"
        ))
    })?;
    if !input.is_object() {
        return Err(NormalizedProviderError::schema_mismatch(
            "anthropic tool call arguments_json must be a json object",
        )
        .into());
    }

    Ok(json!({
        "type": "tool_use",
        "id": tool_call.tool_call_id,
        "name": tool_call.tool_name,
        "input": input,
    }))
}

fn map_tool_spec(tool: &ToolSpec) -> Value {
    json!({
        "name": tool.name,
        "description": tool.description,
        "input_schema": tool.input_schema.raw_json_schema.clone().unwrap_or_else(|| json!({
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
struct AnthropicMessagesResponse {
    content: Vec<AnthropicContentBlock>,
    usage: Option<AnthropicUsage>,
}

#[derive(Debug, Deserialize)]
struct AnthropicUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct AnthropicContentBlock {
    #[serde(rename = "type")]
    block_type: String,
    text: Option<String>,
    id: Option<String>,
    name: Option<String>,
    input: Option<Value>,
}
