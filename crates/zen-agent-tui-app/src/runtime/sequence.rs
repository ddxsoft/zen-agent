use zen_agent_client::snapshots::{RuntimeEventSnapshot, SessionTranscriptSnapshot};
use zen_agent_client::RuntimeApprovalEventSnapshot;
use zen_agent_presentation::{
    classify_runtime_event_for_safe_line, project_chat_event, project_chat_transcript,
    ApprovalBlock, ChatEventInput, ChatEventPayload, ErrorBlock, PresentationBlock,
    ProjectionSession, TaskStatusBlock, ToolCallBlock,
};

use crate::app::{
    ApprovalEventKind, ApprovalEventUpdate, ConversationBlock, ProjectedServiceBatch,
    StreamPostureUpdate,
};
use crate::effect::EffectScope;
use crate::render::StreamPosture;

use super::ScopedServiceBatch;

#[derive(Debug, Clone, PartialEq, Eq)]
// M3 freezes an owned Applied batch so the scheduler can reduce it without a second allocation.
#[allow(clippy::large_enum_variant)]
pub enum SequenceOutcome {
    Stale,
    Duplicate,
    Applied(ProjectedServiceBatch),
    Gap {
        scope: EffectScope,
        session_id: String,
        expected: u64,
        observed: u64,
    },
}

#[derive(Debug)]
pub struct SequenceProcessor {
    scope: EffectScope,
    applied_sequence: u64,
    paused_gap: Option<(u64, u64)>,
    projection: ProjectionSession,
    active_stream_block: Option<zen_agent_presentation::BlockId>,
    active_stream_id: Option<String>,
}

impl SequenceProcessor {
    pub fn new(scope: EffectScope, applied_sequence: u64) -> Self {
        let projection = ProjectionSession::new(projection_key(&scope));
        Self {
            scope,
            applied_sequence,
            paused_gap: None,
            projection,
            active_stream_block: None,
            active_stream_id: None,
        }
    }

    pub const fn applied_sequence(&self) -> u64 {
        self.applied_sequence
    }

    pub const fn is_paused(&self) -> bool {
        self.paused_gap.is_some()
    }

    pub fn push(&mut self, batch: ScopedServiceBatch) -> SequenceOutcome {
        if !self.accepts(&batch) {
            return SequenceOutcome::Stale;
        }
        if let Some((expected, observed)) = self.paused_gap {
            return self.gap_outcome(batch.session_id, expected, observed);
        }

        let mut local_cursor = self.applied_sequence;
        let mut accepted_indices = Vec::new();
        for (index, event) in batch.events.iter().enumerate() {
            if event.sequence_no <= local_cursor {
                continue;
            }
            let Some(expected) = local_cursor.checked_add(1) else {
                continue;
            };
            if event.sequence_no != expected {
                self.paused_gap = Some((expected, event.sequence_no));
                return self.gap_outcome(batch.session_id, expected, event.sequence_no);
            }
            local_cursor = event.sequence_no;
            accepted_indices.push(index);
        }

        if accepted_indices.is_empty() {
            return SequenceOutcome::Duplicate;
        }

        let mut frame = ProjectionFrame::default();
        let mut accepted = accepted_indices.into_iter().peekable();
        for (index, mut event) in batch.events.into_iter().enumerate() {
            if accepted.peek().copied() != Some(index) {
                continue;
            }
            accepted.next();
            if let ChatEventPayload::AssistantDelta { stream_id, .. } = &event.payload {
                self.active_stream_id = Some(stream_id.clone());
            }
            if let ChatEventPayload::TurnCompletedWithText { stream_id, .. } = &mut event.payload {
                if let Some(active_stream_id) = &self.active_stream_id {
                    *stream_id = active_stream_id.clone();
                }
            }
            let terminal_posture = match &event.payload {
                ChatEventPayload::TurnCompleted
                | ChatEventPayload::TurnCompletedWithText { .. } => Some(StreamPosture::Completed),
                ChatEventPayload::TurnInterrupted => Some(StreamPosture::Interrupted),
                _ => None,
            };
            let is_delta = matches!(
                &event.payload,
                ChatEventPayload::AssistantDelta { .. }
                    | ChatEventPayload::TurnCompletedWithText { .. }
            );
            match &event.payload {
                ChatEventPayload::ApprovalSnapshot(snapshot) => {
                    frame.approval_event = Some(ApprovalEventUpdate {
                        request_id: snapshot.approval_request_id.clone(),
                        kind: ApprovalEventKind::Required,
                    });
                }
                ChatEventPayload::ApprovalResolved { request_id, .. } => {
                    frame.approval_event = Some(ApprovalEventUpdate {
                        request_id: request_id.clone(),
                        kind: ApprovalEventKind::Resolved,
                    });
                }
                _ => {}
            }
            let document = project_chat_event(&event, &mut self.projection);
            if is_delta {
                if let Some(block_id) = document.blocks.iter().find_map(|block| match block {
                    PresentationBlock::AssistantMessage(block) => Some(block.meta.id.clone()),
                    _ => None,
                }) {
                    self.active_stream_block = Some(block_id);
                }
            }
            if let Some(posture) = terminal_posture {
                if let Some(block_id) = self.active_stream_block.take() {
                    frame
                        .stream_postures
                        .push(StreamPostureUpdate { block_id, posture });
                }
                self.active_stream_id = None;
            } else if matches!(&event.payload, ChatEventPayload::TurnFailed { .. }) {
                self.active_stream_id = None;
            }
            frame.extend_live(document.blocks);
        }

        self.applied_sequence = local_cursor;
        SequenceOutcome::Applied(frame.into_batch(batch.scope, batch.session_id, local_cursor))
    }

