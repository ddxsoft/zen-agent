use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, MemoryEvidenceChunk,
    MemoryEvidenceChunkId, MemoryEvidenceIngestBatch, MemoryEvidenceLifecycleState,
    MemoryEvidenceProvenance, MemoryEvidenceReviewState, MemoryEvidenceSourceKind,
    MemoryEvidenceSourceLink, MemoryRecord, ModelMessage, SessionId, TaskId,
};
use zen_agent_ports::ChatModelPort;

pub(crate) const MEMORY_EVIDENCE_NORMALIZATION_VERSION: &str = "v0.5.3-m3-norm-v1";
pub(crate) const MEMORY_EVIDENCE_CHUNK_MAX_BYTES: usize = 1200;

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

pub(crate) fn canonicalize_memory_evidence_text(source_text: &str) -> String {
    let mut out = String::new();
    let mut blank_count = 0usize;
    for line in source_text.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank_count += 1;
            if blank_count <= 2 {
                out.push('\n');
            }
            continue;
        }
        blank_count = 0;
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(line);
    }
    out.trim().to_owned()
}

pub(crate) fn chunk_memory_evidence_text(normalized: &str, max_bytes: usize) -> Vec<String> {
    if normalized.trim().is_empty() {
        return Vec::new();
    }
    let max_bytes = max_bytes.max(1);
    let mut chunks = Vec::new();
    let mut current = String::new();
    for line in normalized.lines() {
        let separator = if current.is_empty() { 0 } else { 1 };
        if !current.is_empty() && current.len() + separator + line.len() > max_bytes {
            chunks.push(current);
            current = String::new();
        }
        if line.len() > max_bytes {
            if !current.is_empty() {
                chunks.push(current);
                current = String::new();
            }
            let mut segment = String::new();
            for ch in line.chars() {
                if segment.len() + ch.len_utf8() > max_bytes {
                    chunks.push(segment);
                    segment = String::new();
                }
                segment.push(ch);
            }
            if !segment.is_empty() {
                current = segment;
            }
            continue;
        }
        if !current.is_empty() {
            current.push('\n');
        }
        current.push_str(line);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_memory_evidence_ingest_batch(
    workspace_id: &str,
    source_text: &str,
    source_kind: MemoryEvidenceSourceKind,
    source_identity: String,
    source_session_id: Option<SessionId>,
    source_task_id: Option<TaskId>,
    source_goal_id: Option<String>,
    source_tool_call_id: Option<String>,
    source_channel_id: Option<String>,
    source_runtime_event_id: Option<String>,
    score: u8,
    now: OffsetDateTime,
) -> anyhow::Result<MemoryEvidenceIngestBatch> {
    let normalized = canonicalize_memory_evidence_text(source_text);
    let chunks = chunk_memory_evidence_text(&normalized, MEMORY_EVIDENCE_CHUNK_MAX_BYTES);
    let lifecycle = if chunks.is_empty() {
        MemoryEvidenceLifecycleState::Dropped
    } else {
        MemoryEvidenceLifecycleState::Admitted
    };
    let chunk_texts = if chunks.is_empty() {
        vec!["[dropped empty memory evidence source]".to_owned()]
    } else {
        chunks
    };
    let mut evidence_chunks = Vec::with_capacity(chunk_texts.len());
    let mut source_links = Vec::with_capacity(chunk_texts.len());
    for (index, chunk_text) in chunk_texts.into_iter().enumerate() {
        let chunk_index = index as u32;
        let chunk_id = MemoryEvidenceChunkId::from_content_address(
            &chunk_text,
            source_kind.as_str(),
            &source_identity,
            chunk_index,
            MEMORY_EVIDENCE_NORMALIZATION_VERSION,
        );
        let provenance = MemoryEvidenceProvenance {
            source_kind: source_kind.clone(),
            source_identity: source_identity.clone(),
            source_session_id: source_session_id.clone(),
            source_task_id: source_task_id.clone(),
            source_goal_id: source_goal_id.clone(),
            source_tool_call_id: source_tool_call_id.clone(),
            source_channel_id: source_channel_id.clone(),
            source_runtime_event_id: source_runtime_event_id.clone(),
            captured_at: now,
            normalization_version: MEMORY_EVIDENCE_NORMALIZATION_VERSION.to_owned(),
        };
        let mut chunk = MemoryEvidenceChunk::new(
            chunk_id.clone(),
            workspace_id,
            chunk_text,
            chunk_index,
            if matches!(lifecycle, MemoryEvidenceLifecycleState::Dropped) {
                0
            } else {
                score
            },
            lifecycle.clone(),
            MemoryEvidenceReviewState::Accepted,
            provenance,
            now,
        )?;
        if matches!(chunk.lifecycle_state, MemoryEvidenceLifecycleState::Dropped) {
            chunk.drop_reason = Some("empty_or_noisy_source".to_owned());
        }
        evidence_chunks.push(chunk);
        source_links.push(MemoryEvidenceSourceLink {
            chunk_id,
            source_kind: source_kind.clone(),
            source_identity: source_identity.clone(),
            source_detail_json: serde_json::json!({
                "normalization_version": MEMORY_EVIDENCE_NORMALIZATION_VERSION,
                "source_identity": source_identity,
            })
            .to_string(),
            created_at: now,
        });
    }

    Ok(MemoryEvidenceIngestBatch {
        workspace_id: workspace_id.to_owned(),
        chunks: evidence_chunks,
        source_links,
        created_at: now,
    })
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
