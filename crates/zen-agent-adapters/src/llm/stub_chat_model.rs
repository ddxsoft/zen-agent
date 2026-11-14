use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelMessageRole, ModelToolCall,
};
use zen_agent_ports::{ChatModelPort, ExecutionCancellationSafety};

#[derive(Debug, Default, Clone)]
pub struct StubChatModel;

#[async_trait]
impl ChatModelPort for StubChatModel {
    fn supports_bounded_attempts(&self) -> bool {
        true
    }
    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        _attempt: &zen_agent_ports::ModelAttemptContext,
        max_output_tokens: u32,
    ) -> Result<zen_agent_ports::ChatCompletionWithUsage> {
        anyhow::ensure!(max_output_tokens > 0, "team.tokens.invalid_output_cap");
        Ok(zen_agent_ports::ChatCompletionWithUsage {
            completion: self.complete(request).await?,
            // The deterministic fixture performs no model inference.
            usage: Some(zen_agent_ports::NormalizedProviderUsage {
                input_tokens: Some(0),
                output_tokens: Some(0),
                total_tokens: Some(0),
            }),
        })
    }

    fn cancellation_safety(&self) -> ExecutionCancellationSafety {
        ExecutionCancellationSafety::Cooperative
    }

    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let last_tool = request
            .messages
            .iter()
            .rev()
            .find(|item| item.role == ModelMessageRole::Tool)
            .cloned();
        let prompt = request
            .messages
            .iter()
            .rev()
            .find(|item| item.role == ModelMessageRole::User)
            .map(|item| item.content.clone())
            .unwrap_or_default();

        if prompt.contains("COMPACTION SUMMARIZER REQUEST") {
            if prompt.contains("bad-tool-model") {
                return Ok(ChatCompletionResult {
                    outcome: ChatCompletionOutcome::ToolCalls {
                        tool_calls: vec![ModelToolCall {
                            tool_call_id: "stub-compaction-tool-call".to_owned(),
                            tool_name: "native.echo".to_owned(),
                            arguments_json: "{\"text\":\"not allowed\"}".to_owned(),
                        }],
                    },
                });
            }
            let summary = "LLM COMPACTION CHECKPOINT\n- provider=stub-chat-model".to_owned();
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(summary),
                },
            });
        }

        if prompt.contains("loop on tools forever") {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: format!("stub-loop-{}", request.messages.len()),
                        tool_name: "native.echo".to_owned(),
                        arguments_json: "{\"text\":\"loop\"}".to_owned(),
                    }],
                },
            });
        }

        if prompt.contains("request invalid tool call") {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "stub-invalid-tool-call".to_owned(),
                        tool_name: String::new(),
                        arguments_json: "{}".to_owned(),
                    }],
                },
            });
        }

        if prompt.contains("call a failing tool") {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "stub-failing-tool-call".to_owned(),
                        tool_name: "native.echo".to_owned(),
                        arguments_json: "{}".to_owned(),
                    }],
                },
            });
        }

        if prompt.contains("request approval to echo hello") {
            if let Some(tool_message) = last_tool {
                let payload: serde_json::Value = serde_json::from_str(&tool_message.content)?;
                let echoed_text = payload
                    .get("echoed_text")
                    .and_then(|value| value.as_str())
                    .unwrap_or("unknown");
                return Ok(ChatCompletionResult {
                    outcome: ChatCompletionOutcome::FinalAssistantMessage {
                        assistant_message: ModelMessage::assistant(format!(
                            "approved-tool-finished: {echoed_text}"
                        )),
                    },
                });
            }

            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "stub-approval-tool-call".to_owned(),
                        tool_name: "legacy.echo".to_owned(),
                        arguments_json: "{\"text\":\"hello\"}".to_owned(),
                    }],
                },
            });
        }

        if prompt.contains("read workspace note") {
            if let Some(tool_message) = last_tool {
                let payload: serde_json::Value = serde_json::from_str(&tool_message.content)?;
                let content = payload
                    .get("content")
                    .and_then(|value| value.as_str())
                    .unwrap_or("unknown");
                return Ok(ChatCompletionResult {
                    outcome: ChatCompletionOutcome::FinalAssistantMessage {
                        assistant_message: ModelMessage::assistant(format!(
                            "file-read-finished: {content}"
                        )),
                    },
                });
            }

            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "stub-fs-read-tool-call".to_owned(),
                        tool_name: "native.fs.read".to_owned(),
                        arguments_json: "{\"path\":\"note.txt\"}".to_owned(),
                    }],
                },
            });
        }

        if prompt.contains("request approval to run verbose shell output") {
            if let Some(tool_message) = last_tool {
                return Ok(ChatCompletionResult {
                    outcome: ChatCompletionOutcome::FinalAssistantMessage {
                        assistant_message: ModelMessage::assistant(format!(
                            "approved-shell-finished: {}",
                            tool_message.content
                        )),
                    },
                });
            }

            let command = if cfg!(windows) {
                "Write-Output (\"full output marker`n\" * 200)"
            } else {
                "yes 'full output marker' | head -n 200"
            };
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "stub-shell-approval-tool-call".to_owned(),
                        tool_name: "native.shell.run".to_owned(),
                        arguments_json: format!(
                            "{{\"command\":{}}}",
                            serde_json::to_string(command)?
                        ),
                    }],
                },
            });
        }

        if prompt.contains("call an unknown tool") {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "stub-unknown-tool-call".to_owned(),
                        tool_name: "unknown.tool".to_owned(),
                        arguments_json: "{}".to_owned(),
                    }],
                },
            });
        }

        if prompt.contains("use a tool to echo hello") {
            if let Some(tool_message) = last_tool {
                let payload: serde_json::Value = serde_json::from_str(&tool_message.content)?;
                let echoed_text = payload
                    .get("echoed_text")
                    .and_then(|value| value.as_str())
                    .unwrap_or("unknown");
                return Ok(ChatCompletionResult {
                    outcome: ChatCompletionOutcome::FinalAssistantMessage {
                        assistant_message: ModelMessage::assistant(format!(
                            "tool-finished: {echoed_text}"
                        )),
                    },
                });
            }

            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "stub-tool-call-1".to_owned(),
                        tool_name: "native.echo".to_owned(),
                        arguments_json: "{\"text\":\"hello\"}".to_owned(),
                    }],
                },
            });
        }

        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant(format!("stub-echo: {prompt}")),
            },
        })
    }
}