    pub fn reset_from_transcript(
        &mut self,
        scope: EffectScope,
        snapshot: &SessionTranscriptSnapshot,
    ) -> ProjectedServiceBatch {
        self.projection = ProjectionSession::new(projection_key(&scope));
        let document = project_chat_transcript(snapshot, &mut self.projection);
        let mut frame = ProjectionFrame::default();
        frame.extend(document.blocks);

        self.scope = scope.clone();
        self.applied_sequence = snapshot.runtime_event_count;
        self.paused_gap = None;
        self.active_stream_block = None;
        self.active_stream_id = None;
        frame.into_batch(
            scope,
            snapshot.session_id.clone(),
            snapshot.runtime_event_count,
        )
    }

    fn accepts(&self, batch: &ScopedServiceBatch) -> bool {
        batch.scope == self.scope
            && self.scope.session_id.as_deref() == Some(batch.session_id.as_str())
            && batch
                .events
                .iter()
                .all(|event| event.session_id == batch.session_id)
    }

    fn gap_outcome(&self, session_id: String, expected: u64, observed: u64) -> SequenceOutcome {
        SequenceOutcome::Gap {
            scope: self.scope.clone(),
            session_id,
            expected,
            observed,
        }
    }
}

pub fn classify_safe_runtime_event(event: &RuntimeEventSnapshot) -> ChatEventInput {
    if event.event_type == "AssistantDelta" {
        if let Some(input) = classify_runtime_event_for_safe_line(event) {
            return input;
        }
    }

    let payload = match event.event_type.as_str() {
        "ApprovalRequired" | "ApprovalResolved" => match event.parse_approval_event() {
            Ok(RuntimeApprovalEventSnapshot::Required(snapshot)) => {
                ChatEventPayload::ApprovalSnapshot(snapshot)
            }
            Ok(RuntimeApprovalEventSnapshot::Resolved {
                approval_request_id,
                approval_state,
            }) => ChatEventPayload::ApprovalResolved {
                request_id: approval_request_id,
                state: approval_state,
            },
            Err(zen_agent_client::RuntimeEventPayloadError::Malformed) => {
                ChatEventPayload::Malformed {
                    event_type: event.event_type.clone(),
                }
            }
            Err(zen_agent_client::RuntimeEventPayloadError::MissingField(field)) => {
                ChatEventPayload::MissingField {
                    event_type: event.event_type.clone(),
                    field,
                }
            }
        },
        "UserPromptSubmitted" => match event.parse_user_prompt_text() {
            Ok(text) => ChatEventPayload::UserPrompt { text },
            Err(zen_agent_client::RuntimeEventPayloadError::Malformed) => {
                ChatEventPayload::Malformed {
                    event_type: event.event_type.clone(),
                }
            }
            Err(zen_agent_client::RuntimeEventPayloadError::MissingField(field)) => {
                ChatEventPayload::MissingField {
                    event_type: event.event_type.clone(),
                    field,
                }
            }
        },
        "AssistantTurnCompleted" => serde_json::from_str::<serde_json::Value>(&event.payload_json)
            .ok()
            .and_then(|payload| {
                payload
                    .get("assistant_text")
                    .and_then(serde_json::Value::as_str)
                    .filter(|text| !text.is_empty())
                    .map(|text| ChatEventPayload::TurnCompletedWithText {
                        text: text.to_owned(),
                        stream_id: payload
                            .get("turn_id")
                            .and_then(serde_json::Value::as_str)
                            .filter(|id| !id.is_empty())
                            .or_else(|| payload.get("task_id").and_then(serde_json::Value::as_str))
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("completed-{}", event.sequence_no)),
                    })
            })
            .unwrap_or(ChatEventPayload::TurnCompleted),
        "AssistantTurnInterrupted" => ChatEventPayload::TurnInterrupted,
        "AssistantTurnFailed" => ChatEventPayload::TurnFailed {
            category: "service_failure".to_owned(),
        },
        "TaskStateChanged" => match task_transition(event) {
            Ok((task_id, from_state, to_state, reason)) => ChatEventPayload::TaskStateChanged {
                task_id,
                from_state,
                to_state,
                reason,
            },
            Err(zen_agent_client::RuntimeEventPayloadError::Malformed) => {
                ChatEventPayload::Malformed {
                    event_type: event.event_type.clone(),
                }
            }
            Err(zen_agent_client::RuntimeEventPayloadError::MissingField(field)) => {
                ChatEventPayload::MissingField {
                    event_type: event.event_type.clone(),
                    field,
                }
            }
        },
        "ToolCallRequested" | "ToolCallStarted" => match tool_identity(event) {
            Ok((tool_call_id, tool_name)) => ChatEventPayload::ToolCall {
                tool_call_id,
                tool_name,
                state: if event.event_type == "ToolCallRequested" {
                    "REQUESTED".to_owned()
                } else {
                    "STARTED".to_owned()
                },
                outcome: String::new(),
            },
            Err(zen_agent_client::RuntimeEventPayloadError::Malformed) => {
                ChatEventPayload::Malformed {
                    event_type: event.event_type.clone(),
                }
            }
            Err(zen_agent_client::RuntimeEventPayloadError::MissingField(field)) => {
                ChatEventPayload::MissingField {
                    event_type: event.event_type.clone(),
                    field,
                }
            }
        },
        "ToolCallCompleted" => match event.parse_tool_completion() {
            Ok(completion) => {
                let failed = completion.outcome.eq_ignore_ascii_case("FAILED");
                ChatEventPayload::ToolCall {
                    tool_call_id: completion.tool_call_id,
                    tool_name: completion.tool_name,
                    state: completion.outcome,
                    outcome: if failed {
                        tool_failure_reason(&event.payload_json)
                    } else {
                        String::new()
                    },
                }
            }
            Err(zen_agent_client::RuntimeEventPayloadError::Malformed) => {
                ChatEventPayload::Malformed {
                    event_type: event.event_type.clone(),
                }
            }
            Err(zen_agent_client::RuntimeEventPayloadError::MissingField(field)) => {
                ChatEventPayload::MissingField {
                    event_type: event.event_type.clone(),
                    field,
                }
            }
        },
        "ModelRetryScheduled" => ChatEventPayload::ModelRetryScheduled,
        "ProviderClientRebuilt" => ChatEventPayload::ProviderClientRebuilt,
        "ModelFallbackSelected" => ChatEventPayload::ModelFallbackSelected,
        event_type => ChatEventPayload::Unknown {
            event_type: event_type.to_owned(),
        },
    };

    ChatEventInput {
        session_id: event.session_id.clone(),
        sequence_no: event.sequence_no,
        event_type: event.event_type.clone(),
        recorded_at: event.recorded_at.clone(),
        payload,
    }
}

