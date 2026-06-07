use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, MemoryEvidenceChunk,
    MemoryRecord, ModelMessage,
};
use zen_agent_ports::ChatModelPort;

pub(crate) fn render_memory_context(memories: &[MemoryRecord]) -> String {
    if memories.is_empty() {
        return String::new();
    }

    let mut rendered = String::from("\n\nKnown memory blocks:\n");
    for memory in memories {
        rendered.push_str(&format!(
            "- {} MEMORY | {}: {}\n",
            memory.scope.as_str(),
            memory.title,
            memory.content
        ));
    }
    rendered
}

pub(crate) fn apply_memory_prompt_char_budget(
    memories: Vec<MemoryRecord>,
    char_budget: usize,
) -> Vec<MemoryRecord> {
    if char_budget == 0 {
        return Vec::new();
    }

    let mut used = 0usize;
    let mut selected = Vec::new();
    for memory in memories {
        let cost = memory.title.chars().count() + memory.content.chars().count();
        if cost > char_budget || used.saturating_add(cost) > char_budget {
            continue;
        }
        used = used.saturating_add(cost);
        selected.push(memory);
    }
    selected
}

pub(crate) fn render_memory_evidence_summary(chunks: &[MemoryEvidenceChunk]) -> String {
    if chunks.is_empty() {
        return String::new();
    }

    let mut rendered = String::from("\n\nMEMORY EVIDENCE SUMMARY\n");
    for chunk in chunks
        .iter()
        .filter(|chunk| chunk.is_prompt_eligible())
        .take(8)
    {
        rendered.push_str(&format!(
            "- source={} kind={} score={} chunk={} {}\n",
            evidence_prompt_scope(chunk),
            chunk.provenance.source_kind.as_str(),
            chunk.score,
            chunk.chunk_id.0,
            bounded_line(&chunk.normalized_content, 240)
        ));
    }
    rendered
}

pub trait CapturedMessagesPort {
    fn captured_messages(&self) -> Vec<ModelMessage>;
    fn captured_requests(&self) -> Vec<ChatCompletionRequest>;
}

#[derive(Debug, Clone, Default)]
pub struct RecordingChatModel {
    last_messages: Arc<Mutex<Vec<ModelMessage>>>,
    requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
}

#[async_trait]
impl ChatModelPort for RecordingChatModel {
    async fn complete(
        &self,
        request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        self.requests
            .lock()
            .expect("recording model mutex poisoned")
            .push(request.clone());
        *self
            .last_messages
            .lock()
            .expect("recording model mutex poisoned") = request.messages.clone();

        let last_tool = request
            .messages
            .iter()
            .rev()
            .find(|item| !item.tool_calls.is_empty())
            .cloned();
        let last_tool_result = request
            .messages
            .iter()
            .rev()
            .find(|item| item.role == zen_agent_domain::ModelMessageRole::Tool)
            .cloned();
        let prompt = request
            .messages
            .iter()
            .rev()
            .find(|item| item.role == zen_agent_domain::ModelMessageRole::User)
            .map(|item| item.content.clone())
            .unwrap_or_default();

        if prompt.contains("use a tool to echo hello") {
            if let Some(tool_message) = last_tool_result {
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

            if request.tools.iter().any(|tool| tool.name == "native.echo") {
                return Ok(ChatCompletionResult {
                    outcome: ChatCompletionOutcome::ToolCalls {
                        tool_calls: vec![zen_agent_domain::ModelToolCall {
                            tool_call_id: "recording-tool-call-1".to_owned(),
                            tool_name: "native.echo".to_owned(),
                            arguments_json: "{\"text\":\"hello\"}".to_owned(),
                        }],
                    },
                });
            }
        }

        if let Some(tool_call_message) = last_tool {
            if !tool_call_message.tool_calls.is_empty() && last_tool_result.is_some() {
                return Ok(ChatCompletionResult {
                    outcome: ChatCompletionOutcome::FinalAssistantMessage {
                        assistant_message: ModelMessage::assistant("captured"),
                    },
                });
            }
        }

        if prompt
            .to_ascii_lowercase()
            .contains("remember that i prefer concise implementation plans")
        {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        "Noted.\nLEARNING_INTENT: kind=PROFILE_FACT_UPDATE; confidence=88; risk=LOW; dedupe=profile:preference.output.concise_plans; content=Prefer concise implementation plans.",
                    ),
                },
            });
        }

        if prompt
            .to_ascii_lowercase()
            .contains("propose high risk learning intent")
        {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        "Review needed.\nLEARNING_INTENT: kind=SKILL_CANDIDATE; confidence=90; risk=HIGH; dedupe=skill:high-risk:review-gate; content=Create a high-risk review-gated skill candidate.",
                    ),
                },
            });
        }

        if prompt
            .to_ascii_lowercase()
            .contains("propose skill candidate learning intent")
        {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        "Candidate noted.\nLEARNING_INTENT: kind=SKILL_CANDIDATE; confidence=84; risk=LOW; dedupe=skill-candidate:learning-intent:concise-review-workflow:LOW; content=Create a concise review workflow skill candidate.",
                    ),
                },
            });
        }

        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("captured"),
            },
        })
    }
}

impl CapturedMessagesPort for RecordingChatModel {
    fn captured_messages(&self) -> Vec<ModelMessage> {
        self.last_messages
            .lock()
            .expect("recording model mutex poisoned")
            .clone()
    }

    fn captured_requests(&self) -> Vec<ChatCompletionRequest> {
        self.requests
            .lock()
            .expect("recording model mutex poisoned")
            .clone()
    }
}

fn evidence_prompt_scope(chunk: &MemoryEvidenceChunk) -> &'static str {
    if chunk.provenance.source_goal_id.is_some() {
        "GOAL"
    } else if chunk.provenance.source_session_id.is_some() {
        "SESSION"
    } else {
        "WORKSPACE"
    }
}

fn bounded_line(value: &str, max_chars: usize) -> String {
    let flattened = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if flattened.chars().count() <= max_chars {
        return flattened;
    }
    flattened.chars().take(max_chars).collect::<String>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::OffsetDateTime;

    fn make_memory_record_for_test(title: &str, content: impl Into<String>) -> MemoryRecord {
        MemoryRecord::new_user(title.to_owned(), content.into(), OffsetDateTime::UNIX_EPOCH)
    }

    #[test]
    fn apply_memory_prompt_char_budget_skips_oversized_memory_and_keeps_later_fit() {
        let memories = vec![
            make_memory_record_for_test("oversized", "x".repeat(5000)),
            make_memory_record_for_test("short", "concise plan"),
        ];

        let selected = apply_memory_prompt_char_budget(memories, 64);

        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].title, "short");
    }
}
