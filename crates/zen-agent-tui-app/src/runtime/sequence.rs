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
                ChatEventPayload::ExecutionTodoChanged(todo) if event.session_id == batch.session_id => {
                    if frame.execution_todo.as_ref().is_none_or(|current| todo.revision > current.revision) {
                        frame.execution_todo = Some(todo.clone());
                    }
                }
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
    if matches!(
        event.event_type.as_str(),
        "AssistantDelta" | "program.run.progress" | "shell.run.progress" | "shell.run.finished"
    ) {
        if let Some(input) = classify_runtime_event_for_safe_line(event) {
            return input;
        }
    }

    let payload = match event.event_type.as_str() {
        "ExecutionTodoChanged" => event.parse_execution_todo()
            .map(ChatEventPayload::ExecutionTodoChanged)
            .unwrap_or_else(|_| ChatEventPayload::Malformed { event_type: event.event_type.clone() }),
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
        "AssistantTurnCompleted" => event
            .parse_assistant_completion()
            .map(|completion| ChatEventPayload::TurnCompletedWithText {
                text: completion.accumulated_text,
                stream_id: completion.stream_id,
            })
            .unwrap_or(ChatEventPayload::TurnCompleted),
        "AssistantTurnInterrupted" => ChatEventPayload::TurnInterrupted,
        "AssistantTurnFailed" => ChatEventPayload::TurnFailed {
            category: "service_failure".to_owned(),
        },
        "TaskStateChanged" => match event.parse_task_transition() {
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
        "ToolCallRequested" | "ToolCallStarted" => match event.parse_tool_identity() {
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
                        event.parse_tool_failure_reason()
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
    execution_todo: Option<zen_agent_client::snapshots::ExecutionTodoSnapshot>,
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
            execution_todo: self.execution_todo,
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_run_progress_routes_to_notice_block_in_tui_sequence() {
        let snapshot = RuntimeEventSnapshot {
            session_id: "session-1".to_owned(),
            sequence_no: 5,
            event_type: "program.run.progress".to_owned(),
            payload_json: serde_json::json!({
                "run_id": "run_5",
                "program_id": "anim",
                "elapsed_ms": 950,
                "line_redacted": "encoding shot 3"
            })
            .to_string(),
            recorded_at: "2026-12-14T00:00:00Z".to_owned(),
            requested_after_sequence_no: 4,
            latest_sequence_no: 5,
            replay_kind: "LIVE".to_owned(),
            stream_terminal: false,
        };

        let classified = classify_safe_runtime_event(&snapshot);
        assert!(matches!(
            classified.payload,
            ChatEventPayload::ProgramRunProgress {
                elapsed_ms: 950,
                ..
            }
        ));

        let scope = EffectScope {
            generation: 1,
            session_id: Some("session-1".to_owned()),
        };
        let mut seq = SequenceProcessor::new(scope.clone(), 4);
        let outcome = seq.push(ScopedServiceBatch {
            effect_id: crate::effect::EffectId(1),
            scope,
            session_id: "session-1".to_owned(),
            effective_mode: crate::app::WatchMode::Stream,
            notice_code: None,
            events: vec![classified],
        });
        let SequenceOutcome::Applied(batch) = outcome else {
            panic!("expected Applied outcome, got: {outcome:?}");
        };
        assert_eq!(batch.conversation.len(), 1);
        match &batch.conversation[0] {
            ConversationBlock::Notice(notice) => {
                assert_eq!(notice.code, "[anim 950ms] encoding shot 3");
            }
            other => panic!("expected Notice conversation block, got: {other:?}"),
        }
    }

    #[test]
    fn sequence_maps_shell_run_progress_and_finished_events() {
        let snapshot = |sequence_no: u64, event_type: &str, payload_json: serde_json::Value| {
            RuntimeEventSnapshot {
                session_id: "session-1".to_owned(),
                sequence_no,
                event_type: event_type.to_owned(),
                payload_json: payload_json.to_string(),
                recorded_at: "2026-12-21T00:00:00Z".to_owned(),
                requested_after_sequence_no: sequence_no.saturating_sub(1),
                latest_sequence_no: sequence_no,
                replay_kind: "LIVE".to_owned(),
                stream_terminal: false,
            }
        };

        let stdout_event = snapshot(
            1,
            "shell.run.progress",
            serde_json::json!({
                "execution_id": "exec-1",
                "handle_id": "sh_exec-1",
                "stream": "stdout",
                "elapsed_ms": 120,
                "line": "building target"
            }),
        );
        let stderr_event = snapshot(
            2,
            "shell.run.progress",
            serde_json::json!({
                "execution_id": "exec-1",
                "stream": "stderr",
                "elapsed_ms": 140,
                "line": "warning: deprecated flag"
            }),
        );
        let finished_event = snapshot(
            3,
            "shell.run.finished",
            serde_json::json!({
                "execution_id": "exec-1",
                "handle_id": "sh_exec-1",
                "status": "completed",
                "exit_code": 0,
                "elapsed_ms": 250,
                "stdout_bytes": 15,
                "stderr_bytes": 24,
                "truncated": false,
                "wakeup_disposition": "notified"
            }),
        );

        let classified: Vec<_> = [&stdout_event, &stderr_event, &finished_event]
            .into_iter()
            .map(classify_safe_runtime_event)
            .collect();
        assert!(matches!(
            classified[0].payload,
            ChatEventPayload::ShellRunProgress {
                ref stream,
                elapsed_ms: 120,
                ..
            } if stream == "stdout"
        ));
        assert!(matches!(
            classified[1].payload,
            ChatEventPayload::ShellRunProgress {
                ref stream,
                elapsed_ms: 140,
                ..
            } if stream == "stderr"
        ));
        assert!(matches!(
            classified[2].payload,
            ChatEventPayload::ShellRunFinished {
                ref status,
                ref wakeup_disposition,
                ..
            } if status == "completed" && wakeup_disposition == "notified"
        ));

        let scope = EffectScope {
            generation: 1,
            session_id: Some("session-1".to_owned()),
        };
        let mut seq = SequenceProcessor::new(scope.clone(), 0);
        let outcome = seq.push(ScopedServiceBatch {
            effect_id: crate::effect::EffectId(1),
            scope,
            session_id: "session-1".to_owned(),
            effective_mode: crate::app::WatchMode::Stream,
            notice_code: None,
            events: classified,
        });
        let SequenceOutcome::Applied(batch) = outcome else {
            panic!("expected Applied outcome, got: {outcome:?}");
        };
        assert_eq!(batch.conversation.len(), 3);
        let codes: Vec<&str> = batch
            .conversation
            .iter()
            .map(|block| match block {
                ConversationBlock::Notice(notice) => notice.code.as_str(),
                other => panic!("expected Notice conversation block, got: {other:?}"),
            })
            .collect();
        assert!(
            codes[0].contains("[stdout]") && codes[0].contains("building target"),
            "stdout progress notice missing stream marker or line: {:?}",
            codes[0]
        );
        assert!(
            codes[1].contains("[stderr]") && codes[1].contains("warning: deprecated flag"),
            "stderr progress notice missing stream marker or line: {:?}",
            codes[1]
        );
        assert!(
            codes[2].contains("completed")
                && codes[2].contains("notified")
                && codes[2].contains("exec-1"),
            "finished notice missing status, wakeup disposition, or execution id: {:?}",
            codes[2]
        );
    }
}