#[derive(Default)]
struct ProjectionFrame {
    conversation: Vec<ConversationBlock>,
    stream_postures: Vec<StreamPostureUpdate>,
    task: Option<TaskStatusBlock>,
    tool: Option<ToolCallBlock>,
    approval: Option<ApprovalBlock>,
    error: Option<ErrorBlock>,
    approval_event: Option<ApprovalEventUpdate>,
}

impl ProjectionFrame {
    fn extend_live(&mut self, blocks: impl IntoIterator<Item = PresentationBlock>) {
        self.extend(
            blocks
                .into_iter()
                .filter(|block| !matches!(block, PresentationBlock::Unknown(_))),
        );
    }

    fn extend(&mut self, blocks: impl IntoIterator<Item = PresentationBlock>) {
        for block in blocks {
            match block {
                PresentationBlock::UserMessage(block) => {
                    self.conversation.push(ConversationBlock::User(block));
                }
                PresentationBlock::AssistantMessage(block) => {
                    self.upsert_assistant(block);
                }
                PresentationBlock::Reasoning(block) => {
                    self.conversation.push(ConversationBlock::Reasoning(block));
                }
                PresentationBlock::TaskStatus(block) => {
                    self.task = Some(block);
                }
                PresentationBlock::ToolCall(block) => {
                    self.tool = Some(block);
                }
                PresentationBlock::Approval(block) => {
                    self.approval = Some(block);
                }
                PresentationBlock::ToolResult(block) => {
                    self.conversation.push(ConversationBlock::ToolResult(block))
                }
                PresentationBlock::Status(block) => {
                    self.conversation.push(ConversationBlock::Status(block));
                }
                PresentationBlock::Diagnostics(block) => self
                    .conversation
                    .push(ConversationBlock::Diagnostics(block)),
                PresentationBlock::Notice(block) => {
                    if !matches!(
                        block.code.as_str(),
                        "assistant_turn_completed" | "provider_client_rebuilt"
                    ) {
                        self.conversation.push(ConversationBlock::Notice(block));
                    }
                }
                PresentationBlock::Error(block) => {
                    self.error = Some(block.clone());
                    self.conversation.push(ConversationBlock::Error(block));
                }
                PresentationBlock::Unknown(block) => {
                    self.conversation.push(ConversationBlock::Unknown(block));
                }
            }
        }
    }

