use zen_agent_client::snapshots::{
    ChatWorkflowSnapshot, RuntimeEventPayloadError, RuntimeEventSnapshot, SessionTranscriptSnapshot,
};

use crate::{
    block_id_from_parts, project_malformed_payload, project_unknown_runtime_event,
    redact_conversation_stream_text, redact_conversation_text, redact_operator_text,
    semantic_digest_of_redacted_fields, stream_key_from_parts, truncate_utf8_prefix, ApprovalBlock,
    BlockMeta, CollapsePosture, ErrorBlock, MessageBlock, NoticeBlock, PresentationBlock,
    PresentationDocument, PresentationField, ProjectionSession, ProjectionWarning, Sensitivity,
    TaskStatusBlock, ToolCallBlock, UnknownBlock, PRESENTATION_SCHEMA_VERSION,
    UNKNOWN_PAYLOAD_OMITTED_MARKER,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatEventInput {
    pub session_id: String,
    pub sequence_no: u64,
    pub event_type: String,
    pub recorded_at: String,
    pub payload: ChatEventPayload,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // Snapshot payload shape is a public compatibility contract.
pub enum ChatEventPayload {
    UserPrompt {
        text: String,
    },
    AssistantDelta {
        stream_id: String,
        accumulated_text: String,
    },
    TurnCompleted,
    TurnCompletedWithText {
        text: String,
        stream_id: String,
    },
    TurnInterrupted,
    TurnFailed {
        category: String,
    },
    ModelRetryScheduled,
    ProviderClientRebuilt,
    ModelFallbackSelected,
    Approval {
        request_id: String,
        state: String,
        summary: String,
    },
    ApprovalSnapshot(zen_agent_client::snapshots::ApprovalRequestSnapshot),
    ApprovalResolved {
        request_id: String,
        state: String,
    },
    ToolCall {
        tool_call_id: String,
        tool_name: String,
        state: String,
        outcome: String,
    },
    TaskStateChanged {
        task_id: String,
        from_state: String,
        to_state: String,
        reason: String,
    },
    ExecutionTodoChanged(zen_agent_client::snapshots::ExecutionTodoSnapshot),
    ProgramRunProgress {
        program_id: String,
        run_id: String,
        elapsed_ms: u64,
        line_redacted: String,
    },
    ShellRunProgress {
        execution_id: String,
        handle_id: Option<String>,
        stream: String,
        elapsed_ms: u64,
        line: String,
    },
    ShellRunFinished {
        execution_id: String,
        handle_id: Option<String>,
        status: String,
        exit_code: Option<i32>,
        elapsed_ms: u64,
        artifact_id: Option<String>,
        stdout_bytes: u64,
        stderr_bytes: u64,
        truncated: bool,
        wakeup_disposition: String,
    },
    Unknown {
        event_type: String,
    },
    Malformed {
        event_type: String,
    },
    MissingField {
        event_type: String,
        field: &'static str,
    },
}

impl ChatEventPayload {
    pub fn event_type(&self) -> &str {
        match self {
            Self::UserPrompt { .. } => "UserPromptSubmitted",
            Self::AssistantDelta { .. } => "AssistantDelta",
            Self::TurnCompleted | Self::TurnCompletedWithText { .. } => "AssistantTurnCompleted",
            Self::TurnInterrupted => "AssistantTurnInterrupted",
            Self::TurnFailed { .. } => "AssistantTurnFailed",
            Self::ModelRetryScheduled => "ModelRetryScheduled",
            Self::ProviderClientRebuilt => "ProviderClientRebuilt",
            Self::ModelFallbackSelected => "ModelFallbackSelected",
            Self::Approval { state, .. } if state.eq_ignore_ascii_case("PENDING") => {
                "ApprovalRequired"
            }
            Self::Approval { .. } => "ApprovalResolved",
            Self::ApprovalSnapshot(_) => "ApprovalRequired",
            Self::ApprovalResolved { .. } => "ApprovalResolved",
            Self::ToolCall { state, .. } if state.eq_ignore_ascii_case("REQUESTED") => {
                "ToolCallRequested"
            }
            Self::ToolCall { state, .. } if state.eq_ignore_ascii_case("STARTED") => {
                "ToolCallStarted"
            }
            Self::ToolCall { .. } => "ToolCallCompleted",
            Self::TaskStateChanged { .. } => "TaskStateChanged",
            Self::ExecutionTodoChanged(_) => "ExecutionTodoChanged",
            Self::ProgramRunProgress { .. } => "program.run.progress",
            Self::ShellRunProgress { .. } => "shell.run.progress",
            Self::ShellRunFinished { .. } => "shell.run.finished",
            Self::Unknown { event_type }
            | Self::Malformed { event_type }
            | Self::MissingField { event_type, .. } => event_type,
        }
    }
}

pub fn project_chat_workflow(
    snapshot: &ChatWorkflowSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    project_chat_transcript(&snapshot.transcript, session)
}

pub fn project_chat_transcript(
    snapshot: &SessionTranscriptSnapshot,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let mut items: Vec<_> = snapshot.items.iter().collect();
    items.sort_by_key(|item| item.sequence_no);
    let mut document = empty_document();
    for item in items {
        let (text, restricted) = redact_conversation_text(&item.text);
        if restricted {
            document
                .warnings
                .push(ProjectionWarning::RestrictedOmitted {
                    block_kind: "chat_message",
                });
        }
        let sequence = item.sequence_no.to_string();
        let block_id = block_id_from_parts(&[
            "chat-transcript",
            snapshot.session_id.as_str(),
            sequence.as_str(),
            item.role.as_str(),
        ]);
        let digest = semantic_digest_of_redacted_fields(&[item.role.as_str(), text.as_str()]);
        let update = session.observe_snapshot_block(&block_id, &digest);
        let message = MessageBlock {
            meta: BlockMeta {
                id: update.block_id,
                revision: update.revision,
                stream_key: None,
                sequence_no: Some(item.sequence_no),
                occurred_at: Some(item.recorded_at.clone()),
                sensitivity: sensitivity(restricted),
                collapse: CollapsePosture::NeverCollapse,
            },
            text,
        };
        match item.role.as_str() {
            "user" => document
                .blocks
                .push(PresentationBlock::UserMessage(message)),
            "assistant" => document
                .blocks
                .push(PresentationBlock::AssistantMessage(message)),
            _ => {
                let (unknown, warning) =
                    project_unknown_runtime_event(&item.source_event_type, item.sequence_no);
                document.blocks.push(PresentationBlock::Unknown(unknown));
                document.warnings.push(warning);
            }
        }
    }
    document
}

/// Event types that keep legacy human-readable runtime line summaries.
const TYPED_RUNTIME_EVENT_TYPES_REQUIRING_SPECIAL_SUMMARY: &[&str] = &[
    "WatchCursorOutOfRange",
    "TaskStateChanged",
    "ModelRetryScheduled",
    "ProviderClientRebuilt",
    "ModelFallbackSelected",
    "AssistantTurnFailed",
    "AssistantTurnInterrupted",
];

/// Classifies runtime events that must use shared safe projection for CLI/TUI line output.
pub fn classify_runtime_event_for_safe_line(
    event: &RuntimeEventSnapshot,
) -> Option<ChatEventInput> {
    match event.event_type.as_str() {
        "AssistantDelta" => Some(classify_assistant_delta_line(event)),
        "program.run.progress" => Some(classify_program_run_progress_line(event)),
        "shell.run.progress" => Some(classify_shell_run_progress_line(event)),
        "shell.run.finished" => Some(classify_shell_run_finished_line(event)),
        ty if !TYPED_RUNTIME_EVENT_TYPES_REQUIRING_SPECIAL_SUMMARY.contains(&ty) => {
            Some(chat_event_input_from_snapshot(
                event,
                ChatEventPayload::Unknown {
                    event_type: event.event_type.clone(),
                },
            ))
        }
        _ => None,
    }
}

fn classify_program_run_progress_line(event: &RuntimeEventSnapshot) -> ChatEventInput {
    let payload = match event.parse_program_run_progress() {
        Ok(progress) => ChatEventPayload::ProgramRunProgress {
            program_id: progress.program_id,
            run_id: progress.run_id,
            elapsed_ms: progress.elapsed_ms,
            line_redacted: progress.line_redacted,
        },
        Err(RuntimeEventPayloadError::Malformed) => ChatEventPayload::Malformed {
            event_type: event.event_type.clone(),
        },
        Err(RuntimeEventPayloadError::MissingField(field)) => ChatEventPayload::MissingField {
            event_type: event.event_type.clone(),
            field,
        },
    };
    chat_event_input_from_snapshot(event, payload)
}

fn classify_shell_run_progress_line(event: &RuntimeEventSnapshot) -> ChatEventInput {
    let payload = match event.parse_shell_run_progress() {
        Ok(progress) => ChatEventPayload::ShellRunProgress {
            execution_id: progress.execution_id,
            handle_id: progress.handle_id,
            stream: progress.stream,
            elapsed_ms: progress.elapsed_ms,
            line: progress.line,
        },
        Err(RuntimeEventPayloadError::Malformed) => ChatEventPayload::Malformed {
            event_type: event.event_type.clone(),
        },
        Err(RuntimeEventPayloadError::MissingField(field)) => ChatEventPayload::MissingField {
            event_type: event.event_type.clone(),
            field,
        },
    };
    chat_event_input_from_snapshot(event, payload)
}

fn classify_shell_run_finished_line(event: &RuntimeEventSnapshot) -> ChatEventInput {
    let payload = match event.parse_shell_run_finished() {
        Ok(finished) => ChatEventPayload::ShellRunFinished {
            execution_id: finished.execution_id,
            handle_id: finished.handle_id,
            status: finished.status,
            exit_code: finished.exit_code,
            elapsed_ms: finished.elapsed_ms,
            artifact_id: finished.artifact_id,
            stdout_bytes: finished.stdout_bytes,
            stderr_bytes: finished.stderr_bytes,
            truncated: finished.truncated,
            wakeup_disposition: finished.wakeup_disposition,
        },
        Err(RuntimeEventPayloadError::Malformed) => ChatEventPayload::Malformed {
            event_type: event.event_type.clone(),
        },
        Err(RuntimeEventPayloadError::MissingField(field)) => ChatEventPayload::MissingField {
            event_type: event.event_type.clone(),
            field,
        },
    };
    chat_event_input_from_snapshot(event, payload)
}

fn classify_assistant_delta_line(event: &RuntimeEventSnapshot) -> ChatEventInput {
    let payload = match event.parse_assistant_delta() {
        Ok(delta) => ChatEventPayload::AssistantDelta {
            stream_id: delta.stream_id,
            accumulated_text: delta.accumulated_text,
        },
        Err(RuntimeEventPayloadError::Malformed) => ChatEventPayload::Malformed {
            event_type: event.event_type.clone(),
        },
        Err(RuntimeEventPayloadError::MissingField(field)) => ChatEventPayload::MissingField {
            event_type: event.event_type.clone(),
            field,
        },
    };
    chat_event_input_from_snapshot(event, payload)
}

fn chat_event_input_from_snapshot(
    event: &RuntimeEventSnapshot,
    payload: ChatEventPayload,
) -> ChatEventInput {
    ChatEventInput {
        session_id: event.session_id.clone(),
        sequence_no: event.sequence_no,
        event_type: event.event_type.clone(),
        recorded_at: event.recorded_at.clone(),
        payload,
    }
}

pub fn project_chat_event(
    event: &ChatEventInput,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    match &event.payload {
        ChatEventPayload::UserPrompt { text } => project_user_prompt(event, text, session),
        ChatEventPayload::AssistantDelta {
            stream_id,
            accumulated_text,
        } => project_delta(event, stream_id, accumulated_text, false, session),
        ChatEventPayload::TurnCompleted => single_notice(event, "assistant_turn_completed"),
        ChatEventPayload::TurnCompletedWithText { text, stream_id } => {
            let mut document = project_delta(event, stream_id, text, true, session);
            document
                .blocks
                .extend(single_notice(event, "assistant_turn_completed").blocks);
            document
        }
        ChatEventPayload::TurnInterrupted => single_error(event, "assistant_turn_interrupted"),
        ChatEventPayload::TurnFailed { category } => {
            let (safe, restricted) = redact_operator_text(category);
            single_error_with_sensitivity(
                event,
                &format!("assistant_turn_failed:{safe}"),
                restricted,
            )
        }
        ChatEventPayload::ModelRetryScheduled => single_notice(event, "model_retry_scheduled"),
        ChatEventPayload::ProviderClientRebuilt => single_notice(event, "provider_client_rebuilt"),
        ChatEventPayload::ModelFallbackSelected => single_notice(event, "model_fallback_selected"),
        ChatEventPayload::Approval {
            request_id,
            state,
            summary,
        } => project_approval_event(event, request_id, state, summary, session),
        ChatEventPayload::ApprovalSnapshot(snapshot) => crate::project_approval(snapshot, session),
        ChatEventPayload::ApprovalResolved { request_id, state } => {
            project_approval_event(event, request_id, state, "approval resolved", session)
        }
        ChatEventPayload::ToolCall {
            tool_call_id,
            tool_name,
            state,
            outcome,
        } => project_tool_event(event, tool_call_id, tool_name, state, outcome, session),
        ChatEventPayload::TaskStateChanged {
            task_id,
            from_state,
            to_state,
            reason,
        } => project_task_event(event, task_id, from_state, to_state, reason, session),
        ChatEventPayload::ExecutionTodoChanged(_) => PresentationDocument {
            schema_version: PRESENTATION_SCHEMA_VERSION,
            blocks: Vec::new(),
            warnings: Vec::new(),
        },
        ChatEventPayload::ProgramRunProgress {
            program_id,
            run_id: _,
            elapsed_ms,
            line_redacted,
        } => project_program_run_progress(event, program_id, *elapsed_ms, line_redacted),
        ChatEventPayload::ShellRunProgress {
            execution_id,
            handle_id: _,
            stream,
            elapsed_ms,
            line,
        } => project_shell_run_progress(event, execution_id, stream, *elapsed_ms, line),
        ChatEventPayload::ShellRunFinished {
            execution_id,
            handle_id: _,
            status,
            exit_code,
            elapsed_ms,
            artifact_id: _,
            stdout_bytes,
            stderr_bytes,
            truncated,
            wakeup_disposition,
        } => project_shell_run_finished(
            event,
            execution_id,
            status,
            *exit_code,
            *elapsed_ms,
            *stdout_bytes,
            *stderr_bytes,
            *truncated,
            wakeup_disposition,
        ),
        ChatEventPayload::Unknown { event_type } => {
            unknown_document(project_unknown_runtime_event(event_type, event.sequence_no))
        }
        ChatEventPayload::Malformed { event_type } => {
            unknown_document(project_malformed_payload(event_type, event.sequence_no))
        }
        ChatEventPayload::MissingField { event_type, field } => {
            let (block, _) = project_malformed_payload(event_type, event.sequence_no);
            PresentationDocument {
                schema_version: PRESENTATION_SCHEMA_VERSION,
                blocks: vec![PresentationBlock::Unknown(block)],
                warnings: vec![ProjectionWarning::MissingField {
                    block_kind: "chat_event",
                    field,
                }],
            }
        }
    }
}

fn project_user_prompt(
    event: &ChatEventInput,
    text: &str,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let (safe, restricted) = redact_conversation_text(text);
    let block_id = block_id_from_parts(&[
        "chat-user",
        event.session_id.as_str(),
        event.sequence_no.to_string().as_str(),
    ]);
    let digest = semantic_digest_of_redacted_fields(&[safe.as_str()]);
    let update = session.observe_snapshot_block(&block_id, &digest);
    let block = MessageBlock {
        meta: BlockMeta {
            id: update.block_id,
            revision: update.revision,
            stream_key: None,
            sequence_no: Some(event.sequence_no),
            occurred_at: Some(event.recorded_at.clone()),
            sensitivity: sensitivity(restricted),
            collapse: CollapsePosture::NeverCollapse,
        },
        text: safe,
    };
    restricted_document(
        PresentationBlock::UserMessage(block),
        "chat_message",
        restricted,
    )
}

fn project_delta(
    event: &ChatEventInput,
    stream_id: &str,
    text: &str,
    complete: bool,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let Some(stream_key) = stream_key_from_parts(&["chat", &event.session_id, stream_id]) else {
        return missing_document(event, "stream_id");
    };
    let (safe, restricted) = if complete {
        redact_conversation_text(text)
    } else {
        redact_conversation_stream_text(text)
    };
    let digest = semantic_digest_of_redacted_fields(&[safe.as_str()]);
    let update = session.observe_stream_delta(&stream_key, event.sequence_no, &digest);
    if !update.content_changed {
        return empty_document();
    }
    let block = MessageBlock {
        meta: BlockMeta {
            id: update.block_id,
            revision: update.revision,
            stream_key: Some(stream_key),
            sequence_no: Some(event.sequence_no),
            occurred_at: Some(event.recorded_at.clone()),
            sensitivity: sensitivity(restricted),
            collapse: CollapsePosture::NeverCollapse,
        },
        text: safe,
    };
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks: vec![PresentationBlock::AssistantMessage(block)],
        warnings: restricted
            .then_some(ProjectionWarning::RestrictedOmitted {
                block_kind: "chat_delta",
            })
            .into_iter()
            .collect(),
    }
}

fn project_approval_event(
    event: &ChatEventInput,
    request_id: &str,
    state: &str,
    summary: &str,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let (safe, restricted) = redact_operator_text(summary);
    let digest = block_id_from_parts(&["approval-request", request_id]).0;
    let block_id = block_id_from_parts(&["chat-approval", request_id]);
    let semantic = semantic_digest_of_redacted_fields(&[state, safe.as_str()]);
    let update = session.observe_snapshot_block(&block_id, &semantic);
    let block = ApprovalBlock {
        meta: event_meta(event, update.block_id, update.revision, restricted),
        request_digest: digest,
        state: state.to_owned(),
        summary: safe,
        reason_code: None,
        fields: Vec::new(),
    };
    restricted_document(
        PresentationBlock::Approval(block),
        "chat_approval",
        restricted,
    )
}

fn project_tool_event(
    event: &ChatEventInput,
    tool_call_id: &str,
    tool_name: &str,
    state: &str,
    outcome: &str,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    let (name, name_restricted) = redact_operator_text(tool_name);
    let (outcome, outcome_restricted) = redact_operator_text(outcome);
    let restricted = name_restricted || outcome_restricted;
    let summary = if outcome.is_empty() {
        name.clone()
    } else {
        format!("{name} {outcome}")
    };
    let block_id = block_id_from_parts(&["chat-tool", tool_call_id]);
    let digest = semantic_digest_of_redacted_fields(&[name.as_str(), state, summary.as_str()]);
    let update = session.observe_snapshot_block(&block_id, &digest);
    let block = ToolCallBlock {
        meta: event_meta(event, update.block_id, update.revision, restricted),
        tool_name: name,
        state: state.to_owned(),
        summary,
    };
    restricted_document(
        PresentationBlock::ToolCall(block),
        "chat_tool_call",
        restricted,
    )
}

fn project_task_event(
    event: &ChatEventInput,
    task_id: &str,
    from_state: &str,
    to_state: &str,
    reason: &str,
    session: &mut ProjectionSession,
) -> PresentationDocument {
    if task_id.trim().is_empty() || to_state.trim().is_empty() {
        return missing_document(
            event,
            if task_id.trim().is_empty() {
                "task_id"
            } else {
                "to_state"
            },
        );
    }
    let mut fields = vec![PresentationField {
        key: "from_state",
        value: from_state.to_owned(),
    }];
    let failure_reason = reason.trim();
    if to_state.eq_ignore_ascii_case("FAILED") && !failure_reason.is_empty() {
        fields.push(PresentationField {
            key: "reason",
            value: failure_reason.to_owned(),
        });
    }
    let block_id = block_id_from_parts(&["chat-task", task_id]);
    let digest = semantic_digest_of_redacted_fields(&[from_state, to_state, failure_reason]);
    let update = session.observe_snapshot_block(&block_id, &digest);
    let block = TaskStatusBlock {
        meta: event_meta(event, update.block_id, update.revision, false),
        task_id: task_id.to_owned(),
        state: to_state.to_owned(),
        fields,
    };
    restricted_document(PresentationBlock::TaskStatus(block), "chat_task", false)
}

fn project_program_run_progress(
    event: &ChatEventInput,
    program_id: &str,
    elapsed_ms: u64,
    line_redacted: &str,
) -> PresentationDocument {
    let (safe_program, program_restricted) = redact_operator_text(program_id);
    let (redacted_line, line_restricted) = redact_conversation_text(line_redacted);
    let sanitized_line: String = redacted_line
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let trimmed_line = sanitized_line.trim();
    let (bounded_line, truncated) = truncate_utf8_prefix(trimmed_line, 512);
    let display_line = if truncated {
        format!("{bounded_line}...")
    } else {
        bounded_line.to_owned()
    };
    let code = format!("[{safe_program} {elapsed_ms}ms] {display_line}");
    let restricted = program_restricted || line_restricted;
    let block = NoticeBlock {
        meta: static_event_meta(event, &code, restricted),
        code,
    };
    restricted_document(PresentationBlock::Notice(block), "chat_notice", restricted)
}

fn redact_safe_label(value: &str, max_bytes: usize) -> (String, bool) {
    let (redacted, restricted) = redact_operator_text(value);
    let sanitized: String = redacted
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let trimmed = sanitized.trim();
    let (bounded, truncated) = truncate_utf8_prefix(trimmed, max_bytes);
    let bounded = if truncated {
        format!("{bounded}...")
    } else {
        bounded.to_owned()
    };
    (bounded, restricted)
}

fn project_shell_run_progress(
    event: &ChatEventInput,
    execution_id: &str,
    stream: &str,
    elapsed_ms: u64,
    line: &str,
) -> PresentationDocument {
    let (safe_stream, stream_restricted) = redact_safe_label(stream, 32);
    let (safe_execution_id, execution_restricted) = redact_safe_label(execution_id, 128);
    let (redacted_line, line_restricted) = redact_conversation_text(line);
    let sanitized_line: String = redacted_line
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let trimmed_line = sanitized_line.trim();
    let (bounded_line, truncated) = truncate_utf8_prefix(trimmed_line, 512);
    let display_line = if truncated {
        format!("{bounded_line}...")
    } else {
        bounded_line.to_owned()
    };
    let code = format!("[{safe_stream}] [{safe_execution_id} {elapsed_ms}ms] {display_line}");
    let restricted = stream_restricted || execution_restricted || line_restricted;
    let block = NoticeBlock {
        meta: static_event_meta(event, &code, restricted),
        code,
    };
    restricted_document(PresentationBlock::Notice(block), "chat_notice", restricted)
}

#[allow(clippy::too_many_arguments)]
fn project_shell_run_finished(
    event: &ChatEventInput,
    execution_id: &str,
    status: &str,
    exit_code: Option<i32>,
    elapsed_ms: u64,
    stdout_bytes: u64,
    stderr_bytes: u64,
    truncated: bool,
    wakeup_disposition: &str,
) -> PresentationDocument {
    let (safe_execution_id, execution_restricted) = redact_safe_label(execution_id, 128);
    let (safe_status, status_restricted) = redact_safe_label(status, 64);
    let (safe_wakeup, wakeup_restricted) = redact_safe_label(wakeup_disposition, 64);
    let exit_label = exit_code.map_or_else(|| "none".to_owned(), |code| code.to_string());
    let code = format!(
        "[{safe_execution_id} finished {safe_status} exit={exit_label} {elapsed_ms}ms stdout={stdout_bytes}B stderr={stderr_bytes}B truncated={truncated} wakeup={safe_wakeup}]"
    );
    let restricted = execution_restricted || status_restricted || wakeup_restricted;
    let block = NoticeBlock {
        meta: static_event_meta(event, &code, restricted),
        code,
    };
    restricted_document(PresentationBlock::Notice(block), "chat_notice", restricted)
}

fn single_notice(event: &ChatEventInput, code: &str) -> PresentationDocument {
    let block = NoticeBlock {
        meta: static_event_meta(event, code, false),
        code: code.to_owned(),
    };
    restricted_document(PresentationBlock::Notice(block), "chat_notice", false)
}

fn single_error(event: &ChatEventInput, code: &str) -> PresentationDocument {
    single_error_with_sensitivity(event, code, false)
}

fn single_error_with_sensitivity(
    event: &ChatEventInput,
    code: &str,
    restricted: bool,
) -> PresentationDocument {
    let block = ErrorBlock {
        meta: static_event_meta(event, code, restricted),
        code: code.to_owned(),
    };
    restricted_document(PresentationBlock::Error(block), "chat_error", restricted)
}

fn static_event_meta(event: &ChatEventInput, code: &str, restricted: bool) -> BlockMeta {
    event_meta(
        event,
        block_id_from_parts(&[
            "chat-event",
            &event.session_id,
            &event.sequence_no.to_string(),
            code,
        ]),
        event.sequence_no,
        restricted,
    )
}

fn event_meta(
    event: &ChatEventInput,
    id: crate::BlockId,
    revision: u64,
    restricted: bool,
) -> BlockMeta {
    BlockMeta {
        id,
        revision,
        stream_key: None,
        sequence_no: Some(event.sequence_no),
        occurred_at: Some(event.recorded_at.clone()),
        sensitivity: sensitivity(restricted),
        collapse: CollapsePosture::Expanded,
    }
}

fn missing_document(event: &ChatEventInput, field: &'static str) -> PresentationDocument {
    let block = UnknownBlock {
        meta: static_event_meta(event, "missing", false),
        event_type: event.event_type.clone(),
        omission_marker: UNKNOWN_PAYLOAD_OMITTED_MARKER.to_owned(),
    };
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks: vec![PresentationBlock::Unknown(block)],
        warnings: vec![ProjectionWarning::MissingField {
            block_kind: "chat_event",
            field,
        }],
    }
}

fn unknown_document((block, warning): (UnknownBlock, ProjectionWarning)) -> PresentationDocument {
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks: vec![PresentationBlock::Unknown(block)],
        warnings: vec![warning],
    }
}

fn restricted_document(
    block: PresentationBlock,
    block_kind: &'static str,
    restricted: bool,
) -> PresentationDocument {
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks: vec![block],
        warnings: restricted
            .then_some(ProjectionWarning::RestrictedOmitted { block_kind })
            .into_iter()
            .collect(),
    }
}

fn sensitivity(restricted: bool) -> Sensitivity {
    if restricted {
        Sensitivity::RestrictedOmitted
    } else {
        Sensitivity::OperatorSafe
    }
}

fn empty_document() -> PresentationDocument {
    PresentationDocument {
        schema_version: PRESENTATION_SCHEMA_VERSION,
        blocks: Vec::new(),
        warnings: Vec::new(),
    }
}