    fn upsert_assistant(&mut self, block: zen_agent_presentation::MessageBlock) {
        if let Some(index) = self
            .conversation
            .iter()
            .position(|current| current.block_id() == &block.meta.id)
        {
            self.conversation[index] = ConversationBlock::Assistant(block);
        } else {
            self.conversation.push(ConversationBlock::Assistant(block));
        }
    }

    fn into_batch(
        self,
        scope: EffectScope,
        session_id: String,
        through_sequence: u64,
    ) -> ProjectedServiceBatch {
        ProjectedServiceBatch {
            scope,
            session_id,
            through_sequence,
            conversation: self.conversation,
            stream_postures: self.stream_postures,
            task: self.task,
            tool: self.tool,
            approval: self.approval,
            error: self.error,
            approval_event: self.approval_event,
        }
    }
}

fn task_transition(
    event: &RuntimeEventSnapshot,
) -> Result<(String, String, String, String), zen_agent_client::RuntimeEventPayloadError> {
    let payload = parse_payload_object(&event.payload_json)?;
    Ok((
        required_json_string(&payload, "task_id")?,
        required_json_string(&payload, "from_state")?,
        required_json_string(&payload, "to_state")?,
        payload
            .get("reason")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    ))
}

fn tool_identity(
    event: &RuntimeEventSnapshot,
) -> Result<(String, String), zen_agent_client::RuntimeEventPayloadError> {
    let payload = parse_payload_object(&event.payload_json)?;
    Ok((
        required_json_string(&payload, "tool_call_id")?,
        required_json_string(&payload, "tool_name")?,
    ))
}

fn required_json_string(
    payload: &serde_json::Value,
    key: &'static str,
) -> Result<String, zen_agent_client::RuntimeEventPayloadError> {
    payload
        .get(key)
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .ok_or(zen_agent_client::RuntimeEventPayloadError::MissingField(
            key,
        ))
}

fn parse_payload_object(
    json: &str,
) -> Result<serde_json::Value, zen_agent_client::RuntimeEventPayloadError> {
    let payload = serde_json::from_str::<serde_json::Value>(json)
        .map_err(|_| zen_agent_client::RuntimeEventPayloadError::Malformed)?;
    if !payload.is_object() {
        return Err(zen_agent_client::RuntimeEventPayloadError::Malformed);
    }
    Ok(payload)
}

fn tool_failure_reason(payload_json: &str) -> String {
    let safe_code = serde_json::from_str::<serde_json::Value>(payload_json)
        .ok()
        .and_then(|payload| {
            payload
                .get("output_projection_json")
                .and_then(serde_json::Value::as_str)
                .and_then(|projection| serde_json::from_str::<serde_json::Value>(projection).ok())
        })
        .and_then(|projection| {
            ["error", "reason", "code"]
                .into_iter()
                .filter_map(|key| projection.get(key).and_then(serde_json::Value::as_str))
                .find(|code| {
                    matches!(
                        *code,
                        "sandbox.approval_expired"
                            | "sandbox.audit_unavailable"
                            | "sandbox.backend_unavailable"
                            | "sandbox.capability_mismatch"
                            | "sandbox.execution_plan_stale"
                            | "sandbox.filesystem_escape"
                            | "sandbox.image_stale"
                            | "sandbox.image_unavailable"
                            | "sandbox.lease_state_invalid"
                            | "sandbox.network_denied"
                            | "sandbox.output_apply_ambiguous"
                            | "sandbox.output_apply_conflict"
                            | "sandbox.output_limit_exceeded"
                            | "sandbox.reconcile_failed"
                            | "sandbox.resource_identity_changed"
                            | "sandbox.session_expired"
                            | "sandbox.start_ambiguous"
                            | "sandbox.termination_failed"
                    )
                })
                .map(str::to_owned)
        });
    safe_code.unwrap_or_else(|| "tool execution failed".to_owned())
}

fn projection_key(scope: &EffectScope) -> String {
    format!(
        "{}:{}",
        scope.generation,
        scope.session_id.as_deref().unwrap_or_default()
    )
}

pub fn session_status_blocks(
    session_id: &str,
    task_id: &str,
    task_state: &str,
    tool_name: &str,
    tool_state: &str,
) -> Vec<ConversationBlock> {
    let mut session = ProjectionSession::new(format!("session-status:{session_id}"));
    let mut blocks = Vec::new();
    if !task_id.trim().is_empty() && !task_state.trim().is_empty() {
        blocks.extend(projected_blocks(
            &mut session,
            ChatEventInput {
                session_id: session_id.to_owned(),
                sequence_no: 0,
                event_type: "TaskStateChanged".to_owned(),
                recorded_at: String::new(),
                payload: ChatEventPayload::TaskStateChanged {
                    task_id: task_id.to_owned(),
                    from_state: "LOADED".to_owned(),
                    to_state: task_state.to_owned(),
                    reason: String::new(),
                },
            },
        ));
    }
    if !tool_name.trim().is_empty() {
        let state = if tool_state.trim().is_empty() {
            "RECORDED".to_owned()
        } else {
            tool_state.to_owned()
        };
        blocks.extend(projected_blocks(
            &mut session,
            ChatEventInput {
                session_id: session_id.to_owned(),
                sequence_no: 0,
                event_type: "ToolCallCompleted".to_owned(),
                recorded_at: String::new(),
                payload: ChatEventPayload::ToolCall {
                    tool_call_id: "latest".to_owned(),
                    tool_name: tool_name.to_owned(),
                    state,
                    outcome: if tool_state.eq_ignore_ascii_case("FAILED") {
                        "tool execution failed".to_owned()
                    } else {
                        String::new()
                    },
                },
            },
        ));
    }
    blocks
}

fn projected_blocks(
    session: &mut ProjectionSession,
    event: ChatEventInput,
) -> Vec<ConversationBlock> {
    project_chat_event(&event, session)
        .blocks
        .into_iter()
        .map(ConversationBlock::from)
        .collect()
}
